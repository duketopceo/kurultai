//! Standard MCP OAuth for hosted `/mcp` (MCP auth spec 2025-06-18).
//!
//! Lets any spec-following MCP client (Macro, Claude, Cursor, `mcp-remote`)
//! sign in to a hosted instance without a pasted shared secret:
//!
//! 1. `POST /mcp` without a credential → 401 carrying
//!    `WWW-Authenticate: Bearer resource_metadata=".../.well-known/oauth-protected-resource/mcp"`.
//! 2. `GET /.well-known/oauth-protected-resource[/mcp]` (RFC 9728) names this
//!    server as its own authorization server.
//! 3. `GET /.well-known/oauth-authorization-server` (RFC 8414).
//! 4. `POST /oauth/register` (RFC 7591) — stateless: the `client_id` is the
//!    client's redirect URIs + name, HMAC-signed with a key derived from the
//!    MCP HTTP secret. Nothing is stored; rotating the secret invalidates
//!    registered clients (they re-register).
//! 5. `GET /oauth/authorize` — consent page on the **human** host (the one
//!    behind Cloudflare Access). The signed-in human is resolved with the same
//!    gate `/connect` uses ([`super::device::approver_identity`]): CF Access JWT
//!    → hub API key → loopback. Approving issues a single-use, 5-minute code
//!    bound to `(client_id, redirect_uri, S256 code_challenge)`.
//! 6. `POST /oauth/token` — `authorization_code` + PKCE. The access token is an
//!    ordinary agent seat token (`Store::issue_agent_seat_token`), so it is
//!    validated by the existing `/mcp` seat path, listed/revoked with the other
//!    agent keys, and stamped with the approving human.
//!
//! The shared-secret and seat-token bearers `/mcp` already accepted keep working
//! unchanged. Authorization codes live in memory: the brain store is a local
//! SQLite file, so a deployment is one process, and a restart mid-sign-in only
//! means the user clicks "connect" again.

