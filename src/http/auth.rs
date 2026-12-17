//! Hub REST auth (public-mode API keys). Solo/loopback default is no auth.

use crate::hashutil::sha256_hex;
use crate::store::{Agent, AgentCredential, Store};
use crate::write_policy::{WriteContext, WriteMode, WriteTransport};
use axum::extract::{FromRequestParts, Request, State};
use axum::http::{header, request::Parts, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

#[cfg(feature = "postgres")]
pub use crate::hub::HubPrincipal;

/// Optional hub principal attached by [`hub_api_auth`] when issued keys are active.
#[derive(Debug, Clone, Default)]
pub struct MaybeHubPrincipal(#[cfg(feature = "postgres")] pub Option<HubPrincipal>);

/// Provenance-aware HTTP read identity from hub middleware extensions.
#[derive(Debug, Clone)]
pub struct HubCallerContext(pub WriteContext);

impl<S> FromRequestParts<S> for HubCallerContext
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(HubCallerContext(write_context_from_parts(parts)))
    }
}

fn write_context_from_parts(parts: &Parts) -> WriteContext {
    if let Some(cred) = parts.extensions.get::<AgentCredential>() {
        let scope = cred.provenance_scope();
        return WriteContext {
            agent_id: scope.agent_id,
            device_id: scope.device_id,
            namespace: None,
            transport: WriteTransport::Http,
            mode: WriteMode::from_env(),
            conversation_id: None,
            message_id: None,
        };
    }
    #[cfg(feature = "postgres")]
    if let Some(p) = parts.extensions.get::<HubPrincipal>() {
        return WriteContext {
            agent_id: Some(p.agent_id.clone()),
            device_id: None,
            namespace: None,
            transport: WriteTransport::Http,
            mode: WriteMode::from_env(),
            conversation_id: None,
            message_id: None,
        };
    }
    WriteContext::from_env(WriteTransport::Http)
}

impl MaybeHubPrincipal {
    #[cfg(feature = "postgres")]
    pub fn team_id(&self) -> Option<&str> {
        self.0.as_ref().map(|p| p.team_id.as_str())
    }

    #[cfg(feature = "postgres")]
    pub fn agent_id(&self) -> Option<&str> {
        self.0.as_ref().map(|p| p.agent_id.as_str())
    }

    #[cfg(not(feature = "postgres"))]
    pub fn team_id(&self) -> Option<&str> {
        None
    }

    #[cfg(not(feature = "postgres"))]
    pub fn agent_id(&self) -> Option<&str> {
        None
    }
}

impl<S> FromRequestParts<S> for MaybeHubPrincipal
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        #[cfg(feature = "postgres")]
        {
            Ok(MaybeHubPrincipal(
                parts.extensions.get::<HubPrincipal>().cloned(),
            ))
        }
        #[cfg(not(feature = "postgres"))]
        {
            let _ = parts;
            Ok(MaybeHubPrincipal())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HubAuth {
    #[default]
    None,
    ApiKey,
}

#[derive(Clone, Default)]
pub struct HubGate {
    pub auth: HubAuth,
    pub api_keys: Vec<String>,
    pub agent_store: Option<Arc<dyn Store>>,
    /// When set, verified Cloudflare Access JWTs satisfy hub auth for
    /// human browser sessions (see [`crate::http::cf_access`]).
    pub cf_access: Option<Arc<crate::http::cf_access::CfAccess>>,
    #[cfg(feature = "postgres")]
    pub key_store: Option<Arc<crate::hub::HubKeyStore>>,
}

impl std::fmt::Debug for HubGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut dbg = f.debug_struct("HubGate");
        dbg.field("auth", &self.auth)
            .field("api_keys_len", &self.api_keys.len())
            .field(
                "agent_store",
                &self.agent_store.as_ref().map(|_| "Some(Store)"),
            );
        #[cfg(feature = "postgres")]
        dbg.field(
            "key_store",
            &self.key_store.as_ref().map(|_| "Some(HubKeyStore)"),
        );
        dbg.finish()
    }
}

pub fn parse_hub_auth(raw: Option<&str>) -> HubAuth {
    match raw.map(str::trim).unwrap_or("") {
        "api_key" | "apikey" => HubAuth::ApiKey,
        _ => HubAuth::None,
    }
}

pub fn parse_hub_bind_all(raw: Option<&str>) -> bool {
    matches!(
        raw.map(str::trim).unwrap_or(""),
        "all" | "0.0.0.0" | "public"
    )
}

