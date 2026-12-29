//! Browser/operator endpoints for listing, minting, and revoking agent seat keys.
//!
//! - `GET /api/agents` — list registered agent identities (metadata only; no hashes/tokens).
//! - `POST /api/agents/token` — mint a seat-scoped token via `Store::issue_agent_seat_token`.
//! - `POST /api/agents/revoke` — revoke an agent seat (or all seats when `all_seats: true`).
//!
//! All routes require a human approver (CF Access verified identity — constrained to
//! `KURULTAI_ADMIN_EMAILS` when configured — or `KURULTAI_ADMIN_TOKEN` / hub key /
//! non-proxied loopback). Agent seat keys are explicitly refused.

use super::approver::{approver_gate, is_direct_loopback, ApproverGate};
use super::auth::{extract_bearer, token_accepted, WriteAuthConfig};
use super::AppState;
use crate::store::{Agent, AgentAccess, AgentSeatInfo};
use axum::extract::{ConnectInfo, State};
use axum::http::{Extensions, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;

pub(crate) fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/api/agents", get(list_agents))
        .route("/api/agents/token", post(mint_agent_token))
        .route("/api/agents/revoke", post(revoke_agent_token))
        .with_state(state)
}

#[derive(Debug, Deserialize)]
struct MintTokenRequest {
    codename: String,
    #[serde(default)]
    instance_id: String,
}

#[derive(Debug, Deserialize)]
struct RevokeRequest {
    codename: String,
    #[serde(default)]
    instance_id: Option<String>,
    #[serde(default)]
    all_seats: bool,
}

fn json_error(status: StatusCode, msg: &str) -> Response {
    (
        status,
        Json(serde_json::json!({ "ok": false, "error": msg })),
    )
        .into_response()
}

pub(crate) fn validate_codename(raw: &str) -> Result<String, &'static str> {
    let codename = raw.trim().to_ascii_lowercase();
    if codename.is_empty() || codename.len() > 32 {
        return Err("codename must be 1–32 characters");
    }
    let valid_start = codename
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric());
    let valid_chars = codename
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !valid_start || !valid_chars {
        return Err("codename may only use lowercase letters, digits, '-' and '_'");
    }
    if super::device::is_reserved_codename(&codename) {
        return Err("codename is reserved");
    }
    Ok(codename)
}

fn validate_instance_id(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok("default".to_string());
    }
    if trimmed.len() > 64 {
        return Err("instance_id must be 64 characters or fewer");
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err("instance_id may only use letters, digits, '.', '-' and '_'");
    }
    Ok(trimmed.to_string())
}

/// Who may list, mint and revoke agent tokens. With Cloudflare Access this is
/// an admin, as for device approval. Without it there is no identity to check,
/// so the hub key or a direct loopback connection also operates the instance
/// (the self-host access key is a hub key).
async fn require_human_approver(
    state: &AppState,
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
    config: &WriteAuthConfig,
) -> Result<String, (StatusCode, Json<serde_json::Value>)> {
    match approver_gate(state.hub.cf_access.is_some(), state.hub.auth) {
        ApproverGate::Hub
            if extract_bearer(headers)
                .is_some_and(|token| token_accepted(&token, &state.hub.api_keys)) =>
        {
            Ok("hub-api-key".to_string())
        }
        ApproverGate::Loopback if is_direct_loopback(headers, peer) => Ok("loopback".to_string()),
        _ => super::device::approver_identity(state, headers, peer, config).await,
    }
}

/// An agent row plus what still lets it sign in.
#[derive(Debug, Serialize)]
struct AgentSummary {
    #[serde(flatten)]
    agent: Agent,
    /// No live primary key, seat or OAuth grant remains.
    revoked: bool,
    /// Human admin identity: never offered for revoke.
    reserved: bool,
    seat_count: u64,
    grant_count: u64,
    last_refresh: Option<String>,
    seats: Vec<AgentSeatInfo>,
}