use super::device::{approver_identity, same_origin_form_post, RESERVED_CODENAMES};
use super::device_auth::{human_base_url, request_scheme};
use super::AppState;
use axum::extract::{ConnectInfo, Form, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Set to `off` / `0` / `false` to keep `/mcp` shared-secret-only (no discovery,
/// no `/oauth/*` routes, no `WWW-Authenticate` challenge).
pub const ENV_MCP_OAUTH: &str = "KURULTAI_MCP_OAUTH";

const CODE_TTL: Duration = Duration::from_secs(300);
const MAX_PENDING_CODES: usize = 1024;
const MAX_REDIRECT_URIS: usize = 10;
const MAX_URI_LEN: usize = 2048;
const CLIENT_ID_PREFIX: &str = "kmc_";
const DEFAULT_CODENAME: &str = "mcp-client";

/// Whether hosted MCP OAuth is enabled (default on when `/mcp` is mounted).
pub fn oauth_enabled_from_env() -> bool {
    !matches!(
        std::env::var(ENV_MCP_OAUTH)
            .ok()
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref(),
        Some("off" | "0" | "false" | "no")
    )
}

/// `{scheme}://{host}` of the API host the client is talking to. This is the
/// issuer and the base of the protected resource (`{base}/mcp`).
pub(crate) fn api_base_url(headers: &HeaderMap) -> String {
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("localhost");
    format!("{}://{}", request_scheme(headers), host)
}

/// `WWW-Authenticate` value for a 401 from `/mcp` (RFC 9728 §5.1).
pub(crate) fn mcp_challenge(headers: &HeaderMap) -> String {
    format!(
        "Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource/mcp\"",
        api_base_url(headers)
    )
}

#[derive(Clone)]
pub(crate) struct OAuthState {
    app: AppState,
    signing_key: Arc<[u8; 32]>,
    codes: Arc<Mutex<HashMap<String, PendingCode>>>,
}

impl OAuthState {
    /// `mcp_secret` is the MCP HTTP shared secret; the client-id signing key is
    /// derived from it (domain-separated), never the secret itself.
    pub(crate) fn new(app: AppState, mcp_secret: &str) -> Self {
        let mut h = Sha256::new();
        h.update(b"kurultai-mcp-oauth-client-id-v1\0");
        h.update(mcp_secret.as_bytes());
        let mut key = [0u8; 32];
        key.copy_from_slice(&h.finalize());
        Self {
            app,
            signing_key: Arc::new(key),
            codes: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

#[derive(Debug, Clone)]
struct PendingCode {
    client_id: String,
    redirect_uri: String,
    code_challenge: String,
    codename: String,
    instance_id: String,
    approver: String,
    expires: Instant,
}

pub(crate) fn routes(state: OAuthState) -> Router {
    Router::new()
        .route(
            "/.well-known/oauth-protected-resource",
            get(protected_resource_metadata),
        )
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(protected_resource_metadata),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(authorization_server_metadata),
        )
        .route("/oauth/register", post(register))
        .route("/oauth/authorize", get(authorize_get).post(authorize_post))
        .route("/oauth/token", post(token))
        .with_state(state)
}

// ── Discovery ────────────────────────────────────────────────────────────────

async fn protected_resource_metadata(headers: HeaderMap) -> Response {
    let base = api_base_url(&headers);
    Json(serde_json::json!({
        "resource": format!("{base}/mcp"),
        "authorization_servers": [base],
        "bearer_methods_supported": ["header"],
        "resource_name": "Kurultai",
    }))
    .into_response()
}

async fn authorization_server_metadata(headers: HeaderMap) -> Response {
    let base = api_base_url(&headers);
    Json(serde_json::json!({
        "issuer": base,
        "authorization_endpoint": format!("{}/oauth/authorize", human_base_url(&headers)),
        "token_endpoint": format!("{base}/oauth/token"),
        "registration_endpoint": format!("{base}/oauth/register"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
    }))
    .into_response()
}

// ── Stateless client registration ────────────────────────────────────────────

#[derive(Debug, serde::Serialize, Deserialize, PartialEq)]
struct ClientClaims {
    /// Registered redirect URIs.
    r: Vec<String>,
    /// Client display name.
    n: String,
}

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    let mut out = [0u8; 32];
    out.copy_from_slice(&outer.finalize());
    out
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn mint_client_id(key: &[u8; 32], claims: &ClientClaims) -> String {
    let body = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).expect("claims serialize"));
    let sig = URL_SAFE_NO_PAD.encode(hmac_sha256(key, body.as_bytes()));
    format!("{CLIENT_ID_PREFIX}{body}.{sig}")
}

fn verify_client_id(key: &[u8; 32], client_id: &str) -> Option<ClientClaims> {
    let rest = client_id.strip_prefix(CLIENT_ID_PREFIX)?;
    let (body, sig) = rest.split_once('.')?;
    let sig = URL_SAFE_NO_PAD.decode(sig).ok()?;
    if !ct_eq(&sig, &hmac_sha256(key, body.as_bytes())) {
        return None;
    }
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(body).ok()?).ok()
}

/// Redirect URIs we will send codes to: https anywhere, http only to loopback
/// (native clients), private-use schemes for desktop apps (`cursor://...`).
/// No fragments, no script/data/file schemes.
fn redirect_uri_allowed(uri: &str) -> bool {
    if uri.len() > MAX_URI_LEN || uri.contains('#') {
        return false;
    }
    let Some((scheme, rest)) = uri.split_once(':') else {
        return false;
    };
    let scheme = scheme.to_ascii_lowercase();
    if scheme.is_empty()
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return false;
    }
    match scheme.as_str() {
        "https" => rest.starts_with("//") && rest.len() > 2,
        "http" => {
            let authority = rest
                .strip_prefix("//")
                .unwrap_or("")
                .split(['/', '?'])
                .next()
                .unwrap_or("");
            let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
            let host = if host.starts_with('[') {
                host.split(']').next().map(|h| format!("{h}]"))
            } else {
                host.split(':').next().map(str::to_string)
            };
            matches!(host.as_deref(), Some("localhost" | "127.0.0.1" | "[::1]"))
        }
        "javascript" | "data" | "file" | "vbscript" | "blob" => false,
        _ => !rest.is_empty(),
    }
}

#[derive(Debug, Deserialize)]
struct RegisterRequest {
    #[serde(default)]
    redirect_uris: Vec<String>,
    #[serde(default)]
    client_name: Option<String>,
    #[serde(default)]
    token_endpoint_auth_method: Option<String>,
}

async fn register(State(state): State<OAuthState>, body: axum::body::Bytes) -> Response {
    let Ok(req) = serde_json::from_slice::<RegisterRequest>(&body) else {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_client_metadata",
            "body must be a JSON client metadata document",
        );
    };
    if req.redirect_uris.is_empty() || req.redirect_uris.len() > MAX_REDIRECT_URIS {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_redirect_uri",
            "between 1 and 10 redirect_uris are required",
        );
    }
    if let Some(bad) = req.redirect_uris.iter().find(|u| !redirect_uri_allowed(u)) {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_redirect_uri",
            &format!("redirect_uri not allowed: {bad}"),
        );
    }
    if let Some(method) = req.token_endpoint_auth_method.as_deref() {
        if method != "none" {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_client_metadata",
                "only public clients (token_endpoint_auth_method=none) are supported",
            );
        }
    }
    let name: String = req
        .client_name
        .unwrap_or_default()
        .trim()
        .chars()
        .take(100)
        .collect();
    let claims = ClientClaims {
        r: req.redirect_uris,
        n: name,
    };
    let client_id = mint_client_id(&state.signing_key, &claims);
    let mut out = serde_json::json!({
        "client_id": client_id,
        "client_id_issued_at": chrono::Utc::now().timestamp(),
        "redirect_uris": claims.r,
        "grant_types": ["authorization_code"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    if !claims.n.is_empty() {
        out["client_name"] = serde_json::Value::String(claims.n);
    }
    (StatusCode::CREATED, no_store(), Json(out)).into_response()
}

// ── Authorization (consent) ──────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize)]
struct AuthorizeParams {
    #[serde(default)]
    response_type: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    redirect_uri: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    code_challenge: String,
    #[serde(default)]
    code_challenge_method: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    /// Consent form only: `approve` | `deny`.
    #[serde(default)]
    action: Option<String>,
}

/// A request that passed client + redirect checks. Errors before this point
/// must not redirect (the redirect target is not trusted yet).
struct ValidRequest {
    client: ClientClaims,
    redirect_uri: String,
}

enum AuthorizeError {
    /// Show an error page; never redirect.
    Page(StatusCode, String),
    /// Redirect back to the client with `error=...`.
    Redirect(String, &'static str, String),
}

fn validate_authorize(
    state: &OAuthState,
    p: &AuthorizeParams,
) -> Result<ValidRequest, AuthorizeError> {
    let Some(client) = verify_client_id(&state.signing_key, &p.client_id) else {
        return Err(AuthorizeError::Page(
            StatusCode::BAD_REQUEST,
            "Unknown client — the app should register again.".into(),
        ));
    };
    let redirect_uri = match p.redirect_uri.as_deref().filter(|u| !u.is_empty()) {
        Some(u) if client.r.iter().any(|r| r == u) => u.to_string(),
        Some(_) => {
            return Err(AuthorizeError::Page(
                StatusCode::BAD_REQUEST,
                "redirect_uri does not match the registered client.".into(),
            ))
        }
        None if client.r.len() == 1 => client.r[0].clone(),
        None => {
            return Err(AuthorizeError::Page(
                StatusCode::BAD_REQUEST,
                "redirect_uri is required.".into(),
            ))
        }
    };
    let bounce = |code: &'static str, msg: &str| {
        AuthorizeError::Redirect(redirect_uri.clone(), code, msg.to_string())
    };
    if p.response_type != "code" {
        return Err(bounce(
            "unsupported_response_type",
            "response_type must be code",
        ));
    }
    if p.code_challenge_method.as_deref() != Some("S256") {
        return Err(bounce(
            "invalid_request",
            "PKCE with code_challenge_method=S256 is required",
        ));
    }
    if p.code_challenge.len() != 43
        || !p
            .code_challenge
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(bounce("invalid_request", "malformed code_challenge"));
    }
    Ok(ValidRequest {
        client,
        redirect_uri,
    })
}

fn redirect_with(redirect_uri: &str, pairs: &[(&str, &str)]) -> Response {
    let mut url = redirect_uri.to_string();
    let mut sep = if url.contains('?') { '&' } else { '?' };
    for (k, v) in pairs {
        url.push(sep);
        url.push_str(k);
        url.push('=');
        url.push_str(&urlencode(v));
        sep = '&';
    }
    Redirect::to(&url).into_response()
}

fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn authorize_error_response(err: AuthorizeError, state_param: Option<&str>) -> Response {
    match err {
        AuthorizeError::Page(status, msg) => (
            status,
            page_headers(),
            Html(message_page("Sign-in failed", &msg)),
        )
            .into_response(),
        AuthorizeError::Redirect(uri, code, msg) => {
            let mut pairs = vec![("error", code), ("error_description", msg.as_str())];
            if let Some(s) = state_param {
                pairs.push(("state", s));
            }
            redirect_with(&uri, &pairs)
        }
    }
}

/// Agent codename for a client: its registered name, slugged (`Macro` → `macro`).
fn codename_for(client_name: &str) -> String {
    let mut slug = String::new();
    for c in client_name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() >= 32 {
            break;
        }
    }
    let slug = slug.trim_end_matches('-').to_string();
    if slug.is_empty()
        || RESERVED_CODENAMES
            .iter()
            .any(|r| slug.eq_ignore_ascii_case(r))
    {
        DEFAULT_CODENAME.to_string()
    } else {
        slug
    }
}

