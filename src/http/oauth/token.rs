//! `POST /oauth/token`: the authorization-code and refresh-token grants for
//! public clients (plan 2026-12-22-002, U5; RFC 6749 §5, RFC 7636, RFC 8707).
//!
//! Codes, verifiers and tokens are never logged. Only their hashes reach the
//! store.

use super::{random_hex, OAuthConfig};
use crate::hashutil::sha256_hex;
use crate::http::AppState;
use crate::store::oauth::ACCESS_TOKEN_TTL;
use crate::store::{NewOAuthTokens, RefreshOutcome, Store};
use axum::extract::rejection::FormRejection;
use axum::extract::{DefaultBodyLimit, Form, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const MAX_BODY_BYTES: usize = 16 * 1024;
/// RFC 7636 §4.1 bounds on `code_verifier`.
const VERIFIER_CHARS: std::ops::RangeInclusive<usize> = 43..=128;

#[derive(Deserialize)]
struct TokenForm {
    grant_type: Option<String>,
    code: Option<String>,
    redirect_uri: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
    resource: Option<String>,
}

/// A refused token request, rendered as RFC 6749 §5.2 JSON.
#[derive(Debug, PartialEq, Eq)]
struct TokenError {
    status: StatusCode,
    error: &'static str,
    description: &'static str,
}

impl TokenError {
    fn bad(error: &'static str, description: &'static str) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            error,
            description,
        }
    }

    fn invalid_request(description: &'static str) -> Self {
        Self::bad("invalid_request", description)
    }

    /// One message for every grant failure, so a caller cannot learn which
    /// binding was wrong.
    fn invalid_grant() -> Self {
        Self::bad(
            "invalid_grant",
            "the grant is invalid, expired or was already used",
        )
    }

    fn invalid_client() -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            error: "invalid_client",
            description: "only public clients are supported: send no client authentication",
        }
    }

    fn server(context: &str, e: crate::KurultaiError) -> Self {
        tracing::warn!(error = %e, context, "oauth token request failed");
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            error: "server_error",
            description: "the token request failed",
        }
    }
}

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/oauth/token", post(token))
        .route_layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
}

fn respond(status: StatusCode, body: Value) -> Response {
    let mut res = (status, Json(body)).into_response();
    let headers = res.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    res
}

fn error_response(e: TokenError) -> Response {
    let mut res = respond(
        e.status,
        json!({ "error": e.error, "error_description": e.description }),
    );
    if e.status == StatusCode::UNAUTHORIZED {
        res.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Basic realm=\"oauth\""),
        );
    }
    res
}

fn uses_basic_auth(headers: &HeaderMap) -> bool {
    headers.get_all(header::AUTHORIZATION).iter().any(|value| {
        value
            .as_bytes()
            .get(..5)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case(b"basic"))
    })
}

/// A parameter sent without a value counts as omitted (RFC 6749 §3.2).
fn present(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|v| !v.is_empty())
}

fn required<'a>(value: &'a Option<String>, missing: &'static str) -> Result<&'a str, TokenError> {
    present(value).ok_or_else(|| TokenError::invalid_request(missing))
}

fn is_code_verifier(verifier: &str) -> bool {
    VERIFIER_CHARS.contains(&verifier.len())
        && verifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
}

/// Comparison whose duration does not depend on where the inputs differ.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let diff = a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y));
    std::hint::black_box(diff) == 0
}

/// PKCE S256: `BASE64URL(SHA256(verifier)) == challenge`.
fn pkce_matches(verifier: &str, challenge: &str) -> bool {
    let computed = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    constant_time_eq(computed.as_bytes(), challenge.as_bytes())
}