pub fn keys_from_csv(raw: Option<&str>) -> Vec<String> {
    raw.unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn resolve_hub_gate_from_env() -> HubGate {
    HubGate {
        auth: parse_hub_auth(std::env::var("KURULTAI_HUB_AUTH").ok().as_deref()),
        api_keys: keys_from_csv(std::env::var("KURULTAI_HUB_API_KEYS").ok().as_deref()),
        agent_store: None,
        cf_access: crate::http::cf_access::resolve_from_env(),
        #[cfg(feature = "postgres")]
        key_store: None,
    }
}

pub fn resolve_bind_all_from_env() -> bool {
    parse_hub_bind_all(std::env::var("KURULTAI_HUB_BIND").ok().as_deref())
}

fn secrets_equal(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.bytes()
        .zip(b.bytes())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
        == 0
}

pub(crate) fn extract_bearer(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    if !value.to_ascii_lowercase().starts_with("bearer ") {
        return None;
    }
    let token = value["bearer ".len()..].trim();
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

fn looks_like_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn token_accepted(token: &str, keys: &[String]) -> bool {
    let hashed = sha256_hex(token);
    keys.iter().any(|k| {
        if looks_like_sha256_hex(k) {
            secrets_equal(k, &hashed)
        } else {
            secrets_equal(k, token)
        }
    })
}

/// Paths exempt from hub API-key authentication (`/health`, `/ui`, `/auth`,
/// the `kurultai connect` device endpoints, and the `/connect` approval page —
/// those routes do their own gating in `http::device`).
pub fn path_requires_hub_auth(path: &str) -> bool {
    if path == "/health" || path.starts_with("/health/") {
        return false;
    }
    if path == "/ui" || path.starts_with("/ui/") {
        return false;
    }
    if path == "/auth" || path.starts_with("/auth/") {
        return false;
    }
    if path.starts_with("/api/device/") {
        return false;
    }
    if path == "/connect" {
        return false;
    }
    // OpenRouter redirect target: browser has no bearer; gated by single-use `state`.
    if path == "/api/openrouter/callback" {
        return false;
    }
    true
}

/// 401 body with a recovery hint for revoked/unknown agent keys.
fn unauthorized_response(hint: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        axum::Json(serde_json::json!({
            "ok": false,
            "error": "unauthorized",
            "hint": hint,
        })),
    )
        .into_response()
}

pub async fn hub_api_auth(
    State(gate): State<HubGate>,
    mut req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    if gate.auth != HubAuth::ApiKey {
        return Ok(next.run(req).await);
    }
    let path = req.uri().path();
    if !path_requires_hub_auth(path) {
        return Ok(next.run(req).await);
    }
    if let Some(token) = extract_bearer(req.headers()) {
        match authorize_bearer(&gate, &mut req, &token).await {
            Ok(true) => return Ok(next.run(req).await),
            Ok(false) => {}
            Err(status) => return Err(status),
        }
    }

    // No bearer (or an unrecognized one): a verified Cloudflare Access JWT
    // satisfies auth for human browser sessions when configured.
    if let Some(cf) = &gate.cf_access {
        if cf.authorize(&mut req).await {
            return Ok(next.run(req).await);
        }
    }

    Ok(unauthorized_response(
        "invalid or revoked credential — run `kurultai connect <instance-url>` to mint a fresh agent key",
    ))
}

/// Check a bearer token against issued hub keys, static API keys, and
/// registered agent keys. `Ok(true)` means authorized (principal inserted into
/// request extensions); `Err` is reserved for store failures (500s).
async fn authorize_bearer(
    gate: &HubGate,
    req: &mut Request,
    token: &str,
) -> Result<bool, StatusCode> {
    #[cfg(feature = "postgres")]
    if let Some(store) = &gate.key_store {
        match store.resolve_token(token).await {
            Ok(Some(principal)) => {
                req.extensions_mut().insert(principal);
                return Ok(true);
            }
            Ok(None) => match store.has_active_keys().await {
                Ok(true) => return Ok(false),
                Ok(false) => {}
                Err(e) => {
                    tracing::warn!(error = %e, "hub key store check failed");
                    return Err(StatusCode::INTERNAL_SERVER_ERROR);
                }
            },
            Err(e) => {
                tracing::warn!(error = %e, "hub key lookup failed");
                return Err(StatusCode::INTERNAL_SERVER_ERROR);
            }
        }
    }

    if token_accepted(token, &gate.api_keys) {
        return Ok(true);
    }

    // Allow registered agent keys as an alternative to hub/system API keys.
    if let Some(store) = &gate.agent_store {
        let hash = sha256_hex(token);
        match store.resolve_agent_credential_by_key_hash(&hash).await {
            Ok(Some(cred)) => {
                let agent = Agent {
                    id: cred.agent.id.clone(),
                    codename: cred.agent.codename.clone(),
                    created_at: cred.agent.created_at.clone(),
                };
                req.extensions_mut().insert(agent);
                req.extensions_mut().insert(cred);
                return Ok(true);
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(error = %e, "agent key lookup failed");
                return Err(StatusCode::INTERNAL_SERVER_ERROR);
            }
        }
    }

    Ok(false)
}

/// Env var holding the operator token required for daemon write routes under the
/// shared-store closed-write policy.
pub const ENV_ADMIN_TOKEN: &str = "KURULTAI_ADMIN_TOKEN";

/// POST routes that mutate durable state and must not be reachable unauthenticated.
const WRITE_ROUTES: &[&str] = &[
    "/api/remember",
    "/api/promote",
    "/api/ontology/entity",
    "/api/ontology/link",
    "/api/ontology/promote",
    "/api/touch",
    "/api/onboarding/note",
    // Mints/stores an OpenRouter key; the callback is state-gated, not listed.
    "/api/openrouter/connect",
    "/api/openrouter/key",
];

/// `/api/ontology/entity[/{id}]` and `/api/ontology/link[/{id}]` are the
/// human-lane board writes (#316, #320) — dynamic `{id}` DELETE paths need a
/// prefix predicate since `WRITE_ROUTES` is exact-match.
fn is_ontology_write_route(path: &str) -> bool {
    path.starts_with("/api/ontology/entity/") || path.starts_with("/api/ontology/link/")
}

/// `/api/ontology/proposals/{id}/decide` mutates ontology state on approve —
/// guarded like the other write routes under `SharedClosed` (#118).
fn is_decide_route(path: &str) -> bool {
    path.starts_with("/api/ontology/proposals/") && path.ends_with("/decide")
}

/// Resolve `agent_id` stamped on HTTP writes. Precedence: registered agent bearer
/// (codename) → hub principal → self-asserted header (solo / unauthenticated only).
pub(crate) fn resolve_write_agent_id(
    hub_principal_agent: Option<&str>,
    registered_agent_codename: Option<&str>,
    header_agent_id: Option<&str>,
) -> Option<String> {
    if let Some(codename) = registered_agent_codename
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(codename.to_string());
    }
    if let Some(id) = hub_principal_agent.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(id.to_string());
    }
    header_agent_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn resolve_admin_token() -> Option<String> {
    std::env::var(ENV_ADMIN_TOKEN)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Fail-closed guard on daemon write routes.
///
/// `hub_api_auth` returns `next.run(req)` unconditionally whenever
/// `HubAuth != ApiKey`, and `HubAuth::None` is the default — so in the default solo
/// daemon configuration any local process could `POST /api/promote` and flip a
/// quarantined atom to trusted with no credential at all.
///
/// Under [`crate::write_policy::WriteMode::SharedClosed`] this guard requires a bearer
/// token matching `KURULTAI_ADMIN_TOKEN` on those routes, and returns 503 when no token
/// is configured (fail closed rather than fail open). Under `Solo` it is a no-op, so
/// the single-operator path is unchanged.
///
/// Caveat, stated plainly: on a shared box the admin token is readable from the
/// daemon's `/proc/<pid>/environ` by the same uid. This guard removes the
/// zero-credential hole and forces an explicit operator opt-in; it is not isolation.
pub async fn write_route_guard(req: Request, next: Next) -> Result<Response, StatusCode> {
    let decision = write_route_decision(
        req.method(),
        req.uri().path(),
        crate::write_policy::WriteMode::from_env(),
        resolve_admin_token().as_deref(),
        extract_bearer(req.headers()).as_deref(),
    );
    match decision {
        WriteRouteDecision::Allow => Ok(next.run(req).await),
        WriteRouteDecision::NoTokenConfigured => {
            tracing::warn!(
                path = %req.uri().path(),
                "write route refused: shared_write policy active but KURULTAI_ADMIN_TOKEN is unset"
            );
            Err(StatusCode::SERVICE_UNAVAILABLE)
        }
        WriteRouteDecision::Unauthorized => Err(StatusCode::UNAUTHORIZED),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteRouteDecision {
    Allow,
    /// Policy is active but no operator token exists — refuse rather than fail open.
    NoTokenConfigured,
    Unauthorized,
}

/// Pure policy decision for [`write_route_guard`] (env-free, directly testable).
pub fn write_route_decision(
    method: &axum::http::Method,
    path: &str,
    mode: crate::write_policy::WriteMode,
    admin_token: Option<&str>,
    bearer: Option<&str>,
) -> WriteRouteDecision {
    let mutating = matches!(
        *method,
        axum::http::Method::POST | axum::http::Method::DELETE | axum::http::Method::PATCH
    );
    let is_write = mutating
        && (WRITE_ROUTES.contains(&path) || is_decide_route(path) || is_ontology_write_route(path));
    if !is_write || mode != crate::write_policy::WriteMode::SharedClosed {
        return WriteRouteDecision::Allow;
    }
    let Some(expected) = admin_token.filter(|t| !t.is_empty()) else {
        return WriteRouteDecision::NoTokenConfigured;
    };
    match bearer {
        Some(token) if secrets_equal(token, expected) => WriteRouteDecision::Allow,
        _ => WriteRouteDecision::Unauthorized,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_auth_modes() {
        assert_eq!(parse_hub_auth(None), HubAuth::None);
        assert_eq!(parse_hub_auth(Some("api_key")), HubAuth::ApiKey);
        assert_eq!(parse_hub_auth(Some("none")), HubAuth::None);
    }

    #[test]
    fn token_matches_plaintext_or_sha256() {
        let plain = "secret-token";
        let hashed = sha256_hex(plain);
        assert!(token_accepted(
            plain,
            std::slice::from_ref(&plain.to_string())
        ));
        assert!(token_accepted(plain, std::slice::from_ref(&hashed)));
        assert!(!token_accepted(
            "wrong",
            std::slice::from_ref(&plain.to_string())
        ));
        // 64-hex stored entry is not a bearer, including uppercase hex.
        assert!(!token_accepted(&hashed, std::slice::from_ref(&hashed)));
        let upper = hashed.to_ascii_uppercase();
        assert!(!token_accepted(&upper, std::slice::from_ref(&upper)));
        let mixed = [plain.to_string(), hashed.clone()];
        assert!(!token_accepted(&hashed, &mixed));
    }

    #[test]
    fn write_route_guard_includes_remember() {
        assert_eq!(
            write_route_decision(
                &axum::http::Method::POST,
                "/api/remember",
                crate::write_policy::WriteMode::SharedClosed,
                None,
                None,
            ),
            WriteRouteDecision::NoTokenConfigured,
        );
        assert_eq!(
            write_route_decision(
                &axum::http::Method::POST,
                "/api/remember",
                crate::write_policy::WriteMode::SharedClosed,
                Some("operator"),
                Some("operator"),
            ),
            WriteRouteDecision::Allow,
        );
    }

    #[test]
    fn resolve_write_agent_id_prefers_registered_bearer() {
        assert_eq!(
            resolve_write_agent_id(Some("hub-agent"), Some("cursor"), Some("forged"),).as_deref(),
            Some("cursor"),
        );
        assert_eq!(
            resolve_write_agent_id(Some("hub-agent"), None, Some("forged")).as_deref(),
            Some("hub-agent"),
        );
        assert_eq!(
            resolve_write_agent_id(None, None, Some("solo-header")).as_deref(),
            Some("solo-header"),
        );
    }

    #[test]
    fn hub_auth_exempts_health_and_ui_only() {
        assert!(!path_requires_hub_auth("/health"));
        assert!(!path_requires_hub_auth("/health/ready"));
        assert!(!path_requires_hub_auth("/ui"));
        assert!(!path_requires_hub_auth("/ui/"));
        assert!(!path_requires_hub_auth("/ui/index.html"));
        assert!(!path_requires_hub_auth("/ui/assets/app.js"));

        // `kurultai connect` endpoints self-gate (see http::device).
        assert!(!path_requires_hub_auth("/api/device/code"));
        assert!(!path_requires_hub_auth("/api/device/token"));
        assert!(!path_requires_hub_auth("/connect"));
        assert!(!path_requires_hub_auth("/api/openrouter/callback"));
        assert!(path_requires_hub_auth("/api/openrouter/connect"));
        assert!(path_requires_hub_auth("/api/openrouter/key"));

        assert!(path_requires_hub_auth("/api/status"));
        assert!(path_requires_hub_auth("/api/search"));
        assert!(path_requires_hub_auth("/api/ask"));
        assert!(path_requires_hub_auth("/search"));
        assert!(path_requires_hub_auth("/ask"));
        assert!(path_requires_hub_auth("/cite"));
        assert!(path_requires_hub_auth("/who_knows"));
    }
}