async fn authorize_get(
    State(state): State<OAuthState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(p): Query<AuthorizeParams>,
) -> Response {
    let valid = match validate_authorize(&state, &p) {
        Ok(v) => v,
        Err(e) => return authorize_error_response(e, p.state.as_deref()),
    };
    let approver = match approver_identity(&state.app, &headers, Some(peer)).await {
        Ok(a) => a,
        Err((status, _)) => {
            return (
                status,
                page_headers(),
                Html(message_page(
                    "Sign in required",
                    "Open this page through the Kurultai sign-in (Cloudflare Access) host.",
                )),
            )
                .into_response()
        }
    };
    (page_headers(), Html(consent_page(&p, &valid, &approver))).into_response()
}

async fn authorize_post(
    State(state): State<OAuthState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(p): Form<AuthorizeParams>,
) -> Response {
    if !same_origin_form_post(&headers) {
        return (
            StatusCode::FORBIDDEN,
            page_headers(),
            Html(message_page(
                "Sign-in failed",
                "Cross-origin form post rejected.",
            )),
        )
            .into_response();
    }
    let valid = match validate_authorize(&state, &p) {
        Ok(v) => v,
        Err(e) => return authorize_error_response(e, p.state.as_deref()),
    };
    let approver = match approver_identity(&state.app, &headers, Some(peer)).await {
        Ok(a) => a,
        Err((status, _)) => {
            return (
                status,
                page_headers(),
                Html(message_page(
                    "Sign in required",
                    "No signed-in identity found.",
                )),
            )
                .into_response()
        }
    };
    let state_param = p.state.as_deref();
    if p.action.as_deref() != Some("approve") {
        return authorize_error_response(
            AuthorizeError::Redirect(
                valid.redirect_uri,
                "access_denied",
                "the user denied the request".into(),
            ),
            state_param,
        );
    }

    let code = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let pending = PendingCode {
        client_id: p.client_id.clone(),
        redirect_uri: valid.redirect_uri.clone(),
        code_challenge: p.code_challenge.clone(),
        codename: codename_for(&valid.client.n),
        instance_id: format!("oauth:{approver}"),
        approver,
        expires: Instant::now() + CODE_TTL,
    };
    {
        let mut codes = state.codes.lock().expect("oauth code map poisoned");
        let now = Instant::now();
        codes.retain(|_, c| c.expires > now);
        if codes.len() >= MAX_PENDING_CODES {
            return authorize_error_response(
                AuthorizeError::Redirect(
                    valid.redirect_uri,
                    "temporarily_unavailable",
                    "too many pending sign-ins; retry shortly".into(),
                ),
                state_param,
            );
        }
        codes.insert(code.clone(), pending);
    }
    let mut pairs = vec![("code", code.as_str())];
    if let Some(s) = state_param {
        pairs.push(("state", s));
    }
    redirect_with(&valid.redirect_uri, &pairs)
}

