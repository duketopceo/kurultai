//! OAuth 2.1 authorization server for the MCP endpoint.
//!
//! Discovery metadata (RFC 9728 and RFC 8414), Dynamic Client Registration,
//! Client ID Metadata Document resolution, the consent page and the token
//! endpoint.
//!
//! Public URLs come from configuration, never from request headers: a caller
//! who controls `Host` must not be able to forge metadata.

mod authorize;
mod cimd;
mod clients;
mod metadata;
mod token;

use crate::error::KurultaiError;
use crate::hashutil::hex_encode;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use serde_json::Value;

use super::AppState;

pub const ENV_OAUTH_ISSUER: &str = "KURULTAI_OAUTH_ISSUER";
pub const ENV_PUBLIC_URL: &str = "KURULTAI_PUBLIC_URL";
pub const ENV_OAUTH_LOCAL: &str = "KURULTAI_OAUTH_LOCAL";

/// Resolved OAuth endpoints. Both URLs have no trailing slash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthConfig {
    /// Issuer and API host (token, registration and metadata endpoints).
    pub issuer: String,
    /// Human-facing host that serves the consent page.
    pub public_url: String,
}

impl OAuthConfig {
    /// Canonical resource URI of the MCP endpoint (issuer + `/mcp`).
    pub fn resource(&self) -> String {
        format!("{}/mcp", self.issuer)
    }

    /// Whether `candidate` names this MCP endpoint, ignoring a trailing slash.
    pub fn is_resource(&self, candidate: &str) -> bool {
        same_resource(candidate, &self.resource())
    }

    /// URL of the protected-resource metadata advertised in the 401 challenge.
    pub fn protected_resource_metadata_url(&self) -> String {
        format!("{}/.well-known/oauth-protected-resource/mcp", self.issuer)
    }

    pub fn authorization_endpoint(&self) -> String {
        format!("{}/oauth/authorize", self.public_url)
    }

    pub fn token_endpoint(&self) -> String {
        format!("{}/oauth/token", self.issuer)
    }

    pub fn registration_endpoint(&self) -> String {
        format!("{}/oauth/register", self.issuer)
    }
}

/// Resource URIs are equal when they differ only by trailing slashes.
pub(crate) fn same_resource(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

/// A JSON response that must not be cached.
fn no_store_json(status: StatusCode, body: Value) -> Response {
    let mut res = (status, Json(body)).into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

fn normalize_url(var: &str, raw: &str) -> crate::Result<String> {
    let url = raw.trim().trim_end_matches('/');
    if !(url.starts_with("https://") || url.starts_with("http://")) || url.len() <= 8 {
        return Err(KurultaiError::config(format!(
            "{var} must be an absolute http(s) URL, got {raw:?}"
        )));
    }
    Ok(url.to_string())
}

/// Resolve OAuth configuration from an env lookup (injectable for tests).
///
/// Both issuer and public URL set: on. Exactly one set: error naming the
/// missing variable. Neither set: off, unless `KURULTAI_OAUTH_LOCAL=1`, which
/// uses `local_url` (the loopback listener) for both.
pub fn resolve_oauth_config(
    env: impl Fn(&str) -> Option<String>,
    local_url: &str,
) -> crate::Result<Option<OAuthConfig>> {
    let get = |name: &str| {
        env(name)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    match (get(ENV_OAUTH_ISSUER), get(ENV_PUBLIC_URL)) {
        (Some(issuer), Some(public)) => Ok(Some(OAuthConfig {
            issuer: normalize_url(ENV_OAUTH_ISSUER, &issuer)?,
            public_url: normalize_url(ENV_PUBLIC_URL, &public)?,
        })),
        (Some(_), None) => Err(KurultaiError::config(format!(
            "{ENV_OAUTH_ISSUER} is set but {ENV_PUBLIC_URL} is missing"
        ))),
        // KURULTAI_PUBLIC_URL predates OAuth (OpenRouter callback), so on its
        // own it must not turn OAuth on or fail startup.
        (None, _) => {
            if get(ENV_OAUTH_LOCAL).as_deref() == Some("1") {
                let local = normalize_url(ENV_OAUTH_LOCAL, local_url)?;
                Ok(Some(OAuthConfig {
                    issuer: local.clone(),
                    public_url: local,
                }))
            } else {
                Ok(None)
            }
        }
    }
}

/// Resolve OAuth configuration from the process environment.
pub fn resolve_oauth_config_from_env(local_url: &str) -> crate::Result<Option<OAuthConfig>> {
    resolve_oauth_config(|name| std::env::var(name).ok(), local_url)
}

/// 32 random bytes as hex: consent nonces, codes and tokens.
fn random_hex() -> String {
    let bytes: [u8; 32] = rand::random();
    hex_encode(&bytes)
}

/// Discovery, registration, consent and token routes. Mounted only when OAuth is configured.
pub(crate) fn routes() -> Router<AppState> {
    metadata::routes()
        .merge(clients::routes())
        .merge(authorize::routes())
        .merge(token::routes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn issuer_only_is_error_naming_public_url() {
        let err = resolve_oauth_config(
            env_of(&[(ENV_OAUTH_ISSUER, "https://api.example.com")]),
            "http://127.0.0.1:1",
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("KURULTAI_PUBLIC_URL"), "{err}");
    }

    #[test]
    fn public_url_only_leaves_oauth_off() {
        let cfg = resolve_oauth_config(
            env_of(&[(ENV_PUBLIC_URL, "https://app.example.com")]),
            "http://127.0.0.1:1",
        )
        .unwrap();
        assert!(cfg.is_none());
    }

    #[test]
    fn both_set_strips_trailing_slashes() {
        let cfg = resolve_oauth_config(
            env_of(&[
                (ENV_OAUTH_ISSUER, "https://api.example.com//"),
                (ENV_PUBLIC_URL, " https://app.example.com/ "),
            ]),
            "http://127.0.0.1:1",
        )
        .unwrap()
        .unwrap();
        assert_eq!(cfg.issuer, "https://api.example.com");
        assert_eq!(cfg.public_url, "https://app.example.com");
        assert_eq!(cfg.resource(), "https://api.example.com/mcp");
    }

    #[test]
    fn neither_set_is_off_and_local_uses_loopback() {
        assert!(resolve_oauth_config(env_of(&[]), "http://127.0.0.1:7777")
            .unwrap()
            .is_none());
        let cfg = resolve_oauth_config(env_of(&[(ENV_OAUTH_LOCAL, "1")]), "http://127.0.0.1:7777/")
            .unwrap()
            .unwrap();
        assert_eq!(cfg.issuer, "http://127.0.0.1:7777");
        assert_eq!(cfg.public_url, "http://127.0.0.1:7777");
    }

    #[test]
    fn non_url_is_rejected() {
        let err = resolve_oauth_config(
            env_of(&[
                (ENV_OAUTH_ISSUER, "api.example.com"),
                (ENV_PUBLIC_URL, "https://app.example.com"),
            ]),
            "http://127.0.0.1:1",
        );
        assert!(err.is_err());
    }
}