fn same_resource(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

/// A fresh access and refresh token. Only their hashes are stored.
struct TokenPair {
    access: String,
    refresh: String,
}

impl TokenPair {
    fn generate() -> Self {
        Self {
            access: random_hex(),
            refresh: random_hex(),
        }
    }

    fn response(self) -> Response {
        respond(
            StatusCode::OK,
            json!({
                "access_token": self.access,
                "token_type": "Bearer",
                "expires_in": ACCESS_TOKEN_TTL.num_seconds(),
                "refresh_token": self.refresh,
            }),
        )
    }
}

/// Housekeeping on token writes. The tokens are already issued, so a failure
/// is only logged.
async fn prune(store: &dyn Store) {
    if let Err(e) = store.oauth_prune(Utc::now()).await {
        tracing::warn!(error = %e, "oauth prune failed");
    }
}

async fn exchange_code(store: &dyn Store, form: &TokenForm) -> Result<TokenPair, TokenError> {
    let code = required(&form.code, "code is required")?;
    let redirect_uri = required(&form.redirect_uri, "redirect_uri is required")?;
    let client_id = required(&form.client_id, "client_id is required")?;
    let verifier = required(&form.code_verifier, "code_verifier is required")?;
    if !is_code_verifier(verifier) {
        return Err(TokenError::invalid_request(
            "code_verifier must be 43 to 128 unreserved characters",
        ));
    }

    // Taken before the binding checks: a failed attempt burns the code.
    let grant = store
        .oauth_take_code(&sha256_hex(code), Utc::now())
        .await
        .map_err(|e| TokenError::server("take code", e))?
        .ok_or_else(TokenError::invalid_grant)?;
    let bound = grant.client_id == client_id
        && grant.redirect_uri == redirect_uri
        && pkce_matches(verifier, &grant.code_challenge)
        && present(&form.resource).is_none_or(|r| same_resource(r, &grant.resource));
    if !bound {
        return Err(TokenError::invalid_grant());
    }

    let pair = TokenPair::generate();
    let tokens = NewOAuthTokens {
        client_id: grant.client_id,
        agent_id: grant.agent_id,
        instance_id: grant.instance_id,
        resource: grant.resource,
        access_hash: sha256_hex(&pair.access),
        refresh_hash: sha256_hex(&pair.refresh),
    };
    let now = Utc::now();
    store
        .oauth_issue_tokens(&tokens, now)
        .await
        .map_err(|e| TokenError::server("issue tokens", e))?;
    // The seat may have been revoked after consent; such a pair never leaves.
    store
        .resolve_oauth_access(&tokens.access_hash, now)
        .await
        .map_err(|e| TokenError::server("verify seat", e))?
        .ok_or_else(TokenError::invalid_grant)?;
    Ok(pair)
}

async fn refresh(
    store: &dyn Store,
    cfg: &OAuthConfig,
    form: &TokenForm,
) -> Result<TokenPair, TokenError> {
    let presented = required(&form.refresh_token, "refresh_token is required")?;
    let client_id = required(&form.client_id, "client_id is required")?;
    // Checked before rotating, so a wrong resource does not spend the token.
    if present(&form.resource).is_some_and(|r| !same_resource(r, &cfg.resource())) {
        return Err(TokenError::invalid_grant());
    }

    let pair = TokenPair::generate();
    let outcome = store
        .oauth_rotate_refresh(
            &sha256_hex(presented),
            client_id,
            &sha256_hex(&pair.access),
            &sha256_hex(&pair.refresh),
            Utc::now(),
        )
        .await
        .map_err(|e| TokenError::server("rotate refresh", e))?;
    match outcome {
        RefreshOutcome::Rotated(_) => Ok(pair),
        RefreshOutcome::GraceReplay(grant) => {
            tracing::debug!(family_id = %grant.family_id, "oauth refresh replayed within grace");
            Ok(pair)
        }
        RefreshOutcome::Invalid => Err(TokenError::invalid_grant()),
        RefreshOutcome::ReuseDetected => {
            tracing::warn!(
                client_id = %client_id,
                "oauth refresh token reused after rotation; token family revoked"
            );
            Err(TokenError::invalid_grant())
        }
    }
}

async fn grant(
    state: &AppState,
    headers: &HeaderMap,
    form: &TokenForm,
) -> Result<TokenPair, TokenError> {
    if uses_basic_auth(headers) || form.client_secret.is_some() {
        return Err(TokenError::invalid_client());
    }
    let Some(cfg) = state.oauth.as_deref() else {
        return Err(TokenError {
            status: StatusCode::NOT_FOUND,
            error: "invalid_request",
            description: "OAuth is not configured",
        });
    };
    let store = state.brain.store();
    let pair = match required(&form.grant_type, "grant_type is required")? {
        "authorization_code" => exchange_code(store.as_ref(), form).await?,
        "refresh_token" => refresh(store.as_ref(), cfg, form).await?,
        _ => {
            return Err(TokenError::bad(
                "unsupported_grant_type",
                "grant_type must be authorization_code or refresh_token",
            ))
        }
    };
    prune(store.as_ref()).await;
    Ok(pair)
}

async fn token(
    State(state): State<AppState>,
    headers: HeaderMap,
    form: Result<Form<TokenForm>, FormRejection>,
) -> Response {
    let form = match form {
        Ok(Form(form)) => form,
        Err(rejection) => {
            let status = if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                StatusCode::PAYLOAD_TOO_LARGE
            } else {
                StatusCode::BAD_REQUEST
            };
            return error_response(TokenError {
                status,
                error: "invalid_request",
                description:
                    "send application/x-www-form-urlencoded, at most 16 KB, each parameter once",
            });
        }
    };
    match grant(&state, &headers, &form).await {
        Ok(pair) => pair.response(),
        Err(e) => error_response(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_the_rfc_7636_shape() {
        let verifier = "kurultai-test-verifier-0123456789-ABCDEFG.~_";
        let challenge = "eTDwXs_bzuqXC2zPJYNH-cQ73ST7mCPfgeZN3Yau6Q4";
        assert!(pkce_matches(verifier, challenge));
        assert!(!pkce_matches(verifier, &challenge[..42]));
        assert!(!pkce_matches(&verifier[..43], challenge));
        assert!(!pkce_matches(verifier, verifier));
    }

    #[test]
    fn verifier_length_and_alphabet() {
        assert!(is_code_verifier(&"a".repeat(43)));
        assert!(is_code_verifier(&"~".repeat(128)));
        assert!(!is_code_verifier(&"a".repeat(42)));
        assert!(!is_code_verifier(&"a".repeat(129)));
        assert!(!is_code_verifier(&format!("{}=", "a".repeat(43))));
        assert!(!is_code_verifier(&format!("{}é", "a".repeat(43))));
    }

    #[test]
    fn basic_scheme_is_detected_case_insensitively() {
        let with = |v: &'static str| {
            let mut h = HeaderMap::new();
            h.insert(header::AUTHORIZATION, HeaderValue::from_static(v));
            uses_basic_auth(&h)
        };
        assert!(with("Basic abc"));
        assert!(with("basic abc"));
        assert!(!with("Bearer abc"));
        assert!(!uses_basic_auth(&HeaderMap::new()));
    }
}