// ── Token endpoint ───────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct TokenRequest {
    #[serde(default)]
    grant_type: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    redirect_uri: Option<String>,
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    code_verifier: String,
}

/// `client_id` from HTTP Basic (`client_id:` with empty secret), if present.
fn basic_client_id(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, b64) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .ok()?;
    let decoded = String::from_utf8(decoded).ok()?;
    let user = decoded.split(':').next()?;
    Some(percent_decode(user))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(b) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn pkce_s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn verifier_well_formed(v: &str) -> bool {
    (43..=128).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
}

async fn token(
    State(state): State<OAuthState>,
    headers: HeaderMap,
    Form(req): Form<TokenRequest>,
) -> Response {
    if req.grant_type != "authorization_code" {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "unsupported_grant_type",
            "only authorization_code is supported",
        );
    }
    let Some(client_id) = req
        .client_id
        .clone()
        .filter(|c| !c.is_empty())
        .or_else(|| basic_client_id(&headers))
    else {
        return oauth_error(
            StatusCode::UNAUTHORIZED,
            "invalid_client",
            "client_id is required",
        );
    };
    if verify_client_id(&state.signing_key, &client_id).is_none() {
        return oauth_error(StatusCode::UNAUTHORIZED, "invalid_client", "unknown client");
    }
    // Single use: the code leaves the map whether or not the rest checks out.
    let pending = state
        .codes
        .lock()
        .expect("oauth code map poisoned")
        .remove(&req.code);
    let Some(pending) = pending.filter(|c| c.expires > Instant::now()) else {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_grant",
            "unknown, used or expired code",
        );
    };
    if pending.client_id != client_id {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_grant",
            "code was issued to another client",
        );
    }
    if let Some(uri) = req.redirect_uri.as_deref() {
        if uri != pending.redirect_uri {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_grant",
                "redirect_uri mismatch",
            );
        }
    }
    if !verifier_well_formed(&req.code_verifier)
        || !ct_eq(
            pkce_s256(&req.code_verifier).as_bytes(),
            pending.code_challenge.as_bytes(),
        )
    {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_grant",
            "PKCE verification failed",
        );
    }

    let (agent, access_token) = match state
        .app
        .brain
        .store()
        .issue_agent_seat_token(&pending.codename, &pending.instance_id, &pending.approver)
        .await
    {
        Ok(pair) => pair,
        Err(e) => {
            tracing::warn!(error = %e, "oauth seat token issue failed");
            return oauth_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "server_error",
                "could not issue a token",
            );
        }
    };
    tracing::info!(
        codename = %agent.codename,
        seat = %pending.instance_id,
        approver = %pending.approver,
        "mcp oauth: issued seat token"
    );
    (
        no_store(),
        Json(serde_json::json!({
            "access_token": access_token,
            "token_type": "Bearer",
        })),
    )
        .into_response()
}

