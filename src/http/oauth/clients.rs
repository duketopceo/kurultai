//! Client metadata rules shared by DCR and CIMD, and the RFC 7591 Dynamic
//! Client Registration endpoint (public clients only).

use super::no_store_json;
use crate::http::AppState;
use crate::store::{ClientKind, NewOAuthClient, Store};
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::post;
use axum::{Extension, Router};
use chrono::Utc;
use reqwest::Url;
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

const MAX_BODY_BYTES: usize = 16 * 1024;
const MAX_REDIRECT_URIS: usize = 5;
const MAX_REDIRECT_URI_CHARS: usize = 512;
/// Longer client names are truncated, not rejected.
const MAX_CLIENT_NAME_CHARS: usize = 100;
const DEFAULT_CLIENT_NAME: &str = "Unnamed client";
const MAX_DCR_CLIENTS: u64 = 1000;
const RATE_LIMIT: usize = 20;
const RATE_WINDOW: Duration = Duration::from_secs(60);
const GRANT_TYPES: [&str; 2] = ["authorization_code", "refresh_token"];
const RESPONSE_TYPES: [&str; 1] = ["code"];
/// Cursor's fixed callback. The only custom scheme accepted, and only verbatim.
const CURSOR_REDIRECT: &str = "cursor://anysphere.cursor-mcp/oauth/callback";
const LOOPBACK_PREFIXES: [&str; 3] = ["http://127.0.0.1", "http://[::1]", "http://localhost"];

/// Split a plain-HTTP loopback redirect into its host prefix and the part
/// after the optional port. `None` for anything that is not loopback.
fn split_loopback(uri: &str) -> Option<(&'static str, &str)> {
    LOOPBACK_PREFIXES.iter().find_map(|prefix| {
        let rest = uri.strip_prefix(prefix)?;
        let rest = match rest.strip_prefix(':') {
            Some(after) => {
                let end = after
                    .find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(after.len());
                after[..end].parse::<u16>().ok()?;
                &after[end..]
            }
            None => rest,
        };
        (rest.is_empty() || rest.starts_with('/') || rest.starts_with('?'))
            .then_some((*prefix, rest))
    })
}

/// True for `http://127.0.0.1`, `http://[::1]` and `http://localhost` redirects.
pub fn is_loopback_redirect(uri: &str) -> bool {
    split_loopback(uri).is_some()
}

/// True for a redirect handled by an app on the user's own computer.
pub fn is_native_redirect(uri: &str) -> bool {
    is_loopback_redirect(uri) || uri == CURSOR_REDIRECT
}

/// Redirect rules: an absolute `https` URL, plain-HTTP loopback on any port,
/// or exactly Cursor's callback. No fragment, userinfo, whitespace or control characters.
pub fn validate_redirect_uri(uri: &str) -> Result<(), &'static str> {
    if uri.chars().count() > MAX_REDIRECT_URI_CHARS {
        return Err("redirect_uri is longer than 512 characters");
    }
    if uri
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err("redirect_uri contains whitespace, control characters or a backslash");
    }
    if uri.contains('#') {
        return Err("redirect_uri must not contain a fragment");
    }
    let url = Url::parse(uri).map_err(|_| "redirect_uri is not an absolute URL")?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("redirect_uri must not contain userinfo");
    }
    if is_native_redirect(uri) || uri.starts_with("https://") {
        Ok(())
    } else {
        Err("redirect_uri must use https unless it is a loopback address")
    }
}

/// Match a requested redirect against a registered one: exact string equality,
/// except that the port of a loopback redirect may differ (RFC 8252 §7.3).
pub fn redirect_uri_matches(registered: &str, requested: &str) -> bool {
    if validate_redirect_uri(requested).is_err() {
        return false;
    }
    if registered == requested {
        return true;
    }
    matches!(
        (split_loopback(registered), split_loopback(requested)),
        (Some(a), Some(b)) if a == b
    )
}

/// Parse and validate a `redirect_uris` member (1..=5 entries).
pub(super) fn parse_redirect_uris(value: Option<&Value>) -> Result<Vec<String>, &'static str> {
    let list = value
        .and_then(Value::as_array)
        .ok_or("redirect_uris must be a non-empty array")?;
    if list.is_empty() || list.len() > MAX_REDIRECT_URIS {
        return Err("redirect_uris must contain between 1 and 5 entries");
    }
    list.iter()
        .map(|v| {
            let uri = v.as_str().ok_or("redirect_uris entries must be strings")?;
            validate_redirect_uri(uri)?;
            Ok(uri.to_string())
        })
        .collect()
}