impl AgentSummary {
    fn new(agent: Agent, access: Option<&AgentAccess>, seats: Vec<AgentSeatInfo>) -> Self {
        let reserved = super::device::is_reserved_codename(&agent.codename);
        Self {
            reserved,
            // A row with no summary was registered between the two reads.
            revoked: access
                .is_some_and(|a| !a.has_primary_key && a.live_seats == 0 && a.live_grants == 0),
            seat_count: access.map_or(0, |a| a.live_seats),
            grant_count: access.map_or(0, |a| a.live_grants),
            last_refresh: access.and_then(|a| a.last_refresh.clone()),
            seats,
            agent,
        }
    }
}

async fn agent_summaries(state: &AppState) -> crate::Result<Vec<AgentSummary>> {
    let store = state.brain.store();
    let access: std::collections::HashMap<String, AgentAccess> = store
        .agent_access(chrono::Utc::now())
        .await?
        .into_iter()
        .map(|a| (a.agent_id.clone(), a))
        .collect();
    let mut seats: std::collections::HashMap<String, Vec<AgentSeatInfo>> = Default::default();
    for seat in store.list_agent_seats().await? {
        seats.entry(seat.agent_id.clone()).or_default().push(seat);
    }
    Ok(store
        .list_agents()
        .await?
        .into_iter()
        .map(|agent| {
            let found = access.get(&agent.id);
            let own = seats.remove(&agent.id).unwrap_or_default();
            AgentSummary::new(agent, found, own)
        })
        .collect())
}

async fn list_agents(
    State(state): State<AppState>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    extensions: Extensions,
) -> Response {
    let config = WriteAuthConfig::resolve(&extensions);
    if let Err((st, body)) =
        require_human_approver(&state, &headers, peer.map(|Extension(c)| c.0), &config).await
    {
        return (st, body).into_response();
    }
    match agent_summaries(&state).await {
        Ok(agents) => Json(serde_json::json!({
            "ok": true,
            "agents": agents,
        }))
        .into_response(),
        Err(crate::KurultaiError::Unsupported(msg)) => {
            json_error(StatusCode::NOT_IMPLEMENTED, &msg)
        }
        Err(e) => {
            tracing::warn!(error = %e, "list_agents failed");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to list agents")
        }
    }
}

async fn mint_agent_token(
    State(state): State<AppState>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    extensions: Extensions,
    Json(body): Json<MintTokenRequest>,
) -> Response {
    if !super::device::same_origin_form_post(&headers) {
        return json_error(StatusCode::FORBIDDEN, "cross-origin request rejected");
    }
    let config = WriteAuthConfig::resolve(&extensions);
    let peer = peer.map(|Extension(c)| c.0);
    let approver = match require_human_approver(&state, &headers, peer, &config).await {
        Ok(a) => a,
        Err((st, body)) => return (st, body).into_response(),
    };
    let codename = match validate_codename(&body.codename) {
        Ok(c) => c,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };
    let instance_id = match validate_instance_id(&body.instance_id) {
        Ok(s) => s,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };

    match state
        .brain
        .store()
        .issue_agent_seat_token(&codename, &instance_id, &approver)
        .await
    {
        Ok((agent, token)) => {
            tracing::info!(
                approver = %approver,
                codename = %agent.codename,
                instance_id = %instance_id,
                "agent seat token minted"
            );
            Json(serde_json::json!({
                "ok": true,
                "codename": agent.codename,
                "instance_id": instance_id,
                "token": token,
                "mcp_path": "/mcp",
            }))
            .into_response()
        }
        Err(e) => {
            tracing::warn!(error = %e, codename = %codename, "issue_agent_seat_token failed");
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to issue agent token",
            )
        }
    }
}