// ── Helpers ──────────────────────────────────────────────────────────────────

fn no_store() -> [(header::HeaderName, HeaderValue); 2] {
    [
        (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        (header::PRAGMA, HeaderValue::from_static("no-cache")),
    ]
}

fn page_headers() -> [(header::HeaderName, HeaderValue); 3] {
    [
        (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        (header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY")),
        (
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("frame-ancestors 'none'"),
        ),
    ]
}

fn oauth_error(status: StatusCode, code: &str, description: &str) -> Response {
    (
        status,
        no_store(),
        Json(serde_json::json!({ "error": code, "error_description": description })),
    )
        .into_response()
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

const PAGE_STYLE: &str = r#"body { font-family: system-ui, -apple-system, sans-serif; background: #0a0a0a; color: #e5e5e5; display: flex; align-items: center; justify-content: center; min-height: 100vh; margin: 0; }
.card { background: #141414; border: 1px solid #2a2a2a; border-radius: 12px; padding: 2rem; max-width: 440px; width: 100%; box-shadow: 0 10px 40px rgba(0,0,0,0.5); }
h1 { margin-top: 0; font-size: 1.25rem; color: #fff; }
p { color: #a3a3a3; line-height: 1.5; word-break: break-word; }
.row { display: flex; gap: 0.75rem; margin-top: 1rem; }
button { flex: 1; padding: 0.75rem; border: none; border-radius: 6px; font-weight: 600; cursor: pointer; }
.approve { background: #7c3aed; color: #fff; }
.deny { background: #262626; color: #a3a3a3; }"#;

fn message_page(title: &str, message: &str) -> String {
    format!(
        r#"<!DOCTYPE html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>{t}</title><style>{PAGE_STYLE}</style></head><body><div class="card"><h1>{t}</h1><p>{m}</p></div></body></html>"#,
        t = html_escape(title),
        m = html_escape(message),
    )
}

fn consent_page(p: &AuthorizeParams, valid: &ValidRequest, approver: &str) -> String {
    let name = if valid.client.n.is_empty() {
        "An MCP client"
    } else {
        &valid.client.n
    };
    let host = valid
        .redirect_uri
        .split_once("://")
        .map(|(_, r)| r.split(['/', '?']).next().unwrap_or(r))
        .unwrap_or(&valid.redirect_uri);
    let hidden = |k: &str, v: &str| {
        format!(
            r#"<input type="hidden" name="{}" value="{}">"#,
            html_escape(k),
            html_escape(v)
        )
    };
    let mut fields = String::new();
    fields.push_str(&hidden("response_type", "code"));
    fields.push_str(&hidden("client_id", &p.client_id));
    fields.push_str(&hidden("redirect_uri", &valid.redirect_uri));
    fields.push_str(&hidden("code_challenge", &p.code_challenge));
    fields.push_str(&hidden("code_challenge_method", "S256"));
    if let Some(s) = &p.state {
        fields.push_str(&hidden("state", s));
    }
    if let Some(s) = &p.scope {
        fields.push_str(&hidden("scope", s));
    }
    format!(
        r#"<!DOCTYPE html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Connect to Kurultai</title><style>{PAGE_STYLE}</style></head><body><div class="card">
<h1>Connect {name} to Kurultai</h1>
<p>Signed in as <strong>{approver}</strong>.</p>
<p><strong>{name}</strong> will get an agent key (codename <strong>{codename}</strong>) and return to <strong>{host}</strong>. You can revoke it later from the agents list.</p>
<form method="post" action="/oauth/authorize">{fields}
<div class="row"><button class="approve" type="submit" name="action" value="approve">Allow</button><button class="deny" type="submit" name="action" value="deny">Deny</button></div>
</form></div></body></html>"#,
        name = html_escape(name),
        approver = html_escape(approver),
        codename = html_escape(&codename_for(&valid.client.n)),
        host = html_escape(host),
    )
}

#[cfg(test)]
mod tests;