/// Invisible and bidirectional-override characters that could disguise a name.
fn is_deceptive(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// Strip control and deceptive characters and truncate to 100 characters.
/// `None` when nothing printable remains.
pub(super) fn clean_client_name(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control() && !is_deceptive(*c))
        .take(MAX_CLIENT_NAME_CHARS)
        .collect();
    let cleaned = cleaned.trim();
    (!cleaned.is_empty()).then(|| cleaned.to_string())
}

/// Only public clients are supported: the auth method is absent or `none`.
pub(super) fn is_public_client(doc: &Map<String, Value>) -> bool {
    match doc.get("token_endpoint_auth_method") {
        None => true,
        Some(v) => v.as_str() == Some("none"),
    }
}

/// Process-wide rolling-window limiter. It is deliberately not keyed by client
/// IP: behind the tunnel only forgeable headers carry one.
#[derive(Debug, Default)]
struct RegistrationWindow {
    hits: VecDeque<Instant>,
}

impl RegistrationWindow {
    /// `Err` holds how long until the window frees a slot.
    fn try_admit(&mut self, now: Instant) -> Result<(), Duration> {
        while self
            .hits
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= RATE_WINDOW)
        {
            self.hits.pop_front();
        }
        if self.hits.len() >= RATE_LIMIT {
            let oldest = self.hits.front().copied().unwrap_or(now);
            return Err(RATE_WINDOW.saturating_sub(now.saturating_duration_since(oldest)));
        }
        self.hits.push_back(now);
        Ok(())
    }
}

/// Held across the cap check and insert so concurrent requests cannot
/// overshoot the stored-client cap.
type Admission = Arc<Mutex<RegistrationWindow>>;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/oauth/register", post(register))
        .route_layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .route_layer(Extension(Admission::default()))
}

fn oauth_error(status: StatusCode, error: &str, description: &str) -> Response {
    no_store_json(
        status,
        json!({ "error": error, "error_description": description }),
    )
}

/// A temporary refusal that says when to come back.
fn unavailable(status: StatusCode, description: &str, retry_after_secs: u64) -> Response {
    let mut res = oauth_error(status, "temporarily_unavailable", description);
    res.headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(retry_after_secs));
    res
}

fn invalid_metadata(description: &str) -> Response {
    oauth_error(
        StatusCode::BAD_REQUEST,
        "invalid_client_metadata",
        description,
    )
}

/// Validate an optional string array that must be a subset of `allowed`.
fn subset(
    doc: &Map<String, Value>,
    key: &str,
    allowed: &[&str],
) -> Result<Vec<String>, &'static str> {
    let all = || allowed.iter().map(|s| s.to_string()).collect();
    let Some(value) = doc.get(key) else {
        return Ok(all());
    };
    let list = value.as_array().ok_or("must be an array of strings")?;
    if list.is_empty() {
        return Ok(all());
    }
    list.iter()
        .map(|v| {
            v.as_str()
                .filter(|s| allowed.contains(s))
                .map(str::to_string)
                .ok_or("contains an unsupported value")
        })
        .collect()
}

struct Registration {
    client_name: String,
    redirect_uris: Vec<String>,
    grant_types: Vec<String>,
    response_types: Vec<String>,
}

fn parse_registration(body: &[u8]) -> Result<Registration, Box<Response>> {
    let doc: Map<String, Value> = serde_json::from_slice(body)
        .map_err(|_| Box::new(invalid_metadata("body must be a JSON object")))?;
    if !is_public_client(&doc) {
        return Err(Box::new(invalid_metadata(
            "only public clients are supported: token_endpoint_auth_method must be \"none\"",
        )));
    }
    let redirect_uris = parse_redirect_uris(doc.get("redirect_uris")).map_err(|reason| {
        Box::new(oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_redirect_uri",
            reason,
        ))
    })?;
    let client_name = match doc.get("client_name") {
        None | Some(Value::Null) => DEFAULT_CLIENT_NAME.to_string(),
        Some(Value::String(s)) => {
            clean_client_name(s).unwrap_or_else(|| DEFAULT_CLIENT_NAME.to_string())
        }
        Some(_) => return Err(Box::new(invalid_metadata("client_name must be a string"))),
    };
    let grant_types = subset(&doc, "grant_types", &GRANT_TYPES)
        .map_err(|e| Box::new(invalid_metadata(&format!("grant_types {e}"))))?;
    let response_types = subset(&doc, "response_types", &RESPONSE_TYPES)
        .map_err(|e| Box::new(invalid_metadata(&format!("response_types {e}"))))?;
    Ok(Registration {
        client_name,
        redirect_uris,
        grant_types,
        response_types,
    })
}

