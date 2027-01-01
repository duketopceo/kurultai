//! Hub REST auth (public-mode API keys). Solo/loopback default is no auth.

use crate::hashutil::sha256_hex;
use crate::security::secrets_equal;
use crate::store::{Agent, AgentCredential, Store};
use crate::write_policy::{WriteContext, WriteMode, WriteTransport};
use axum::extract::{FromRequestParts, Request, State};
use axum::http::{header, request::Parts, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::net::SocketAddr;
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
    let header_bypass = crate::write_policy::governor_bypass_from_headers(&parts.headers);
    let bypass = header_bypass || crate::write_policy::governor_bypass_from_env();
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
            proposer: None,
            governor_bypass: bypass,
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
            proposer: None,
            governor_bypass: bypass,
        };
    }
    let mut ctx = WriteContext::from_env(WriteTransport::Http);
    if header_bypass {
        ctx.governor_bypass = true;
    }
    ctx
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

    #[cfg(feature = "postgres")]
    pub fn role(&self) -> Option<crate::hub::HubRole> {
        self.0.as_ref().map(|p| p.role)
    }

    /// `true` when the caller is an issued hub key (has a team + role).
    pub fn is_hub_key(&self) -> bool {
        self.team_id().is_some()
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
/// OAuth discovery and `/oauth/*`, the `kurultai connect` device endpoints, and the `/connect` approval page —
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
    // OAuth discovery and endpoints: clients have no hub key; each endpoint self-gates.
    if path.starts_with("/.well-known/oauth-") || path.starts_with("/oauth/") {
        return false;
    }
    // Settings gate themselves: admin token or admin sign-in, never a hub key.
    if path == "/api/settings" || path.starts_with("/api/settings/") {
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
    if gate.auth != HubAuth::ApiKey || req.extensions().get::<ModelKeyAdmin>().is_some() {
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

/// Read routes that are team-scoped for issued hub keys (#606). A `GET` route
/// absent from this list is closed to them, so a new route stays closed until
/// its handler applies the caller's team and it is added here.
#[cfg(feature = "postgres")]
fn hub_key_may_read(path: &str) -> bool {
    const EXACT: &[&str] = &[
        "/",
        "/health",
        "/api/status",
        "/api/atoms",
        "/api/search",
        "/search",
        "/api/ask",
        "/ask",
        "/api/ontology",
        "/api/ontology/proposals",
        "/api/hub/activity",
    ];
    let one_segment = |s: &str| !s.is_empty() && !s.contains('/');
    EXACT.contains(&path)
        || path.strip_prefix("/api/atoms/").is_some_and(one_segment)
        || path
            .strip_prefix("/api/ontology/class/")
            .and_then(|rest| rest.strip_suffix("/instances"))
            .is_some_and(one_segment)
}

/// Per-route role check for issued hub keys (#115).
///
/// Runs after [`hub_api_auth`] has resolved the bearer into a [`HubPrincipal`].
/// Callers without a principal (solo/no-auth, static keys, agent keys, CF
/// Access) pass through untouched, so the solo path pays no ACL tax.
pub async fn hub_role_guard(req: Request, next: Next) -> Response {
    #[cfg(feature = "postgres")]
    if let Some(principal) = req.extensions().get::<HubPrincipal>() {
        let needed = crate::hub::required_role(req.method(), req.uri().path());
        if principal.role < needed {
            tracing::warn!(
                agent = %principal.agent_id,
                role = %principal.role,
                required = %needed,
                path = %req.uri().path(),
                "hub role guard refused request"
            );
            return (
                StatusCode::FORBIDDEN,
                axum::Json(serde_json::json!({
                    "ok": false,
                    "error": "forbidden",
                    "role": principal.role.as_str(),
                    "required_role": needed.as_str(),
                })),
            )
                .into_response();
        }
        let is_read = matches!(
            *req.method(),
            axum::http::Method::GET | axum::http::Method::HEAD
        );
        if is_read && !hub_key_may_read(req.uri().path()) {
            return (
                StatusCode::FORBIDDEN,
                axum::Json(serde_json::json!({
                    "ok": false,
                    "error": format!(
                        "{} is not available to team-scoped hub keys",
                        req.uri().path()
                    ),
                })),
            )
                .into_response();
        }
    }
    next.run(req).await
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
    "/api/settings",
    "/api/settings/oauth-clients",
    "/api/settings/openrouter-key",
];

/// `/api/ontology/entity[/{id}]` and `/api/ontology/link[/{id}]` are the
/// human-lane board writes (#316, #320) — dynamic `{id}` DELETE paths need a
/// prefix predicate since `WRITE_ROUTES` is exact-match.
fn is_ontology_write_route(path: &str) -> bool {
    path.starts_with("/api/ontology/entity/") || path.starts_with("/api/ontology/link/")
}

/// Ontology proposal decide routes mutate state on approve — guarded like the
/// other write routes under `SharedClosed` (#118).
fn is_decide_route(path: &str) -> bool {
    path == "/api/ontology/proposals/decide-bulk"
        || (path.starts_with("/api/ontology/proposals/") && path.ends_with("/decide"))
}

/// Pick the `agent_id` stamped on an HTTP write: registered agent bearer
/// (codename) → hub principal → self-asserted `x-kurultai-agent-id` header.
///
/// The header applies to every caller with no agent identity: the admin token,
/// an admin sign-in (any Cloudflare Access sign-in under `Solo`), static hub-key
/// callers and unauthenticated solo calls. Callers go through
/// [`remember_agent_id`], which refuses unknown bearers first.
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

/// The registered agent holding this key (codename or seat key). `Err` means
/// the lookup itself failed, which callers must not treat as "no agent".
async fn registered_agent(gate: &HubGate, token: &str) -> Result<Option<Agent>, StatusCode> {
    let Some(store) = &gate.agent_store else {
        return Ok(None);
    };
    store
        .resolve_agent_by_key_hash(&sha256_hex(token))
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, "agent key lookup failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// Whether this bearer is an agent key: hub-issued or registered.
async fn is_agent_key(gate: &HubGate, token: &str) -> Result<bool, StatusCode> {
    // Only under `ApiKey` does `hub_api_auth` attach the principal that binds
    // the write to the key's agent.
    #[cfg(feature = "postgres")]
    if let (HubAuth::ApiKey, Some(store)) = (gate.auth, &gate.key_store) {
        let principal = store.resolve_token(token).await.map_err(|e| {
            tracing::warn!(error = %e, "hub key lookup failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
        if principal.is_some() {
            return Ok(true);
        }
    }
    Ok(registered_agent(gate, token).await?.is_some())
}

/// `agent_id` for `POST /api/remember`. A bearer must be a credential this
/// daemon knows: an unknown one is refused (401), never downgraded to the
/// self-asserted header, unless an admin Access sign-in accompanies it. A failed
/// lookup is an error (500).
pub(crate) async fn remember_agent_id(
    gate: &HubGate,
    config: &WriteAuthConfig,
    headers: &HeaderMap,
    hub_principal_agent: Option<&str>,
    header_agent_id: Option<&str>,
) -> Result<Option<String>, StatusCode> {
    let mut registered = None;
    if let Some(token) = extract_bearer(headers) {
        let known_non_agent = hub_principal_agent.is_some()
            || config
                .admin_token
                .as_deref()
                .is_some_and(|admin| admin_token_matches(admin, &token))
            || token_accepted(&token, &gate.api_keys);
        if !known_non_agent {
            registered = registered_agent(gate, &token).await?;
            if registered.is_none() && verified_admin_email(gate, config, headers).await.is_none() {
                return Err(StatusCode::UNAUTHORIZED);
            }
        }
    }
    Ok(resolve_write_agent_id(
        hub_principal_agent,
        registered.as_ref().map(|a| a.codename.as_str()),
        header_agent_id,
    ))
}

/// Typed collection schemas + rows (plan 2026-12-22-001 U1) — every mutating
/// request under `/api/collections` is a durable write.
fn is_collection_write_route(path: &str) -> bool {
    path == "/api/collections" || path.starts_with("/api/collections/")
}

pub fn resolve_admin_token() -> Option<String> {
    std::env::var(ENV_ADMIN_TOKEN)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Whether `presented` is the operator admin token. The configured value is a
/// literal secret compared in constant time, even when it looks like a SHA-256
/// digest. Every admin-token site uses this, so they cannot disagree.
pub(crate) fn admin_token_matches(expected: &str, presented: &str) -> bool {
    !expected.is_empty() && secrets_equal(presented, expected)
}

/// Inputs to every human-write check: the write guard, the Hey writer lane,
/// the agent-token routes and the `/api/status` write flags.
///
/// Production reads it from the environment on each request. A request
/// extension of this type wins, so tests inject values without `set_var`;
/// clients cannot set extensions.
#[derive(Debug, Clone)]
pub(crate) struct WriteAuthConfig {
    pub mode: crate::write_policy::WriteMode,
    pub admin_token: Option<String>,
    /// Lower-cased `KURULTAI_ADMIN_EMAILS`. Empty permits nobody.
    pub admin_emails: Vec<String>,
    /// `KURULTAI_PUBLIC_URL`, an accepted same-origin authority.
    pub public_url: Option<String>,
}

impl WriteAuthConfig {
    fn from_env() -> Self {
        Self {
            mode: crate::write_policy::WriteMode::from_env(),
            admin_token: resolve_admin_token(),
            admin_emails: super::hey::admin_emails_from_env(),
            public_url: std::env::var(super::oauth::ENV_PUBLIC_URL)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        }
    }

    pub(crate) fn resolve(extensions: &axum::http::Extensions) -> Self {
        extensions
            .get::<Self>()
            .cloned()
            .unwrap_or_else(Self::from_env)
    }
}

/// Refusal body for human-write checks. `read_only` lets a client tell "this
/// sign-in may not write" apart from `hub_api_auth`'s `unauthorized` (bad token).
pub(crate) fn read_only_response(status: StatusCode, message: &str) -> Response {
    (
        status,
        axum::Json(serde_json::json!({
            "ok": false,
            "error": "read_only",
            "message": message,
        })),
    )
        .into_response()
}

/// Email of a verified Cloudflare Access sign-in that is in the instance admin
/// list. An empty list admits nobody.
pub(crate) async fn verified_admin_email(
    gate: &HubGate,
    config: &WriteAuthConfig,
    headers: &HeaderMap,
) -> Option<String> {
    let identity = gate.cf_access.as_ref()?.verify_headers(headers).await?;
    let email = identity.email?;
    super::hey::email_in_admin_list(Some(&email), &config.admin_emails).then_some(email)
}

/// `host[:port]`, lower-cased, with the scheme's default port removed.
fn normalized_authority(authority: &str, scheme: &str) -> String {
    let lower = authority.trim().to_ascii_lowercase();
    let default_port = match scheme {
        "https" => ":443",
        "http" => ":80",
        _ => return lower,
    };
    lower
        .strip_suffix(default_port)
        .map(str::to_string)
        .unwrap_or(lower)
}

/// Positive evidence that the browser sent this request from our own pages:
/// `Sec-Fetch-Site: same-origin`, or an `Origin` whose authority matches the
/// request host or `KURULTAI_PUBLIC_URL`. No evidence means `false`.
pub(crate) fn is_same_origin(
    headers: &HeaderMap,
    uri: &axum::http::Uri,
    public_url: Option<&str>,
) -> bool {
    let header_str = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    if header_str("sec-fetch-site") == Some("same-origin") {
        return true;
    }
    let Some((scheme, authority)) = header_str("origin").and_then(|o| o.split_once("://")) else {
        return false;
    };
    let scheme = scheme.to_ascii_lowercase();
    let origin = normalized_authority(authority, &scheme);
    if origin.is_empty() {
        return false;
    }
    let host = header_str("host").or_else(|| uri.authority().map(|a| a.as_str()));
    let public = public_url
        .and_then(|url| url.split_once("://"))
        .and_then(|(_, rest)| rest.split('/').next());
    [host, public]
        .into_iter()
        .flatten()
        .any(|candidate| normalized_authority(candidate, &scheme) == origin)
}

/// The browser says this request came from somewhere else. Absent evidence
/// (a CLI) is not cross-origin.
pub(crate) fn is_cross_origin(
    headers: &HeaderMap,
    uri: &axum::http::Uri,
    public_url: Option<&str>,
) -> bool {
    match headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
        Some("same-origin" | "none") => false,
        Some(_) => true,
        None => headers.contains_key(header::ORIGIN) && !is_same_origin(headers, uri, public_url),
    }
}

/// The zero-friction solo path: no auth surface at all (no hub keys, no
/// Cloudflare Access, no admin token) and a loopback peer. The loopback check
/// matters because `daemon --bind tailscale|all` with zero auth is a documented
/// config.
pub(crate) fn is_zero_auth_loopback(
    gate: &HubGate,
    config: &WriteAuthConfig,
    peer: Option<SocketAddr>,
) -> bool {
    peer.is_some_and(|p| p.ip().is_loopback())
        && gate.auth == HubAuth::None
        && gate.api_keys.is_empty()
        && gate.cf_access.is_none()
        && config.admin_token.is_none()
}

/// Whether the UI should offer guarded write controls to this caller
/// (`can_write` on `/api/status`). Mirrors what [`write_route_guard`] and the
/// handlers would decide for a request that already passed hub auth, without
/// the per-request same-origin evidence, which a browser does not attach to a
/// plain GET. Agents propose and humans write, so an agent is always `false`.
pub(crate) async fn can_write(
    gate: &HubGate,
    config: &WriteAuthConfig,
    headers: &HeaderMap,
    is_agent: bool,
) -> bool {
    if is_agent {
        return false;
    }
    match config.mode {
        // The guard is a no-op.
        crate::write_policy::WriteMode::Solo => true,
        crate::write_policy::WriteMode::SharedClosed => {
            let admin_token_presented = match (&config.admin_token, extract_bearer(headers)) {
                (Some(expected), Some(token)) => admin_token_matches(expected, &token),
                _ => false,
            };
            admin_token_presented || verified_admin_email(gate, config, headers).await.is_some()
        }
    }
}

/// Fail-closed guard on daemon write routes.
///
/// `hub_api_auth` returns `next.run(req)` unconditionally whenever
/// `HubAuth != ApiKey`, and `HubAuth::None` is the default — so in the default solo
/// daemon configuration any local process could `POST /api/promote` and flip a
/// quarantined atom to trusted with no credential at all.
///
/// Under [`crate::write_policy::WriteMode::SharedClosed`] this guard requires, on
/// those routes, either a bearer token matching `KURULTAI_ADMIN_TOKEN` or a
/// verified Cloudflare Access sign-in from `KURULTAI_ADMIN_EMAILS` with
/// same-origin evidence. With no token configured, everyone else gets 503 (fail
/// closed rather than fail open). Under `Solo` it is a no-op, so the
/// single-operator path is unchanged.
///
/// One exception: `/api/remember` also admits agent keys, because containment
/// quarantines what they write.
///
/// Caveat, stated plainly: on a shared box the admin token is readable from the
/// daemon's `/proc/<pid>/environ` by the same uid. This guard removes the
/// zero-credential hole and forces an explicit operator opt-in; it is not isolation.
pub async fn write_route_guard(State(gate): State<HubGate>, req: Request, next: Next) -> Response {
    let config = WriteAuthConfig::resolve(req.extensions());
    let decision = write_route_decision(
        req.method(),
        req.uri().path(),
        config.mode,
        config.admin_token.as_deref(),
        extract_bearer(req.headers()).as_deref(),
    );
    if decision == WriteRouteDecision::Allow {
        return next.run(req).await;
    }
    if req.uri().path() == "/api/remember" {
        if let Some(token) = extract_bearer(req.headers()) {
            match is_agent_key(&gate, &token).await {
                Ok(true) => return next.run(req).await,
                Ok(false) => {}
                Err(status) => return status.into_response(),
            }
        }
    }
    if verified_admin_email(&gate, &config, req.headers())
        .await
        .is_some()
    {
        if is_same_origin(req.headers(), req.uri(), config.public_url.as_deref()) {
            return next.run(req).await;
        }
        tracing::warn!(
            path = %req.uri().path(),
            "write route refused: admin sign-in without same-origin evidence"
        );
        return read_only_response(
            StatusCode::FORBIDDEN,
            "cross-origin write refused: send this request from the Kurultai UI",
        );
    }
    if decision == WriteRouteDecision::NoTokenConfigured {
        tracing::warn!(
            path = %req.uri().path(),
            "write route refused: shared_write policy active but KURULTAI_ADMIN_TOKEN is unset"
        );
        return read_only_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "read-only: writes need an admin sign-in, or set KURULTAI_ADMIN_TOKEN",
        );
    }
    read_only_response(
        StatusCode::UNAUTHORIZED,
        "read-only: writes need an admin sign-in or the admin token",
    )
}

/// Set on a model-key request that [`model_key_guard`] admitted, so
/// [`hub_api_auth`] does not then reject the admin token. Clients cannot set
/// request extensions.
#[derive(Clone, Copy)]
struct ModelKeyAdmin;

/// The older Connect routes also set the model key, and the write guard is a
/// no-op for them without `shared_write`. They admit exactly who Settings does:
/// the admin token, a verified Access admin, or zero-auth direct loopback.
pub async fn model_key_guard(
    State(gate): State<HubGate>,
    mut req: Request,
    next: Next,
) -> Response {
    if req.method() != axum::http::Method::POST
        || !matches!(
            req.uri().path(),
            "/api/openrouter/key" | "/api/openrouter/connect"
        )
    {
        return next.run(req).await;
    }
    let admitted =
        super::settings::require_admin(&gate, req.headers(), req.uri(), req.extensions(), true)
            .await;
    if admitted.is_err() {
        return read_only_response(
            StatusCode::FORBIDDEN,
            "only an admin may connect or change the model key",
        );
    }
    req.extensions_mut().insert(ModelKeyAdmin);
    next.run(req).await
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
        && (WRITE_ROUTES.contains(&path)
            || is_decide_route(path)
            || is_ontology_write_route(path)
            || is_collection_write_route(path));
    if !is_write || mode != crate::write_policy::WriteMode::SharedClosed {
        return WriteRouteDecision::Allow;
    }
    let Some(expected) = admin_token.filter(|t| !t.is_empty()) else {
        return WriteRouteDecision::NoTokenConfigured;
    };
    match bearer {
        Some(token) if admin_token_matches(expected, token) => WriteRouteDecision::Allow,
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
        assert!(!path_requires_hub_auth(
            "/.well-known/oauth-authorization-server"
        ));
        assert!(!path_requires_hub_auth(
            "/.well-known/oauth-protected-resource/mcp"
        ));
        assert!(!path_requires_hub_auth("/oauth/token"));
        assert!(path_requires_hub_auth("/.well-known/other"));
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
