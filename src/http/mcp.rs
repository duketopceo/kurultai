//! MCP over HTTP + SSE (Phase 6 / #104).
//!
//! Opt-in when OAuth is configured or a shared secret is set (`KURULTAI_MCP_HTTP_SECRET` or
//! `[runtime] mcp_http_secret`). The shared secret gets a **read-only** tool surface
//! (`search` / `cite` / `ask` / `who_knows`) — no `remember` / `promote`. Agent seats
//! (OAuth access tokens and seat tokens) get the full surface.
//!
//! Transports:
//! - `POST /mcp` — JSON-RPC request/response (primary remote path)
//! - `GET /mcp` — auth probe: 401 challenge when unauthenticated, else 405
//! - `GET /mcp/sse` — SSE bootstrap: `endpoint` event points at `POST /mcp`

use crate::http::oauth::OAuthConfig;
#[cfg(feature = "postgres")]
use crate::http::HubAuth;
use crate::http::HubGate;
use crate::mcp::{handle_message_with, BrainService, ToolSurface};
use crate::write_policy::{WriteContext, WriteTransport};
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct McpHttpState {
    pub brain: Arc<BrainService>,
    /// Shared secret (read-only surface). `None` when only OAuth is configured.
    pub secret: Option<Arc<str>>,
    /// Present when OAuth is on; drives the `WWW-Authenticate` challenge.
    pub oauth: Option<Arc<OAuthConfig>>,
    /// Tells whether issued team keys are active, which closes `/mcp`.
    pub hub: HubGate,
}

impl McpHttpState {
    pub(crate) fn new(brain: Arc<BrainService>, secret: Option<String>) -> Self {
        Self {
            brain,
            secret: secret.map(Arc::from),
            oauth: None,
            hub: HubGate::default(),
        }
    }

    pub(crate) fn with_hub(mut self, hub: HubGate) -> Self {
        self.hub = hub;
        self
    }

    pub(crate) fn with_oauth(mut self, oauth: Option<Arc<OAuthConfig>>) -> Self {
        self.oauth = oauth;
        self
    }
}