async fn revoke_agent_token(
    State(state): State<AppState>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    extensions: Extensions,
    Json(body): Json<RevokeRequest>,
) -> Response {
    if !super::device::same_origin_form_post(&headers) {
        return json_error(StatusCode::FORBIDDEN, "cross-origin request rejected");
    }
    let config = WriteAuthConfig::resolve(&extensions);
    let peer = peer.map(|Extension(c)| c.0);
    let approver = match require_human_approver(&state, &headers, peer, &config).await {
        Ok(a) => a,
        Err((st, body)) => return (st, body).into_response(),
    };
    let codename = match validate_codename(&body.codename) {
        Ok(c) => c,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };
    let seat = match body.instance_id.as_deref().map(str::trim) {
        Some(raw) if !raw.is_empty() => match validate_instance_id(raw) {
            Ok(s) => Some(s),
            Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
        },
        _ if body.all_seats => None,
        _ => {
            return json_error(
                StatusCode::BAD_REQUEST,
                "specify instance_id or set all_seats=true",
            );
        }
    };

    match state
        .brain
        .store()
        .revoke_agent(&codename, seat.as_deref())
        .await
    {
        Ok(revoked) => {
            tracing::info!(
                approver = %approver,
                codename = %codename,
                seat = ?seat,
                revoked,
                "agent seat token revoked"
            );
            Json(serde_json::json!({
                "ok": true,
                "codename": codename,
                "instance_id": seat,
                "revoked": revoked,
            }))
            .into_response()
        }
        Err(e) => {
            tracing::warn!(error = %e, codename = %codename, "revoke_agent failed");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to revoke agent")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embed::{Embedder, NullEmbedder};
    use crate::hashutil::sha256_hex;
    use crate::http::auth::{HubAuth, HubGate};
    use crate::mcp::brain::BrainService;
    use crate::metrics::MetricsRegistry;
    use crate::rerank::NullReranker;
    use crate::store::{SqliteVecStore, Store};
    use crate::synthesize::{ExtractiveSynthesizer, Synthesizer};
    use axum::body::Body;
    use axum::http::Request;
    use std::sync::Arc;
    use tower::ServiceExt;

    fn test_state(hub: HubGate) -> (AppState, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let synth: Arc<dyn Synthesizer> = Arc::new(ExtractiveSynthesizer::new());
        let brain = BrainService::new(store, embedder, Arc::new(NullReranker::new()), synth);
        let state = AppState {
            brain: Arc::new(brain),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub,
        };
        (state, dir)
    }

    fn loopback_get(uri: &str) -> Request<Body> {
        let mut req = Request::builder().uri(uri).body(Body::empty()).unwrap();
        let addr: SocketAddr = "127.0.0.1:41234".parse().unwrap();
        req.extensions_mut().insert(ConnectInfo(addr));
        req
    }

    fn loopback_post(uri: &str, body: &str) -> Request<Body> {
        let mut req = Request::builder()
            .method("POST")
            .uri(uri)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let addr: SocketAddr = "127.0.0.1:41234".parse().unwrap();
        req.extensions_mut().insert(ConnectInfo(addr));
        req
    }

    #[tokio::test]
    async fn mint_list_resolve_and_revoke_seat_token() {
        let (state, _dir) = test_state(HubGate::default());
        let app = routes(state.clone()).with_state(state.clone());

        let resp = app
            .clone()
            .oneshot(loopback_post(
                "/api/agents/token",
                r#"{"codename":"Codex","instance_id":"laptop-a"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["codename"], "codex");
        assert_eq!(v["instance_id"], "laptop-a");
        assert_eq!(v["mcp_path"], "/mcp");
        let token = v["token"].as_str().unwrap().to_string();
        assert!(!token.is_empty());

        // Minted token resolves cleanly via key hash.
        let resolved = state
            .brain
            .store()
            .resolve_agent_by_key_hash(&sha256_hex(&token))
            .await
            .unwrap()
            .expect("minted seat token must resolve");
        assert_eq!(resolved.codename, "codex");

        // List returns metadata only, never the plaintext token.
        let list_resp = app
            .clone()
            .oneshot(loopback_get("/api/agents"))
            .await
            .unwrap();
        assert_eq!(list_resp.status(), StatusCode::OK);
        let list_bytes = axum::body::to_bytes(list_resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let list_text = String::from_utf8(list_bytes.to_vec()).unwrap();
        assert!(!list_text.contains(&token));
        let lv: serde_json::Value = serde_json::from_str(&list_text).unwrap();
        assert_eq!(lv["agents"][0]["codename"], "codex");

        // Revoking without instance_id AND without all_seats=true fails 400.
        let bad_rev = app
            .clone()
            .oneshot(loopback_post(
                "/api/agents/revoke",
                r#"{"codename":"codex"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(bad_rev.status(), StatusCode::BAD_REQUEST);

        // Revoke removes active seat resolution.
        let rev_resp = app
            .oneshot(loopback_post(
                "/api/agents/revoke",
                r#"{"codename":"codex","instance_id":"laptop-a"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(rev_resp.status(), StatusCode::OK);
        let rev_bytes = axum::body::to_bytes(rev_resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let rv: serde_json::Value = serde_json::from_slice(&rev_bytes).unwrap();
        assert_eq!(rv["revoked"], 1);
        assert!(state
            .brain
            .store()
            .resolve_agent_by_key_hash(&sha256_hex(&token))
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn mint_rejects_reserved_and_invalid_codenames() {
        let (state, _dir) = test_state(HubGate::default());
        let app = routes(state.clone()).with_state(state);

        for bad in [
            r#"{"codename":"luke"}"#,
            r#"{"codename":"  "}"#,
            r#"{"codename":"bad name!"}"#,
            r#"{"codename":"claude","instance_id":"bad/seat"}"#,
        ] {
            let resp = app
                .clone()
                .oneshot(loopback_post("/api/agents/token", bad))
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "input={bad}");
        }
    }

    #[tokio::test]
    async fn classifier_codename_cannot_be_registered() {
        let (state, _dir) = test_state(HubGate::default());
        let store = state.brain.store();
        assert!(store.register_agent("Auto-Classify").await.is_err());
        assert!(store.issue_agent_token("auto-classify").await.is_err());
        assert!(store
            .issue_agent_seat_token("auto-classify", "a", "me")
            .await
            .is_err());
        assert!(validate_codename("Auto-Classify").is_err());
        assert!(super::super::device::is_reserved_codename("auto-classify"));
    }

    async fn listed(state: &AppState, codename: &str) -> serde_json::Value {
        let app = routes(state.clone()).with_state(state.clone());
        let resp = app.oneshot(loopback_get("/api/agents")).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        body["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["codename"] == codename)
            .unwrap_or_else(|| panic!("{codename} missing from {body}"))
            .clone()
    }

    async fn issue_oauth(store: &dyn Store, agent_id: &str, instance_id: &str, tag: &str) {
        let tokens = crate::store::NewOAuthTokens {
            client_id: "client-a".into(),
            agent_id: agent_id.into(),
            instance_id: instance_id.into(),
            resource: "https://api.example/mcp".into(),
            access_hash: sha256_hex(&format!("access-{tag}")),
            refresh_hash: sha256_hex(&format!("refresh-{tag}")),
        };
        store
            .oauth_issue_tokens(&tokens, chrono::Utc::now())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn list_marks_live_and_revoked_seats_and_counts_them() {
        let (state, _dir) = test_state(HubGate::default());
        let store = state.brain.store();
        let (agent, _) = store
            .issue_agent_seat_token("devin", "a", "me")
            .await
            .unwrap();
        store
            .issue_agent_seat_token("devin", "b", "me")
            .await
            .unwrap();
        issue_oauth(store.as_ref(), &agent.id, "a", "1").await;

        let row = listed(&state, "devin").await;
        assert_eq!(row["id"], agent.id.as_str());
        assert!(row["created_at"].is_string());
        assert_eq!(row["revoked"], false);
        assert_eq!(row["reserved"], false);
        assert_eq!(row["seat_count"], 2);
        assert_eq!(row["grant_count"], 1);
        assert!(row["last_refresh"].is_string());

        store.revoke_agent("devin", Some("a")).await.unwrap();
        let row = listed(&state, "devin").await;
        assert_eq!(row["revoked"], false);
        assert_eq!(row["seat_count"], 1);
        assert_eq!(row["grant_count"], 0);

        // Seat by seat leaves nothing live: seat-only agents have no primary key.
        store.revoke_agent("devin", Some("b")).await.unwrap();
        let row = listed(&state, "devin").await;
        assert_eq!(row["revoked"], true);
        assert_eq!(row["seat_count"], 0);
    }

    #[tokio::test]
    async fn list_keeps_primary_key_agents_live_until_codename_revoke() {
        let (state, _dir) = test_state(HubGate::default());
        let store = state.brain.store();
        store.issue_agent_token("kimi").await.unwrap();
        store
            .issue_agent_seat_token("kimi", "a", "me")
            .await
            .unwrap();
        store.revoke_agent("kimi", Some("a")).await.unwrap();
        let row = listed(&state, "kimi").await;
        assert_eq!(row["revoked"], false);
        assert!(row["last_refresh"].is_null());

        store.revoke_agent("kimi", None).await.unwrap();
        assert_eq!(listed(&state, "kimi").await["revoked"], true);
    }

    #[tokio::test]
    async fn list_revoked_primary_key_with_live_oauth_token_is_not_revoked() {
        let (state, _dir) = test_state(HubGate::default());
        let store = state.brain.store();
        store.issue_agent_token("codex").await.unwrap();
        store.revoke_agent("codex", None).await.unwrap();
        let (agent, _) = store
            .issue_agent_seat_token("codex", "a", "me")
            .await
            .unwrap();
        issue_oauth(store.as_ref(), &agent.id, "a", "2").await;

        let row = listed(&state, "codex").await;
        assert_eq!(row["revoked"], false);
        assert_eq!(row["grant_count"], 1);
    }

    #[tokio::test]
    async fn list_marks_reserved_human_codename() {
        let (state, _dir) = test_state(HubGate::default());
        state.brain.store().issue_agent_token("Luke").await.unwrap();
        assert_eq!(listed(&state, "Luke").await["reserved"], true);
    }

    #[tokio::test]
    async fn hub_mode_rejects_agent_bearer_and_unauthenticated_calls() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
        let (_, agent_token) = store
            .issue_agent_seat_token("cursor", "seat-1", "test")
            .await
            .unwrap();
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let synth: Arc<dyn Synthesizer> = Arc::new(ExtractiveSynthesizer::new());
        let brain = BrainService::new(
            Arc::clone(&store) as Arc<dyn Store>,
            embedder,
            Arc::new(NullReranker::new()),
            synth,
        );
        let hub = HubGate {
            auth: HubAuth::ApiKey,
            api_keys: vec!["hub-master-secret".into()],
            agent_store: Some(store),
            cf_access: None,
            #[cfg(feature = "postgres")]
            key_store: None,
        };
        let state = AppState {
            brain: Arc::new(brain),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: hub.clone(),
        };
        let app = crate::http::build_app(
            BrainService::new(
                Arc::clone(&state.brain.store()),
                Arc::new(NullEmbedder::new(4)),
                Arc::new(NullReranker::new()),
                Arc::new(ExtractiveSynthesizer::new()),
            ),
            Arc::clone(&state.status),
            hub,
        );

        // Unauthenticated POST is refused with 401.
        let r = app
            .clone()
            .oneshot(loopback_post(
                "/api/agents/token",
                r#"{"codename":"claude"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

        // Agent bearer passes hub_api_auth for reads, MUST fail 401 on list, mint & revoke.
        let mut agent_list = loopback_get("/api/agents");
        agent_list.headers_mut().insert(
            "authorization",
            format!("Bearer {agent_token}").parse().unwrap(),
        );
        let r = app.clone().oneshot(agent_list).await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

        let mut agent_mint = loopback_post("/api/agents/token", r#"{"codename":"claude"}"#);
        agent_mint.headers_mut().insert(
            "authorization",
            format!("Bearer {agent_token}").parse().unwrap(),
        );
        let r = app.clone().oneshot(agent_mint).await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

        let mut agent_revoke = loopback_post(
            "/api/agents/revoke",
            r#"{"codename":"cursor","all_seats":true}"#,
        );
        agent_revoke.headers_mut().insert(
            "authorization",
            format!("Bearer {agent_token}").parse().unwrap(),
        );
        let r = app.clone().oneshot(agent_revoke).await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

        // Hub API key IS allowed to mint.
        let mut hub_mint = loopback_post("/api/agents/token", r#"{"codename":"claude"}"#);
        hub_mint
            .headers_mut()
            .insert("authorization", "Bearer hub-master-secret".parse().unwrap());
        let r = app.oneshot(hub_mint).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
    }
}