fn store_failure(context: &str, e: crate::KurultaiError) -> Response {
    tracing::warn!(error = %e, context, "oauth client registration failed");
    oauth_error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "server_error",
        "registration failed",
    )
}

async fn register(
    State(state): State<AppState>,
    Extension(admission): Extension<Admission>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let body = match body {
        Ok(body) => body,
        Err(rejection) => {
            return oauth_error(
                rejection.status(),
                "invalid_client_metadata",
                "request body is unreadable or larger than 16 KB",
            )
        }
    };
    let reg = match parse_registration(&body) {
        Ok(reg) => reg,
        Err(response) => return *response,
    };

    let mut window = admission.lock().await;
    if let Err(wait) = window.try_admit(Instant::now()) {
        // Rounded up, so a client that waits this long is admitted.
        return unavailable(
            StatusCode::TOO_MANY_REQUESTS,
            "registration rate limit reached; retry in a minute",
            wait.as_secs_f64().ceil().max(1.0) as u64,
        );
    }
    store_registration(state.brain.store().as_ref(), reg).await
}

async fn store_registration(store: &dyn Store, reg: Registration) -> Response {
    let now = Utc::now();
    if let Err(e) = store.oauth_prune(now).await {
        return store_failure("prune", e);
    }
    match store.oauth_count_clients(ClientKind::Dcr.as_str()).await {
        // At the cap, a new sign-up displaces the oldest unapproved one.
        Ok(n) if n >= MAX_DCR_CLIENTS => match store.oauth_evict_oldest_unapproved_dcr().await {
            Ok(true) => {}
            Ok(false) => {
                return unavailable(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "registered client limit reached",
                    60,
                )
            }
            Err(e) => return store_failure("evict", e),
        },
        Ok(_) => {}
        Err(e) => return store_failure("count", e),
    }

    let client_id = format!("dcr_{}", uuid::Uuid::new_v4().simple());
    let document = json!({
        "client_id": client_id,
        "client_id_issued_at": now.timestamp(),
        "client_name": reg.client_name,
        "redirect_uris": reg.redirect_uris,
        "grant_types": reg.grant_types,
        "response_types": reg.response_types,
        "token_endpoint_auth_method": "none",
    });
    let client = NewOAuthClient {
        client_id,
        kind: ClientKind::Dcr.as_str().into(),
        client_name: reg.client_name,
        redirect_uris_json: document["redirect_uris"].to_string(),
        metadata_json: document.to_string(),
        cache_expires_at: None,
    };
    match store.oauth_upsert_client(&client, now).await {
        Ok(()) => no_store_json(StatusCode::CREATED, document),
        Err(e) => store_failure("insert", e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_admits_twenty_per_rolling_minute() {
        let mut window = RegistrationWindow::default();
        let start = Instant::now();
        for _ in 0..RATE_LIMIT {
            assert!(window.try_admit(start).is_ok());
        }
        assert_eq!(
            window.try_admit(start + Duration::from_secs(59)),
            Err(Duration::from_secs(1))
        );
        assert!(window.try_admit(start + RATE_WINDOW).is_ok());
    }

    #[test]
    fn loopback_redirect_matches_any_port_only() {
        let reg = "http://127.0.0.1:1234/cb";
        assert!(redirect_uri_matches(reg, "http://127.0.0.1:9999/cb"));
        assert!(redirect_uri_matches(reg, "http://127.0.0.1/cb"));
        assert!(!redirect_uri_matches(reg, "http://localhost:1234/cb"));
        assert!(!redirect_uri_matches(reg, "http://127.0.0.1:1234/other"));
        assert!(!redirect_uri_matches(reg, "http://127.0.0.1:1234/cb?x=1"));
        assert!(!redirect_uri_matches(reg, "http://127.0.0.1:99999/cb"));
        assert!(!redirect_uri_matches(reg, "http://127.0.0.1.evil.test/cb"));
    }

    #[test]
    fn remote_redirect_matches_exactly() {
        let reg = "https://client.example.com/cb";
        assert!(redirect_uri_matches(reg, reg));
        assert!(!redirect_uri_matches(
            reg,
            "https://client.example.com:8443/cb"
        ));
        assert!(!redirect_uri_matches(reg, "https://client.example.com/cb/"));
        assert!(!is_loopback_redirect(reg));
    }
}