pub(crate) fn routes(state: McpHttpState) -> Router {
    Router::new()
        .route("/mcp", post(mcp_post).get(mcp_get))
        .route("/mcp/sse", get(mcp_sse))
        .with_state(state)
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

fn extract_bearer(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let lower = value.to_ascii_lowercase();
    if !lower.starts_with("bearer ") {
        return None;
    }
    let token = value["bearer ".len()..].trim();
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

/// How the caller authenticated on `/mcp`.
pub(crate) enum McpAuth {
    /// Shared-secret auth (existing deployments) — read-only surface.
    Secret,
    /// Agent seat (OAuth access token or seat token) — full surface; identity carries through
    /// to stamped writes (broker path, plan 2026-09-28-001 U4).
    Seat(crate::store::AgentCredential),
}

/// 401 for `/mcp`. With OAuth on it carries the RFC 9728 challenge; otherwise
/// it is the bare status with no challenge header. A rejected bearer
/// also gets `error="invalid_token"` (RFC 6750 §3.1).
fn unauthorized(state: &McpHttpState, bearer_rejected: bool) -> Response {
    let mut response = StatusCode::UNAUTHORIZED.into_response();
    if let Some(oauth) = &state.oauth {
        let error = if bearer_rejected {
            ", error=\"invalid_token\""
        } else {
            ""
        };
        let challenge = format!(
            "Bearer resource_metadata=\"{}\"{error}",
            oauth.protected_resource_metadata_url()
        );
        match HeaderValue::from_str(&challenge) {
            Ok(value) => {
                response
                    .headers_mut()
                    .insert(header::WWW_AUTHENTICATE, value);
            }
            Err(e) => {
                tracing::error!(error = %e, "invalid WWW-Authenticate challenge; sending bare 401");
            }
        }
    }
    response
}

/// Seat credential for an OAuth grant. The grant's seat supplies the default
/// provenance scope (codename + instance), same as a connect-minted seat key.
fn oauth_credential(grant: crate::store::OAuthAccessGrant) -> crate::store::AgentCredential {
    crate::store::AgentCredential {
        agent: crate::store::Agent {
            id: grant.agent_id,
            codename: grant.codename,
            created_at: String::new(),
        },
        instance_id: Some(grant.instance_id),
        scope_device_id: None,
        scope_agent_id: None,
    }
}

async fn authorize(headers: &HeaderMap, state: &McpHttpState) -> Result<McpAuth, Box<Response>> {
    let auth = authenticate(headers, state).await?;
    refuse_on_team_hub(&state.hub).await?;
    Ok(auth)
}

/// MCP tools have no team scope, so once a hub issues team keys no `/mcp`
/// credential is admitted (REST likewise rejects unteamed bearers then).
async fn refuse_on_team_hub(hub: &HubGate) -> Result<(), Box<Response>> {
    #[cfg(feature = "postgres")]
    if let (HubAuth::ApiKey, Some(keys)) = (hub.auth, &hub.key_store) {
        return match keys.has_active_keys().await {
            Ok(false) => Ok(()),
            Ok(true) => Err(Box::new(
                (
                    StatusCode::FORBIDDEN,
                    "MCP is not team-scoped and is closed while team keys are active",
                )
                    .into_response(),
            )),
            Err(e) => {
                tracing::error!(error = %e, "hub key store check failed");
                Err(Box::new(StatusCode::INTERNAL_SERVER_ERROR.into_response()))
            }
        };
    }
    #[cfg(not(feature = "postgres"))]
    let _ = hub;
    Ok(())
}

async fn authenticate(headers: &HeaderMap, state: &McpHttpState) -> Result<McpAuth, Box<Response>> {
    let Some(token) = extract_bearer(headers) else {
        return Err(Box::new(unauthorized(state, false)));
    };
    if state
        .secret
        .as_deref()
        .is_some_and(|secret| secrets_equal(&token, secret))
    {
        return Ok(McpAuth::Secret);
    }
    let hash = crate::hashutil::sha256_hex(&token);
    // OAuth access tokens look like seat tokens, so they are looked up first: a
    // token issued for another resource is refused here, not retried as a seat key.
    if let Some(oauth) = &state.oauth {
        match state
            .brain
            .store()
            .resolve_oauth_access(&hash, chrono::Utc::now())
            .await
        {
            Ok(Some(grant)) if oauth.is_resource(&grant.resource) => {
                return Ok(McpAuth::Seat(oauth_credential(grant)));
            }
            Ok(Some(_)) => return Err(Box::new(unauthorized(state, true))),
            Ok(None) => {}
            Err(e) => {
                tracing::error!(error = %e, "OAuth access token lookup failed");
                return Err(Box::new(StatusCode::INTERNAL_SERVER_ERROR.into_response()));
            }
        }
    }
    match state
        .brain
        .store()
        .resolve_agent_credential_by_key_hash(&hash)
        .await
    {
        Ok(Some(cred)) => Ok(McpAuth::Seat(cred)),
        Ok(None) => Err(Box::new(unauthorized(state, true))),
        Err(e) => {
            tracing::error!(error = %e, "seat token lookup failed");
            Err(Box::new(StatusCode::INTERNAL_SERVER_ERROR.into_response()))
        }
    }
}

async fn mcp_post(
    State(state): State<McpHttpState>,
    headers: HeaderMap,
    Json(msg): Json<Value>,
) -> Response {
    let auth = match authorize(&headers, &state).await {
        Ok(auth) => auth,
        Err(response) => return *response,
    };
    let id = msg.get("id").cloned().unwrap_or(Value::Null);
    let (surface, ctx) = match auth {
        McpAuth::Secret => (
            ToolSurface::ReadOnly,
            WriteContext::from_env(WriteTransport::Mcp),
        ),
        McpAuth::Seat(cred) => {
            let proposer = Some(super::hey::proposer_label(&cred));
            // Seat identity is authenticated; headers only fill device/chat/message gaps.
            // With `provenance_scope` on, the seat instance is also the device, so
            // the header hint does not apply: a seat must be able to read its own writes.
            let (agent_id, device_id) =
                if crate::features::enabled(crate::provenance::FEATURE_PROVENANCE_SCOPE) {
                    let scope = cred.provenance_scope();
                    (scope.agent_id, scope.device_id)
                } else {
                    (Some(cred.agent.codename), None)
                };
            let mut ctx = WriteContext {
                agent_id,
                namespace: None,
                transport: WriteTransport::Mcp,
                mode: crate::write_policy::WriteMode::from_env(),
                device_id,
                conversation_id: None,
                message_id: None,
                proposer,
            };
            let hints = crate::provenance::hints_from_headers(&headers);
            crate::provenance::apply_hints(&mut ctx, &hints);
            (ToolSurface::Full, ctx)
        }
    };
    match handle_message_with(&state.brain, msg, surface, &ctx).await {
        Ok(Some(response)) => Json(response).into_response(),
        Ok(None) => StatusCode::ACCEPTED.into_response(),
        Err(e) => Json(serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32000, "message": e.to_string() }
        }))
        .into_response(),
    }
}

/// Streamable HTTP clients probe `GET /mcp` before POSTing. Unauthenticated
/// probes get the 401 challenge so OAuth discovery starts; authenticated ones
/// get 405, meaning this server offers no server-to-client stream.
async fn mcp_get(State(state): State<McpHttpState>, headers: HeaderMap) -> Response {
    if let Err(response) = authorize(&headers, &state).await {
        return *response;
    }
    let mut response = StatusCode::METHOD_NOT_ALLOWED.into_response();
    response
        .headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static("POST"));
    response
}

/// Classic MCP SSE bootstrap: one `endpoint` event advertising `POST /mcp`.
async fn mcp_sse(State(state): State<McpHttpState>, headers: HeaderMap) -> Response {
    if let Err(response) = authorize(&headers, &state).await {
        return *response;
    }
    // Keep-alive comment + endpoint event. Clients then POST JSON-RPC to /mcp.
    let body = "event: endpoint\ndata: /mcp\n\n: ping\n\n";
    let mut response = Response::new(body.to_string().into());
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}

/// Set by `serve` once the MCP routes are mounted (shared secret or OAuth), so
/// `/api/onboarding` can report enablement without holding the secret.
static MCP_MOUNTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn mark_mounted() {
    MCP_MOUNTED.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Whether hosted MCP is enabled. A boolean only — never the secret.
pub(crate) fn mcp_http_enabled() -> bool {
    MCP_MOUNTED.load(std::sync::atomic::Ordering::Relaxed)
        || resolve_mcp_http_secret(None).is_some()
}

/// Resolve MCP HTTP shared secret from env (preferred) then config.
pub fn resolve_mcp_http_secret(config_secret: Option<&str>) -> Option<String> {
    if let Ok(env) = std::env::var("KURULTAI_MCP_HTTP_SECRET") {
        let trimmed = env.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    config_secret
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embed::NullEmbedder;
    use crate::rerank::NullReranker;
    use crate::store::{SqliteVecStore, Store};
    use crate::synthesize::{ExtractiveSynthesizer, Synthesizer};
    use axum::body::Body;
    use axum::http::Request;
    use std::sync::Arc;
    use tower::ServiceExt;

    fn test_app() -> (Router, Arc<SqliteVecStore>) {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "k-mcp-seat-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(SqliteVecStore::open(dir.join("store.db"), 4).unwrap());
        let brain = Arc::new(BrainService::new(
            store.clone() as Arc<dyn Store>,
            Arc::new(NullEmbedder::new(4)),
            Arc::new(NullReranker::new()),
            Arc::new(ExtractiveSynthesizer) as Arc<dyn Synthesizer>,
        ));
        (
            routes(McpHttpState::new(brain, Some("test-secret".into()))),
            store,
        )
    }

    fn tool_names(body: &Value) -> Vec<String> {
        body["result"]["tools"]
            .as_array()
            .map(|t| {
                t.iter()
                    .filter_map(|t| t["name"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    async fn tools_list(app: &Router, bearer: &str) -> (StatusCode, Value) {
        let res = app
            .clone()
            .oneshot(
                Request::post("/mcp")
                    .header("authorization", format!("Bearer {bearer}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = res.status();
        let body = axum::body::to_bytes(res.into_body(), 1 << 20)
            .await
            .unwrap();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn secret_auth_gets_readonly_surface() {
        let (app, _store) = test_app();
        let (status, body) = tools_list(&app, "test-secret").await;
        assert_eq!(status, StatusCode::OK);
        let names = tool_names(&body);
        assert!(names.iter().any(|n| n == "search"));
        assert!(!names.iter().any(|n| n == "remember"));
    }

    #[tokio::test]
    async fn seat_token_gets_full_surface_and_write_ctx() {
        let (app, store) = test_app();
        let (_agent, seat) = store
            .issue_agent_seat_token("devin", "laptop", "test")
            .await
            .unwrap();
        let (status, body) = tools_list(&app, &seat).await;
        assert_eq!(status, StatusCode::OK);
        let names = tool_names(&body);
        assert!(names.iter().any(|n| n == "remember"));
    }

    #[tokio::test]
    async fn unknown_token_is_401() {
        let (app, _store) = test_app();
        let (status, _) = tools_list(&app, "not-a-real-token").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn revoked_seat_is_401() {
        let (app, store) = test_app();
        let (_agent, seat) = store
            .issue_agent_seat_token("devin", "revoked", "test")
            .await
            .unwrap();
        store.revoke_agent("devin", Some("revoked")).await.unwrap();
        let (status, _) = tools_list(&app, &seat).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    async fn get_mcp(app: &Router, bearer: Option<&str>) -> Response {
        let mut req = Request::get("/mcp");
        if let Some(b) = bearer {
            req = req.header("authorization", format!("Bearer {b}"));
        }
        app.clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn get_mcp_with_valid_seat_is_405_allow_post() {
        let (app, store) = test_app();
        let (_agent, seat) = store
            .issue_agent_seat_token("devin", "probe", "test")
            .await
            .unwrap();
        for bearer in [seat.as_str(), "test-secret"] {
            let res = get_mcp(&app, Some(bearer)).await;
            assert_eq!(res.status(), StatusCode::METHOD_NOT_ALLOWED);
            assert_eq!(res.headers().get(header::ALLOW).unwrap(), "POST");
        }
    }

    #[tokio::test]
    async fn get_mcp_without_valid_bearer_is_401() {
        let (app, _store) = test_app();
        for bearer in [None, Some("not-a-real-token")] {
            let res = get_mcp(&app, bearer).await;
            assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
            assert!(res.headers().get(header::WWW_AUTHENTICATE).is_none());
        }
    }

    #[test]
    fn secrets_equal_rejects_length_mismatch() {
        assert!(!secrets_equal("abc", "ab"));
        assert!(secrets_equal("secret", "secret"));
        assert!(!secrets_equal("secret", "Secret"));
    }

    #[test]
    fn resolve_prefers_env() {
        let _guard = crate::testutil::EnvGuard::set("KURULTAI_MCP_HTTP_SECRET", "from-env");
        assert_eq!(
            resolve_mcp_http_secret(Some("from-config")).as_deref(),
            Some("from-env")
        );
        drop(_guard);
        let _unset = crate::testutil::EnvGuard::remove("KURULTAI_MCP_HTTP_SECRET");
        assert_eq!(
            resolve_mcp_http_secret(Some("from-config")).as_deref(),
            Some("from-config")
        );
        assert_eq!(resolve_mcp_http_secret(Some("  ")), None);
    }
}
