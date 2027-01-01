//! Thin local HTTP API mirroring MCP read tools (Phase 3 / #7).
//!
//! Default bind is localhost; REST is unauthenticated on loopback.
//! Hub mode (`KURULTAI_HUB_AUTH=api_key`, `KURULTAI_HUB_BIND=all`) authenticates `/api/*`.
//! MCP HTTP/SSE (`/mcp`, `/mcp/sse`) is **opt-in** when a shared secret is set or OAuth is configured.
//! Loopback dump ingest (`POST /ingest`) is **opt-in** when `KURULTAI_INGEST_SECRET` is set.
//! Brain UI: single surface at `GET /ui` (embedded `ui/` assets — see `ui` module).

mod agents;
mod approver;
mod atoms;
mod auth;
pub mod cf_access;
mod collections;
mod device;
mod device_auth;
mod hey;
mod hub_listen;
mod mcp;
mod oauth;
mod onboarding;
mod ontology_write;
mod open;
mod openrouter;
mod proposals;
#[cfg(test)]
mod provenance_scope_tests;
mod repos;
mod settings;
mod ui;
#[cfg(test)]
mod write_guard_tests;

#[cfg(feature = "postgres")]
pub use auth::HubPrincipal;
pub use auth::{
    path_requires_hub_auth, resolve_admin_token, resolve_bind_all_from_env,
    resolve_hub_gate_from_env, write_route_decision, HubAuth, HubCallerContext, HubGate,
    MaybeHubPrincipal, WriteRouteDecision, ENV_ADMIN_TOKEN,
};
pub use hub_listen::{resolve_listen_socket, resolve_listen_socket_flag};
mod ingest;

pub use ingest::resolve_ingest_secret;
pub use mcp::resolve_mcp_http_secret;
pub use oauth::{resolve_oauth_config, resolve_oauth_config_from_env, OAuthConfig};

use crate::daemon::DaemonStatus;
use crate::error::KurultaiError;
use crate::mcp::brain::BrainService;
use crate::metrics::{MetricOp, MetricsRegistry, TimedObserve};
use crate::synthesize::WhoKnowsEntry;
use crate::types::{Answer, Citation};
use crate::write_policy::WriteContext;
use auth::hub_api_auth;
use axum::extract::{ConnectInfo, Path, Query, Request, State};
use axum::http::{header, Extensions, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use std::net::SocketAddr;
use std::sync::Arc;
use tower_http::trace::TraceLayer;
use uuid::Uuid;

/// Build the provenance-carrying write context for an HTTP write route.
pub(crate) fn http_write_context(
    principal: &MaybeHubPrincipal,
    headers: &HeaderMap,
    namespace_override: Option<String>,
) -> crate::write_policy::WriteContext {
    let agent_id = principal
        .agent_id()
        .map(str::to_string)
        .or_else(|| crate::provenance::header_str(headers, "x-kurultai-agent-id"));
    let namespace = namespace_override
        .or_else(|| crate::provenance::header_str(headers, "x-kurultai-namespace"));
    let mut ctx = crate::write_policy::WriteContext::resolve(
        crate::write_policy::WriteTransport::Http,
        agent_id.as_deref(),
        namespace.as_deref(),
    );
    let hints = crate::provenance::hints_from_headers(headers);
    crate::provenance::apply_hints(&mut ctx, &hints);
    if let Some(seat_agent) = principal.agent_id() {
        ctx.agent_id = Some(seat_agent.to_string());
    }
    ctx
}

#[derive(Clone)]
pub(crate) struct AppState {
    brain: Arc<BrainService>,
    status: Arc<DaemonStatus>,
    metrics: Arc<MetricsRegistry>,
    hub: HubGate,
    /// Resolved OAuth endpoints; `None` leaves OAuth discovery unmounted.
    oauth: Option<Arc<OAuthConfig>>,
    /// Prepared `/api/graph` payloads keyed by request params, invalidated by
    /// `Store::atom_epoch`. Byte-for-byte serving for hot Brain loads (#324).
    graph_cache: Arc<std::sync::Mutex<std::collections::HashMap<GraphKey, Arc<PreparedGraph>>>>,
    #[cfg(feature = "postgres")]
    hub_activity: Option<Arc<crate::hub::HubActivityStore>>,
}

/// Request-param key for a prepared graph payload.
#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct GraphKey {
    tier: Option<crate::memory::MemoryTier>,
    limit: usize,
    include_quarantine: bool,
    source: Option<String>,
    exclude_source: Option<String>,
}

/// Serialized `nodes` array published at a store epoch; spliced into the
/// per-request response skeleton so `request_id` still varies per call.
struct PreparedGraph {
    epoch: u64,
    count: usize,
    nodes_json: String,
}

/// Distinct param-shapes we keep prepared at once; overflow drops stale-epoch
/// entries first, then clears. Keys are cheap — payloads are the memory.
const GRAPH_CACHE_MAX_KEYS: usize = 32;

/// Options for the localhost HTTP daemon.
#[derive(Debug, Clone, Default)]
pub struct ServeOptions {
    pub port: u16,
    /// When set, mounts authenticated MCP HTTP/SSE routes.
    pub mcp_http_secret: Option<String>,
    /// Bind `0.0.0.0` instead of loopback (hub mode).
    pub bind_all: bool,
    /// `daemon --bind` override — wins over env when set.
    pub bind: Option<String>,
    pub hub: HubGate,
    /// Indexed source roots `GET /api/open` may reveal (solo loopback only).
    pub open_roots: Vec<std::path::PathBuf>,
}

fn json_error(
    status: StatusCode,
    message: impl Into<String>,
    request_id: &str,
) -> (StatusCode, Json<serde_json::Value>) {
    (
        status,
        Json(serde_json::json!({
            "ok": false,
            "error": message.into(),
            "request_id": request_id,
        })),
    )
}

/// Serve search/ask/cite/who_knows on `127.0.0.1:port` until cancelled.
pub async fn serve(brain: BrainService, status: Arc<DaemonStatus>, port: u16) -> crate::Result<()> {
    serve_with(
        brain,
        status,
        ServeOptions {
            port,
            mcp_http_secret: None,
            bind_all: false,
            bind: None,
            hub: HubGate::default(),
            open_roots: Vec::new(),
        },
    )
    .await
}

/// Serve HTTP (+ optional MCP HTTP/SSE + optional loopback `/ingest`) on `127.0.0.1`.
pub async fn serve_with(
    brain: BrainService,
    status: Arc<DaemonStatus>,
    opts: ServeOptions,
) -> crate::Result<()> {
    serve_with_ready(brain, status, opts, None).await
}

/// Like [`serve_with`], optionally signaling after the listener binds.
pub(crate) async fn serve_with_ready(
    brain: BrainService,
    status: Arc<DaemonStatus>,
    opts: ServeOptions,
    ready: Option<tokio::sync::oneshot::Sender<()>>,
) -> crate::Result<()> {
    let brain = Arc::new(brain);
    let mut hub = opts.hub;
    if hub.auth == HubAuth::None && hub.api_keys.is_empty() {
        hub = auth::resolve_hub_gate_from_env();
    }
    #[cfg(feature = "postgres")]
    let hub_activity = if crate::features::enabled("hub") {
        if let Some(url) = crate::store::database_url_from_env() {
            match crate::hub::HubKeyStore::connect(&url).await {
                Ok(key_store) => {
                    let pool = key_store.pool().clone();
                    hub.key_store = Some(Arc::new(key_store));
                    Some(Arc::new(crate::hub::HubActivityStore::new(pool)))
                }
                Err(e) => {
                    tracing::warn!(error = %e, "hub key store unavailable");
                    None
                }
            }
        } else {
            None
        }
    } else {
        None
    };
    let bind_all = opts.bind_all || auth::resolve_bind_all_from_env();
    let issued = issued_key_count(&hub).await;
    let addr = hub_listen::resolve_listen_socket_flag(
        opts.port,
        bind_all,
        opts.bind.as_deref(),
        &hub,
        issued,
    )?;
    let oauth = oauth::resolve_oauth_config_from_env(&format!("http://127.0.0.1:{}", addr.port()))?
        .map(Arc::new);
    let mut state = app_state(
        Arc::clone(&brain),
        status,
        MetricsRegistry::shared(),
        hub.clone(),
    );
    state.oauth = oauth.clone();
    #[cfg(feature = "postgres")]
    let state = {
        let mut state = state;
        state.hub_activity = hub_activity;
        state
    };
    // Starts the uptime clock.
    settings::uptime_secs();
    let mut app = router(state);
    // `/api/open` launches an OS opener on this host: solo, loopback-bound,
    // unauthenticated daemons only — never hub mode, never behind CF Access,
    // OAuth or an admin token.
    if open::may_mount(
        &hub,
        &auth::WriteAuthConfig::resolve(&axum::http::Extensions::new()),
        addr,
        oauth.is_some(),
        crate::features::enabled("hub"),
    ) {
        let open_routes = open::routes(open::OpenState::new(opts.open_roots));
        app = app.merge(open_routes.layer(middleware::from_fn(no_store_api)));
    } else {
        tracing::info!("/api/open disabled (hub mode, configured auth, or non-loopback bind)");
    }
    let mcp_secret = mcp::resolve_mcp_http_secret(opts.mcp_http_secret.as_deref());
    if mcp_secret.is_some() || oauth.is_some() {
        mcp::mark_mounted();
        tracing::info!(
            shared_secret = mcp_secret.is_some(),
            oauth = oauth.is_some(),
            "mcp HTTP/SSE enabled at POST /mcp, GET /mcp (auth probe) and GET /mcp/sse (bearer auth)"
        );
    } else {
        tracing::info!(
            "mcp HTTP/SSE disabled (set KURULTAI_MCP_HTTP_SECRET, [runtime].mcp_http_secret, or configure OAuth)"
        );
    }
    let mut app = mount_mcp(app, Arc::clone(&brain), hub.clone(), mcp_secret, oauth);
    if let Some(secret) = resolve_ingest_secret() {
        let remote = ingest::resolve_ingest_remote();
        if remote {
            tracing::warn!("ingest enabled at POST /ingest — REMOTE callers accepted with valid secret (KURULTAI_FEATURE_REMOTE_INGEST)");
        } else {
            tracing::info!("loopback ingest enabled at POST /ingest (shared secret required)");
        }
        app = app.merge(ingest::routes(ingest::IngestState {
            store: brain.store(),
            embedder: brain.embedder(),
            secret,
            mode: crate::write_policy::WriteMode::from_env(),
            remote,
        }));
    } else {
        tracing::info!("loopback ingest disabled (set KURULTAI_INGEST_SECRET to enable)");
    }
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| crate::KurultaiError::Other(anyhow::anyhow!("bind {addr}: {e}")))?;
    tracing::info!(
        %addr,
        bind_all,
        auth = ?hub.auth,
        "http daemon listening"
    );
    if let Some(ready) = ready {
        let _ = ready.send(());
    }
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .map_err(|e| crate::KurultaiError::Other(anyhow::anyhow!("http serve: {e}")))?;
    Ok(())
}

/// Merge `/mcp` into `app` when a shared secret or OAuth is configured.
fn mount_mcp(
    app: Router,
    brain: Arc<BrainService>,
    hub: HubGate,
    secret: Option<String>,
    oauth: Option<Arc<OAuthConfig>>,
) -> Router {
    if secret.is_none() && oauth.is_none() {
        return app;
    }
    app.merge(mcp::routes(
        mcp::McpHttpState::new(brain, secret)
            .with_oauth(oauth)
            .with_hub(hub),
    ))
}

fn router(state: AppState) -> Router {
    let discovery = if state.oauth.is_some() {
        oauth::routes()
    } else {
        Router::new()
    };
    Router::new()
        .route("/health", get(health))
        .route("/api/status", get(api_status))
        .route("/api/metrics", get(api_metrics))
        .route("/api/metrics/client", post(api_metrics_client))
        .route("/api/atoms", get(api_atoms))
        .route("/api/atoms/{id}", get(atoms::get_atom))
        .route("/api/db/{table}", get(api_db_table))
        .route("/api/graph", get(api_graph))
        .route("/api/ontology", get(api_ontology))
        .route(
            "/api/ontology/class/{class_id}/instances",
            get(api_ontology_class_instances),
        )
        .route("/api/ontology/relations", get(api_ontology_relations))
        .route("/api/ontology/promote", post(api_ontology_promote))
        .route("/api/touch", post(api_touch))
        .route("/api/activity", get(api_activity))
        .route("/api/hub/activity", get(api_hub_activity))
        .route("/api/promote", post(api_promote))
        .route("/api/remember", post(api_remember))
        .route("/api/search", get(search_get).post(search_post))
        .route("/api/recall", post(recall_post))
        .route("/api/ask", get(ask_get).post(ask_post))
        .route("/search", get(search_get).post(search_post))
        .route("/ask", get(ask_get).post(ask_post))
        .route("/cite", post(cite_post))
        .route("/who_knows", post(who_knows_post))
        .merge(hey::routes())
        .merge(proposals::routes())
        .merge(ontology_write::routes())
        .merge(collections::routes())
        .merge(repos::routes())
        .merge(onboarding::routes())
        .merge(ui::routes())
        .merge(openrouter::routes())
        .merge(settings::routes(state.hub.clone()))
        .merge(device_auth::routes(state.clone()))
        .merge(device::routes(state.clone()))
        .merge(agents::routes(state.clone()))
        .merge(discovery)
        // Innermost: runs after `hub_api_auth` resolved the principal (#115).
        .layer(middleware::from_fn(auth::hub_role_guard))
        .layer(middleware::from_fn_with_state(
            state.hub.clone(),
            hub_api_auth,
        ))
        .layer(middleware::from_fn_with_state(
            state.hub.clone(),
            auth::model_key_guard,
        ))
        // Outermost of the two: runs before hub auth, and fails closed on write
        // routes regardless of `HubAuth` (which is `None` by default).
        .layer(middleware::from_fn_with_state(
            state.hub.clone(),
            auth::write_route_guard,
        ))
        .layer(middleware::from_fn(no_store_api))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Build the loopback `POST /ingest` router for integration tests / external embedding.
///
/// Mirrors the route mounted by [`serve_with`] without binding a socket, with the
/// write containment `mode` injected rather than read from the environment.
/// The `remote_ingest` flag IS read from the environment like the live mount.
pub fn build_ingest_app(
    store: std::sync::Arc<dyn crate::store::Store>,
    embedder: std::sync::Arc<dyn crate::embed::Embedder>,
    secret: String,
    mode: crate::write_policy::WriteMode,
) -> Router {
    ingest::routes(ingest::IngestState {
        store,
        embedder,
        secret,
        mode,
        remote: ingest::resolve_ingest_remote(),
    })
}

/// Build the application router for integration tests / external embedding.
///
/// Mirrors the routes mounted by [`serve_with`] without binding a socket.
pub fn build_app(brain: BrainService, status: Arc<DaemonStatus>, hub: HubGate) -> Router {
    router(app_state(
        Arc::new(brain),
        status,
        MetricsRegistry::shared(),
        hub,
    ))
}

/// Build the application router with hosted MCP mounted, for integration tests.
///
/// Mirrors [`serve_with`]: `/mcp` mounts when a shared secret or OAuth is
/// configured, and OAuth discovery routes mount only when `oauth` is set.
/// Configuration is injected rather than read from the environment.
pub fn build_app_with_mcp(
    brain: BrainService,
    status: Arc<DaemonStatus>,
    hub: HubGate,
    mcp_secret: Option<String>,
    oauth: Option<OAuthConfig>,
) -> Router {
    let brain = Arc::new(brain);
    let oauth = oauth.map(Arc::new);
    let mut state = app_state(
        Arc::clone(&brain),
        status,
        MetricsRegistry::shared(),
        hub.clone(),
    );
    state.oauth = oauth.clone();
    mount_mcp(router(state), brain, hub, mcp_secret, oauth)
}

async fn issued_key_count(hub: &HubGate) -> usize {
    #[cfg(feature = "postgres")]
    if let Some(store) = &hub.key_store {
        return match store.has_active_keys().await {
            Ok(true) => 1,
            Ok(false) => 0,
            Err(e) => {
                tracing::warn!(error = %e, "issued key count failed; treating as zero");
                0
            }
        };
    }
    let _ = hub;
    0
}

fn app_state(
    brain: Arc<BrainService>,
    status: Arc<DaemonStatus>,
    metrics: Arc<MetricsRegistry>,
    mut hub: HubGate,
) -> AppState {
    hub.agent_store = Some(brain.store());
    AppState {
        brain,
        status,
        metrics,
        hub,
        oauth: None,
        graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        #[cfg(feature = "postgres")]
        hub_activity: None,
    }
}

/// Browsers must not reuse `/api/*` JSON (graph/status used to boot from a stale cache).
async fn no_store_api(req: Request, next: Next) -> Response {
    let is_api = req.uri().path().starts_with("/api/");
    let mut res = next.run(req).await;
    if is_api {
        res.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    res
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "ok": true, "service": "kurultai" }))
}

/// Prometheus text exposition of in-process query histograms (#102 thin).
async fn api_metrics(State(state): State<AppState>) -> impl IntoResponse {
    let body = state.metrics.render_prometheus();
    (
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
        )],
        body,
    )
}

/// Browser-reported Brain perf samples (#102 client half). Numbers + enum
/// labels only — no queries, ids, or URLs cross this boundary.
async fn api_metrics_client(
    State(state): State<AppState>,
    Json(report): Json<crate::metrics::ClientReport>,
) -> impl IntoResponse {
    const MAX_SAMPLES: usize = 500;
    let mut accepted = 0usize;
    let mut rejected = 0usize;
    for s in report.samples.iter().take(MAX_SAMPLES) {
        if state.metrics.observe_client(s) {
            accepted += 1;
        } else {
            rejected += 1;
        }
    }
    let truncated = report.samples.len().saturating_sub(MAX_SAMPLES);
    (
        StatusCode::ACCEPTED,
        Json(serde_json::json!({
            "accepted": accepted,
            "rejected": rejected,
            "truncated": truncated,
        })),
    )
}

/// `/api/status` fields an issued hub key may see. Everything else is dropped,
/// so a new instance-wide field stays hidden until listed here.
const TEAM_STATUS_FIELDS: &[&str] = &[
    "ok",
    "service",
    "version",
    "instance",
    "auth",
    "can_write",
    "can_post",
    "uptime_secs",
    "api_url",
    "synthesizer",
    "request_id",
];

async fn api_status(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    headers: HeaderMap,
    extensions: axum::http::Extensions,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("api_status", request_id=%request_id);
    match state.brain.atom_count().await {
        Ok(atoms) => match state.brain.lane_counts().await {
            Ok((trusted, quarantine, merge_pending)) => {
                let memory = match state.brain.tier_counts().await {
                    Ok((hot, warm, cold)) => serde_json::json!({
                        "hot": hot,
                        "warm": warm,
                        "cold": cold,
                    }),
                    Err(_) => serde_json::Value::Null,
                };
                let inbox = state.status.inbox_summary();
                let instance = std::env::var("KURULTAI_INSTANCE_NAME")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let cf_access = state.hub.cf_access.is_some();
                let auth_mode = if cf_access {
                    "cloudflare"
                } else if state.hub.auth == HubAuth::ApiKey {
                    "token"
                } else {
                    "open"
                };
                let write_config = auth::WriteAuthConfig::resolve(&extensions);
                let peer = extensions
                    .get::<ConnectInfo<SocketAddr>>()
                    .map(|info| info.0);
                let is_agent = hey::is_agent_caller(&state, &principal, &headers).await;
                let can_write =
                    auth::can_write(&state.hub, &write_config, &headers, is_agent).await;
                let can_post = hey::can_post(&state, &headers, peer, &write_config).await;
                let mut body = serde_json::json!({
                    "ok": true,
                    "service": "kurultai",
                    "version": env!("CARGO_PKG_VERSION"),
                    "instance": instance,
                    "auth": {
                        "mode": auth_mode,
                        "cf_access": cf_access,
                        "oauth": state.oauth.is_some(),
                    },
                    "atoms": atoms,
                    "can_write": can_write,
                    "can_post": can_post,
                    "uptime_secs": settings::uptime_secs(),
                    "api_url": settings::agent_api_url(&state),
                    "synthesizer": state.brain.synthesizer_name(),
                    "request_id": &request_id,
                    "brain": {
                        "trusted_count": trusted,
                        "quarantine_count": quarantine,
                        "merge_candidates_pending": merge_pending,
                    },
                    "inbox": inbox,
                    "memory": memory,
                    "scheduler": state.status.snapshot(),
                    "metrics": state.metrics.summary_json(),
                });
                // Source names and removal counts: for callers who may write.
                if can_write && !principal.is_hub_key() {
                    let modes = state
                        .status
                        .reconcile_modes
                        .lock()
                        .map(|modes| modes.clone())
                        .unwrap_or_default();
                    match state.brain.reconcile_overview(&modes).await {
                        Ok(sources) => body["reconcile"] = serde_json::json!(sources),
                        Err(e) => tracing::warn!(error = %e, "reconcile status unavailable"),
                    }
                }
                if principal.is_hub_key() {
                    if let Some(fields) = body.as_object_mut() {
                        fields.retain(|name, _| TEAM_STATUS_FIELDS.contains(&name.as_str()));
                    }
                }
                Ok(Json(body))
            }
            Err(e) => Err(json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                e.to_string(),
                &request_id,
            )),
        },
        Err(e) if principal.is_hub_key() => Err(json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            e.to_string(),
            &request_id,
        )),
        Err(e) => Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({
                "ok": false,
                "service": "kurultai",
                "version": env!("CARGO_PKG_VERSION"),
                "atoms": null,
                "error": e.to_string(),
                "request_id": &request_id,
                "scheduler": state.status.snapshot(),
                "metrics": state.metrics.summary_json(),
            })),
        )),
    }
}

/// Full-atom list ceiling — large Brain loads must use `/api/graph` tiers instead.
/// Each row carries the atom's content, so a whole-corpus page holds a reader
/// for seconds and returns tens of megabytes.
const ATOMS_LIST_CEILING: usize = 1_000;
/// Lean graph node ceiling for max-mode progressive loads.
const GRAPH_LIST_CEILING: usize = 20_000;

fn parse_atoms_limit(raw: Option<&str>) -> usize {
    match raw {
        Some(s) => s
            .parse::<usize>()
            .unwrap_or(500)
            .clamp(1, ATOMS_LIST_CEILING),
        None => 500,
    }
}

fn parse_graph_limit(raw: Option<&str>) -> usize {
    match raw {
        Some("max") | Some("all") => GRAPH_LIST_CEILING,
        Some(s) => s
            .parse::<usize>()
            .unwrap_or(GRAPH_LIST_CEILING)
            .clamp(1, 50_000),
        None => GRAPH_LIST_CEILING,
    }
}

/// One `/api/atoms` row: the search-result shape plus the atom's memory tier.
#[derive(serde::Serialize)]
struct AtomRow {
    #[serde(flatten)]
    result: crate::types::SearchResult,
    memory_tier: crate::memory::MemoryTier,
}

async fn api_atoms(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Vec<AtomRow>>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("api_atoms", request_id=%request_id);
    state.status.touch_client_activity();
    let limit = parse_atoms_limit(params.get("limit").map(String::as_str));
    let include_quarantine = params
        .get("include_quarantine")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    state
        .brain
        .list_atoms_for_caller(
            limit,
            include_quarantine,
            principal.team_id(),
            Some(&caller_ctx),
        )
        .await
        .map(|atoms| {
            Json(
                atoms
                    .into_iter()
                    .enumerate()
                    .map(|(i, atom)| AtomRow {
                        memory_tier: state.brain.memory_tier(&atom),
                        result: crate::types::SearchResult {
                            atom,
                            score: 1.0,
                            rank: i,
                            matched_by: vec!["list".to_string()],
                            degraded: Vec::new(),
                        },
                    })
                    .collect(),
            )
        })
        .map_err(|e| {
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                e.to_string(),
                &request_id,
            )
        })
}

/// Read-only browse for the `/ui/db` table view — SELECT-only whitelist in
/// `store.db_page_sync`; there is no write path behind this endpoint.
async fn api_db_table(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Path(table): Path<String>,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("api_db_table", request_id=%request_id, table=%table);
    state.status.touch_client_activity();
    refuse_hub_key_unscoped(&principal, "db browse", &request_id)?;
    let scope_filter =
        crate::store::SearchFilter::default().with_provenance_caller(None, Some(&caller_ctx));
    if scope_filter.provenance_scope.is_some() {
        return Err(json_error(
            StatusCode::FORBIDDEN,
            "db browser is not available for scoped seat tokens; use /api/search or /api/graph",
            &request_id,
        ));
    }
    let sort = params.get("sort").cloned().unwrap_or_default();
    let desc = params.get("dir").map(|d| d == "desc").unwrap_or(false);
    let browse = crate::store::DbBrowse {
        table: table.clone(),
        sort,
        desc,
        q: params.get("q").cloned(),
        lane: params.get("lane").cloned(),
        tier: params.get("tier").cloned(),
        source: params.get("source").cloned(),
        policy: state.brain.tier_policy(),
        limit: params
            .get("limit")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(100),
        offset: params
            .get("offset")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0),
    };
    let store = state.brain.store();
    let page = async {
        let (rows, total) = store.db_page(&browse).await?;
        let sources = store.db_sources().await?;
        let stats = match store.source_stats().await {
            Ok(stats) => Some(stats),
            Err(crate::KurultaiError::Unsupported(_)) => None,
            Err(e) => return Err(e),
        };
        Ok::<_, crate::KurultaiError>((rows, total, sources, stats))
    };
    match page.await {
        Ok((rows, total, sources, source_stats)) => Ok(Json(serde_json::json!({
            "ok": true,
            "request_id": &request_id,
            "table": table,
            "count": rows.len(),
            "total": total,
            "sources": sources,
            "source_stats": source_stats,
            "rows": rows,
        }))),
        Err(e) => {
            let status = match e {
                crate::KurultaiError::Unsupported(_) => StatusCode::NOT_IMPLEMENTED,
                _ => StatusCode::BAD_REQUEST,
            };
            Err(json_error(status, e.to_string(), &request_id))
        }
    }
}

async fn api_ontology(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("api_ontology", request_id=%request_id);
    state.status.touch_client_activity();
    let store = state.brain.store();
    let view = scoped_ontology(&state, &principal, &caller_ctx);
    let entities = match store.list_ontology_entities(view.fetch_limit(500)).await {
        Ok(v) => v,
        Err(e) => {
            return Err(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                e.to_string(),
                &request_id,
            ));
        }
    };
    let links = match store.list_ontology_links(None).await {
        Ok(v) => v,
        Err(e) => {
            return Err(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                e.to_string(),
                &request_id,
            ));
        }
    };
    // High ceiling — class rows are not subject to the graph entity sample cap.
    const ONTOLOGY_CLASS_LIST_LIMIT: usize = 4096;
    let classes = match store
        .list_ontology_entities_by_kind("class", ONTOLOGY_CLASS_LIST_LIMIT)
        .await
    {
        Ok(v) => v,
        Err(e) => {
            return Err(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                e.to_string(),
                &request_id,
            ));
        }
    };
    let class_counts = match store.ontology_instance_of_counts().await {
        Ok(v) => v,
        Err(e) => {
            return Err(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                e.to_string(),
                &request_id,
            ));
        }
    };
    let internal = |e: KurultaiError| {
        json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            e.to_string(),
            &request_id,
        )
    };
    let entities = view.entities_up_to(entities, 500).await.map_err(internal)?;
    let links = view.links(links).await.map_err(internal)?;
    let classes = view.entities(classes).await.map_err(internal)?;
    // The store's totals span every team; a hub key counts its visible links.
    let class_counts = if principal.is_hub_key() {
        let mut counts = std::collections::BTreeMap::new();
        for link in &links {
            if link.rel == crate::types::OntologyLinkType::InstanceOf {
                *counts.entry(link.to_id.clone()).or_insert(0usize) += 1;
            }
        }
        counts
    } else {
        class_counts
    };
    Ok(Json(serde_json::json!({
        "ok": true,
        "request_id": &request_id,
        "entities": entities,
        "links": links,
        "classes": classes,
        "class_counts": class_counts,
    })))
}

#[derive(Debug, Deserialize)]
struct ClassInstancesQuery {
    #[serde(default = "class_instances_default_limit")]
    limit: usize,
}

fn class_instances_default_limit() -> usize {
    200
}

async fn api_ontology_class_instances(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    axum::extract::Path(class_id): axum::extract::Path<String>,
    axum::extract::Query(q): axum::extract::Query<ClassInstancesQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("api_ontology_class_instances", request_id=%request_id);
    state.status.touch_client_activity();
    let limit = q.limit.clamp(1, 500);
    let store = state.brain.store();
    let view = scoped_ontology(&state, &principal, &caller_ctx);
    let instances = match store
        .list_ontology_instances_of_class(&class_id, view.fetch_limit(limit))
        .await
    {
        Ok(v) => v,
        Err(e) => {
            return Err(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                e.to_string(),
                &request_id,
            ));
        }
    };
    let instances = view.entities_up_to(instances, limit).await.map_err(|e| {
        json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            e.to_string(),
            &request_id,
        )
    })?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "request_id": &request_id,
        "class_id": class_id,
        "instances": instances,
    })))
}

#[derive(Debug, Deserialize)]
struct RelationsQuery {
    id: String,
}

/// Most relations returned for one entity; a class can have thousands.
const RELATIONS_LIMIT: usize = 200;

/// One entity with its approved links in both directions. An entity outside the
/// caller's scope is reported like a missing one.
async fn api_ontology_relations(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    axum::extract::Query(q): axum::extract::Query<RelationsQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("api_ontology_relations", request_id=%request_id);
    state.status.touch_client_activity();
    // Scoped views do not filter by team, so issued keys are refused.
    refuse_hub_key_unscoped(&principal, "ontology relations", &request_id)?;
    let internal = |e: KurultaiError| {
        json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            e.to_string(),
            &request_id,
        )
    };
    let store = state.brain.store();
    let view = scoped_ontology(&state, &principal, &caller_ctx);
    let found = store.get_ontology_entity(&q.id).await.map_err(internal)?;
    let entity = view
        .entities(found.into_iter().collect())
        .await
        .map_err(internal)?
        .pop();
    let Some(entity) = entity else {
        return Err(json_error(
            StatusCode::NOT_FOUND,
            "entity not found",
            &request_id,
        ));
    };
    let links = store
        .list_ontology_links(Some(&entity.id))
        .await
        .map_err(internal)?;
    let mut relations = Vec::new();
    let mut truncated = false;
    // Scope before the cap: hidden links must not use up the limit.
    for link in links {
        let Some(link) = view.links(vec![link]).await.map_err(internal)?.pop() else {
            continue;
        };
        let outgoing = link.from_id == entity.id;
        let other_id = if outgoing { &link.to_id } else { &link.from_id };
        let Some(other) = store
            .get_ontology_entity(other_id)
            .await
            .map_err(internal)?
        else {
            continue;
        };
        if relations.len() == RELATIONS_LIMIT {
            truncated = true;
            break;
        }
        relations.push(serde_json::json!({
            "id": link.id,
            "rel": link.rel,
            "outgoing": outgoing,
            "entity": other,
        }));
    }
    Ok(Json(serde_json::json!({
        "ok": true,
        "request_id": &request_id,
        "entity": entity,
        "relations": relations,
        "truncated": truncated,
    })))
}

#[derive(Debug, Deserialize)]
struct OntologyPromoteBody {
    atom_id: String,
    class_id: String,
}

/// Atom → ontology instance + `instance_of` (does not change trust_lane).
/// Distinct from [`api_promote`] (quarantine → trusted).
async fn api_ontology_promote(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    headers: HeaderMap,
    Json(body): Json<OntologyPromoteBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("api_ontology_promote", request_id=%request_id);
    state.status.touch_client_activity();
    let atom_id = body.atom_id.trim();
    let class_id = body.class_id.trim();
    if atom_id.is_empty() || class_id.is_empty() {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "atom_id and class_id are required",
            &request_id,
        ));
    }
    ensure_atom_in_scope(&state, &principal, &caller_ctx, atom_id, &request_id).await?;
    let actor = http_actor(&principal);
    let store = state.brain.store();
    let promoted = if hey::is_agent_caller(&state, &principal, &headers).await {
        crate::ontology::agent_promote_atom_to_entity(store.as_ref(), atom_id, class_id, &actor)
            .await
    } else {
        crate::ontology::promote_atom_to_entity(store.as_ref(), atom_id, class_id, &actor).await
    };
    match promoted {
        Ok(entity) => {
            #[cfg(feature = "postgres")]
            log_hub_write(
                &state,
                &principal,
                "ontology_promote",
                "http",
                Some(class_id),
                Some(atom_id),
            )
            .await;
            Ok(Json(serde_json::json!({
                "ok": true,
                "request_id": &request_id,
                "entity_id": entity.id,
                "atom_id": entity.atom_id,
                "class_id": class_id,
                "actor": actor,
            })))
        }
        Err(e) => {
            let status = match &e {
                KurultaiError::Store(msg)
                    if msg.contains("ontology_promote")
                        && msg.contains("atom")
                        && msg.contains("not found") =>
                {
                    StatusCode::NOT_FOUND
                }
                KurultaiError::Store(msg)
                    if msg.contains("ontology_promote")
                        && msg.contains("class")
                        && msg.contains("not found") =>
                {
                    StatusCode::BAD_REQUEST
                }
                _ => StatusCode::BAD_REQUEST,
            };
            Err(json_error(status, e.to_string(), &request_id))
        }
    }
}

async fn api_graph(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("api_graph", request_id=%request_id);
    state.status.touch_client_activity();
    refuse_hub_key_unscoped(&principal, "graph", &request_id)?;
    let limit = parse_graph_limit(params.get("limit").map(String::as_str));
    let tier = params
        .get("tier")
        .and_then(|s| crate::memory::MemoryTier::parse(s));
    if let Some(raw) = params.get("tier") {
        if tier.is_none() && !raw.is_empty() {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                format!("invalid tier '{raw}' (want hot|warm|cold)"),
                &request_id,
            ));
        }
    }
    let timer = TimedObserve::start(Arc::clone(&state.metrics), MetricOp::Graph);
    let include_quarantine = params
        .get("include_quarantine")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let source = params
        .get("source")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let exclude_source = params
        .get("exclude_source")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let key = GraphKey {
        tier,
        limit,
        include_quarantine,
        source: source.map(String::from),
        exclude_source: exclude_source.map(String::from),
    };
    let scope_filter = crate::store::SearchFilter::trusted(!include_quarantine)
        .with_source(source)
        .with_exclude_source(exclude_source)
        .with_provenance_caller(None, Some(&caller_ctx));
    let scoped_graph = scope_filter.provenance_scope.is_some();
    // Publish-on-mutation (#324): when the store can observe its own writes
    // (SQLite solo — the indexer + API + MCP all funnel through it), serve a
    // prepared snapshot built at the current `atom_epoch` byte-for-byte. The
    // Postgres hub returns `u64::MAX` — other processes write there — so it
    // always assembles live. Ordering-only writes (`touch_access`) don't bump:
    // prepared ordering may lag until the next content mutation.
    let epoch = state.brain.store().atom_epoch();
    if !scoped_graph && epoch != u64::MAX {
        if let Ok(cache) = state.graph_cache.lock() {
            if let Some(p) = cache.get(&key) {
                if p.epoch == epoch {
                    timer.success(p.count as u64);
                    return Ok(graph_json_response(&request_id, &key, p));
                }
            }
        }
    }
    match state
        .brain
        .list_graph_nodes_for_caller(
            tier,
            limit,
            include_quarantine,
            source,
            exclude_source,
            Some(&caller_ctx),
        )
        .await
    {
        Ok(nodes) => {
            let count = nodes.len();
            let prepared = Arc::new(PreparedGraph {
                epoch,
                count,
                nodes_json: serde_json::to_string(&nodes).unwrap_or_else(|_| "[]".to_string()),
            });
            if !scoped_graph && epoch != u64::MAX {
                if let Ok(mut cache) = state.graph_cache.lock() {
                    if cache.len() >= GRAPH_CACHE_MAX_KEYS {
                        cache.retain(|_, p| p.epoch == epoch);
                        if cache.len() >= GRAPH_CACHE_MAX_KEYS {
                            cache.clear();
                        }
                    }
                    cache.insert(key.clone(), Arc::clone(&prepared));
                }
            }
            timer.success(count as u64);
            Ok(graph_json_response(&request_id, &key, &prepared))
        }
        Err(e) => {
            timer.failure();
            Err(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                e.to_string(),
                &request_id,
            ))
        }
    }
}

/// Render the `/api/graph` response body with the prepared `nodes` array
/// spliced in verbatim — zero per-node assembly on a snapshot hit.
fn graph_json_response(request_id: &str, key: &GraphKey, p: &PreparedGraph) -> Response {
    let opt_str = |v: Option<&str>| match v {
        Some(s) => serde_json::to_string(s).unwrap_or_else(|_| "null".into()),
        None => "null".into(),
    };
    let body = format!(
        "{{\"ok\":true,\"request_id\":{rid},\"tier\":{tier},\"source\":{src},\
         \"exclude_source\":{excl},\"count\":{count},\"graph_epoch\":{epoch},\"nodes\":{nodes}}}",
        rid = serde_json::to_string(request_id).unwrap_or_else(|_| "null".into()),
        tier = opt_str(key.tier.map(|t| t.as_str())),
        src = opt_str(key.source.as_deref()),
        excl = opt_str(key.exclude_source.as_deref()),
        count = p.count,
        epoch = p.epoch,
        nodes = p.nodes_json,
    );
    (
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        )],
        body,
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
struct TouchBody {
    atom_id: String,
}

async fn api_touch(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Json(body): Json<TouchBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("api_touch", request_id=%request_id);
    state.status.touch_client_activity();
    ensure_atom_in_scope(&state, &principal, &caller_ctx, &body.atom_id, &request_id).await?;
    match state
        .brain
        .touch_access_for_caller(&body.atom_id, Some(&caller_ctx))
        .await
    {
        Ok(Some(atom)) => {
            let file_path = atom
                .metadata
                .get("file_path")
                .cloned()
                .filter(|s| !s.is_empty());
            Ok(Json(serde_json::json!({
                "ok": true,
                "request_id": &request_id,
                "atom_id": atom.id,
                "title": atom.title,
                "source": atom.source,
                "summary": atom.summary,
                "tags": atom.tags,
                "file_path": file_path,
                "indexed_at": atom.indexed_at,
                "last_accessed_at": atom.last_accessed_at,
            })))
        }
        Ok(None) => Err(json_error(
            StatusCode::NOT_FOUND,
            "atom not found",
            &request_id,
        )),
        Err(e) => {
            let status = match &e {
                KurultaiError::Store(msg) if msg.contains("atom not found") => {
                    StatusCode::NOT_FOUND
                }
                _ => StatusCode::BAD_REQUEST,
            };
            Err(json_error(status, e.to_string(), &request_id))
        }
    }
}

#[derive(Debug, Deserialize)]
struct PromoteBody {
    atom_id: String,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RememberHttpBody {
    title: String,
    summary: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    conversation_id: Option<String>,
    #[serde(default)]
    message_id: Option<String>,
}

async fn api_remember(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    headers: HeaderMap,
    extensions: Extensions,
    Json(body): Json<RememberHttpBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("api_remember", request_id=%request_id);
    // A Postgres hub stores only team/company atoms and remember does not stamp
    // a team yet, so issued keys are refused up front (#115).
    refuse_hub_key_unscoped(&principal, "remember", &request_id)?;
    state.status.touch_client_activity();
    let config = auth::WriteAuthConfig::resolve(&extensions);
    let mut ctx = http_write_context(&principal, &headers, body.project.clone());
    ctx.mode = config.mode;
    ctx.agent_id = auth::remember_agent_id(
        &state.hub,
        &config,
        &headers,
        principal.agent_id(),
        ctx.agent_id.as_deref(),
    )
    .await
    .map_err(|status| {
        let message = if status == StatusCode::UNAUTHORIZED {
            "unknown or revoked bearer token"
        } else {
            "agent key lookup failed"
        };
        json_error(status, message, &request_id)
    })?;
    crate::provenance::apply_remember_lineage(
        &mut ctx,
        body.conversation_id.as_deref(),
        body.message_id.as_deref(),
    );
    let project = crate::project::resolve_project(body.project.as_deref());
    match state
        .brain
        .remember_with(
            body.title.trim(),
            body.summary.trim(),
            &body.tags,
            &[(crate::project::PROJECT_METADATA_KEY, project.as_str())],
            &ctx,
        )
        .await
    {
        Ok(id) => Ok(Json(serde_json::json!({
            "ok": true,
            "request_id": &request_id,
            "atom_id": id,
        }))),
        Err(e) => {
            let status = match &e {
                KurultaiError::Config(_) => StatusCode::BAD_REQUEST,
                KurultaiError::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
                KurultaiError::Other(_) => StatusCode::INTERNAL_SERVER_ERROR,
                _ => StatusCode::BAD_REQUEST,
            };
            Err(json_error(status, e.to_string(), &request_id))
        }
    }
}

async fn api_promote(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Json(body): Json<PromoteBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("api_promote", request_id=%request_id);
    state.status.touch_client_activity();
    if let Some(reason) = &body.reason {
        if reason.chars().count() > 200 {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                "reason must be at most 200 characters",
                &request_id,
            ));
        }
    }
    ensure_atom_in_scope(&state, &principal, &caller_ctx, &body.atom_id, &request_id).await?;
    let actor = http_actor(&principal);
    match state
        .brain
        .promote(&body.atom_id, &actor, body.reason.as_deref())
        .await
    {
        Ok(res) => {
            #[cfg(feature = "postgres")]
            log_hub_write(
                &state,
                &principal,
                "promote",
                "http",
                body.reason.as_deref(),
                Some(&body.atom_id),
            )
            .await;
            Ok(Json(serde_json::json!({
                "ok": true,
                "request_id": &request_id,
                "atom_id": res.atom_id,
                "actor": res.actor,
            })))
        }
        Err(e) => Err(json_error(
            StatusCode::BAD_REQUEST,
            e.to_string(),
            &request_id,
        )),
    }
}

/// The recent-activity ring is shared by every caller (questions, answers, atom
/// ids) and carries no team, so issued hub keys are refused.
async fn api_activity(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    refuse_hub_key_unscoped(&principal, "activity", &request_id)?;
    refuse_scoped_seat(&caller_ctx, "activity", &request_id)?;
    let since: u64 = params
        .get("since")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let (next_seq, events) = state.brain.activity().since(since);
    Ok(Json(serde_json::json!({
        "next_seq": next_seq,
        "events": events,
    })))
}

#[cfg(feature = "postgres")]
async fn api_hub_activity(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let limit = params
        .get("limit")
        .and_then(|v| v.parse().ok())
        .unwrap_or(50)
        .clamp(1, 500);
    let Some(store) = state.hub_activity.as_ref() else {
        return Err(json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "hub activity log requires KURULTAI_FEATURE_HUB=1 with Postgres",
            &request_id,
        ));
    };
    // An issued key sees only its own team's writes (#115); operators without a
    // key principal (loopback / CF Access / CLI) see everything.
    match store.list_scoped(principal.team_id(), limit).await {
        Ok(entries) => Ok(Json(serde_json::json!({ "ok": true, "entries": entries }))),
        Err(e) => Err(json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            e.to_string(),
            &request_id,
        )),
    }
}

#[cfg(not(feature = "postgres"))]
async fn api_hub_activity(
    State(_state): State<AppState>,
    Query(_params): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    Err(json_error(
        StatusCode::SERVICE_UNAVAILABLE,
        "hub activity log requires postgres feature",
        &request_id,
    ))
}

/// Surfaces that are not team-aware yet (graph, raw table browse) fail closed
/// for issued hub keys rather than leaking other teams' rows (#115).
fn refuse_hub_key_unscoped(
    principal: &MaybeHubPrincipal,
    surface: &str,
    request_id: &str,
) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    if principal.is_hub_key() {
        return Err(json_error(
            StatusCode::FORBIDDEN,
            format!("{surface} is not available to team-scoped hub keys"),
            request_id,
        ));
    }
    Ok(())
}

/// Surfaces whose rows carry no usable provenance filter are refused to seats
/// with a provenance scope.
fn refuse_scoped_seat(
    caller_ctx: &WriteContext,
    surface: &str,
    request_id: &str,
) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    if BrainService::caller_read_filter(None, Some(caller_ctx))
        .provenance_scope
        .is_some()
    {
        return Err(json_error(
            StatusCode::FORBIDDEN,
            format!("{surface} is not available to scoped seat tokens"),
            request_id,
        ));
    }
    Ok(())
}

fn scoped_ontology<'a>(
    state: &'a AppState,
    principal: &MaybeHubPrincipal,
    caller_ctx: &WriteContext,
) -> crate::ontology::ScopedView<'a> {
    crate::ontology::ScopedView::new(
        state.brain.store_ref(),
        BrainService::caller_read_filter(principal.team_id(), Some(caller_ctx)),
    )
}

/// By-id mutations must not reach atoms outside the caller's lane or provenance
/// scope. Those ids look exactly like missing ones (404).
async fn ensure_atom_in_scope(
    state: &AppState,
    principal: &MaybeHubPrincipal,
    caller_ctx: &WriteContext,
    atom_id: &str,
    request_id: &str,
) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    let filter = BrainService::caller_read_filter(principal.team_id(), Some(caller_ctx));
    match state.brain.hidden_from(atom_id, &filter).await {
        Ok(false) => Ok(()),
        Ok(true) => Err(json_error(
            StatusCode::NOT_FOUND,
            "atom not found",
            request_id,
        )),
        Err(e) => Err(json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            e.to_string(),
            request_id,
        )),
    }
}

fn http_actor(principal: &MaybeHubPrincipal) -> String {
    if let Some(agent) = principal.agent_id() {
        format!("hub:{agent}")
    } else {
        crate::write_policy::WriteContext::from_env(crate::write_policy::WriteTransport::Http)
            .actor()
    }
}

#[cfg(feature = "postgres")]
async fn log_hub_write(
    state: &AppState,
    principal: &MaybeHubPrincipal,
    namespace: &str,
    transport: &str,
    reason: Option<&str>,
    atom_id: Option<&str>,
) {
    let (Some(store), Some(p)) = (state.hub_activity.as_ref(), principal.0.as_ref()) else {
        return;
    };
    if let Err(e) = store
        .append(
            &p.agent_id,
            &p.team_id,
            namespace,
            transport,
            reason,
            atom_id,
        )
        .await
    {
        tracing::warn!(error = %e, "hub activity append failed");
    }
}

fn default_limit() -> usize {
    10
}

#[derive(Debug, Deserialize)]
struct SearchQuery {
    q: String,
    #[serde(default = "default_limit")]
    limit: usize,
    #[serde(default)]
    include_quarantine: bool,
    #[serde(default)]
    source: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AskQuery {
    question: String,
    /// `?web=true` — ephemeral Perplexity augmentation when local context is
    /// thin (no-op unless the daemon has web search configured).
    #[serde(default)]
    web: bool,
}

#[derive(Debug, Deserialize)]
struct SearchBody {
    query: String,
    #[serde(default = "default_limit")]
    limit: usize,
    #[serde(default)]
    include_quarantine: bool,
    #[serde(default)]
    source: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RecallBody {
    /// Project namespace. Omit to fall back to `$KURULTAI_PROJECT`, then `"default"`.
    #[serde(default)]
    project: Option<String>,
    query: String,
    #[serde(default = "default_limit")]
    limit: usize,
    #[serde(default)]
    include_quarantine: bool,
    #[serde(default)]
    bypass_governor: bool,
}

/// JSON hits plus an `X-Kurultai-Degraded` header (comma-separated arms) so an
/// empty array from a failed arm is distinguishable from a true miss.
fn degraded_response<T: serde::Serialize>(
    hits: Vec<T>,
    degraded: &[String],
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let mut resp = Json(hits).into_response();
    if !degraded.is_empty() {
        if let Ok(v) = axum::http::HeaderValue::from_str(&degraded.join(",")) {
            resp.headers_mut().insert("x-kurultai-degraded", v);
        }
    }
    resp
}

fn governor_recall_response(
    hits: Vec<crate::brain::AgentAtomView>,
    degraded: &[String],
    gov: &crate::governor::GovernorHttpMeta,
) -> axum::response::Response {
    let mut resp = degraded_response(hits, degraded);
    if let Ok(v) = axum::http::HeaderValue::from_str(gov.outcome.header_value()) {
        resp.headers_mut().insert("x-kurultai-governor", v);
    }
    if let Some(c) = gov.counts {
        if let Ok(v) = axum::http::HeaderValue::from_str(&format!(
            "active={},shadow={},unused={}",
            c.active, c.shadow, c.unused
        )) {
            resp.headers_mut().insert("x-kurultai-governor-counts", v);
        }
    }
    resp
}

async fn search_post(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Json(body): Json<SearchBody>,
) -> Result<axum::response::Response, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("search_post", request_id=%request_id);
    state.status.touch_client_activity();
    let timer = TimedObserve::start(Arc::clone(&state.metrics), MetricOp::Search);
    match state
        .brain
        .search_scoped_hub_ctx_via_blood(
            &body.query,
            body.limit,
            body.include_quarantine,
            body.source.as_deref(),
            principal.team_id(),
            Some(&caller_ctx),
        )
        .await
    {
        Ok((results, degraded)) => {
            timer.success(results.len() as u64);
            Ok(degraded_response(results, &degraded))
        }
        Err(e) => {
            timer.failure();
            Err(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                e.to_string(),
                &request_id,
            ))
        }
    }
}

async fn recall_post(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Json(body): Json<RecallBody>,
) -> Result<axum::response::Response, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("recall_post", request_id=%request_id);
    state.status.touch_client_activity();
    match state
        .brain
        .recall_for_agent_ctx_via_blood(
            &crate::project::resolve_project(body.project.as_deref()),
            &body.query,
            body.limit,
            body.include_quarantine,
            principal.team_id(),
            Some(&caller_ctx),
            body.bypass_governor || caller_ctx.governor_bypass,
        )
        .await
    {
        Ok((views, degraded, gov)) => Ok(governor_recall_response(views, &degraded, &gov)),
        Err(e) => Err(json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            e.to_string(),
            &request_id,
        )),
    }
}

async fn search_get(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Query(query): Query<SearchQuery>,
) -> Result<axum::response::Response, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("search_get", request_id=%request_id);
    state.status.touch_client_activity();
    let timer = TimedObserve::start(Arc::clone(&state.metrics), MetricOp::Search);
    match state
        .brain
        .search_scoped_hub_ctx_via_blood(
            &query.q,
            query.limit,
            query.include_quarantine,
            query.source.as_deref(),
            principal.team_id(),
            Some(&caller_ctx),
        )
        .await
    {
        Ok((results, degraded)) => {
            timer.success(results.len() as u64);
            Ok(degraded_response(results, &degraded))
        }
        Err(e) => {
            timer.failure();
            Err(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                e.to_string(),
                &request_id,
            ))
        }
    }
}

#[derive(Debug, Deserialize)]
struct AskBody {
    question: String,
    /// `web: true` — ephemeral Perplexity augmentation when local context is
    /// thin (no-op unless the daemon has web search configured).
    #[serde(default)]
    web: bool,
}

async fn ask_post(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Json(body): Json<AskBody>,
) -> Result<Json<Answer>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("ask_post", request_id=%request_id);
    state.status.touch_client_activity();
    let timer = TimedObserve::start(Arc::clone(&state.metrics), MetricOp::Ask);
    let fut = state
        .brain
        .ask_for_caller(
            &body.question,
            principal.team_id(),
            Some(&caller_ctx),
            body.web,
        )
        .await;
    match fut {
        Ok(answer) => {
            timer.success(answer.citations.len() as u64);
            Ok(Json(answer))
        }
        Err(e) => {
            timer.failure();
            Err(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                e.to_string(),
                &request_id,
            ))
        }
    }
}

async fn ask_get(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Query(query): Query<AskQuery>,
) -> Result<Json<Answer>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("ask_get", request_id=%request_id);
    state.status.touch_client_activity();
    let timer = TimedObserve::start(Arc::clone(&state.metrics), MetricOp::Ask);
    let res = state
        .brain
        .ask_for_caller(
            &query.question,
            principal.team_id(),
            Some(&caller_ctx),
            query.web,
        )
        .await;
    match res {
        Ok(answer) => {
            timer.success(answer.citations.len() as u64);
            Ok(Json(answer))
        }
        Err(e) => {
            timer.failure();
            Err(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                e.to_string(),
                &request_id,
            ))
        }
    }
}

#[derive(Debug, Deserialize)]
struct CiteBody {
    source: String,
    source_id: String,
}

async fn cite_post(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Json(body): Json<CiteBody>,
) -> Result<Json<Option<Citation>>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("cite_post", request_id=%request_id);
    let timer = TimedObserve::start(Arc::clone(&state.metrics), MetricOp::Cite);
    match state
        .brain
        .cite_for_caller_via_blood(
            &body.source,
            &body.source_id,
            principal.team_id(),
            Some(&caller_ctx),
        )
        .await
    {
        Ok(citation) => {
            timer.success(u64::from(citation.is_some()));
            Ok(Json(citation))
        }
        Err(e) => {
            timer.failure();
            Err(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                e.to_string(),
                &request_id,
            ))
        }
    }
}

#[derive(Debug, Deserialize)]
struct WhoKnowsBody {
    topic: String,
    #[serde(default = "default_limit")]
    limit: usize,
}

async fn who_knows_post(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Json(body): Json<WhoKnowsBody>,
) -> Result<Json<Vec<WhoKnowsEntry>>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("who_knows_post", request_id=%request_id);
    let timer = TimedObserve::start(Arc::clone(&state.metrics), MetricOp::WhoKnows);
    match state
        .brain
        .who_knows_for_caller_via_blood(
            &body.topic,
            body.limit,
            principal.team_id(),
            Some(&caller_ctx),
        )
        .await
    {
        Ok(entries) => {
            timer.success(entries.len() as u64);
            Ok(Json(entries))
        }
        Err(e) => {
            timer.failure();
            Err(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                e.to_string(),
                &request_id,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::markdown::MarkdownConnector;
    use crate::connectors::Connector;
    use crate::embed::{Embedder, NullEmbedder};
    use crate::mcp::interface::AgentRead;
    use crate::pipeline::IndexPipeline;
    use crate::rerank::NullReranker;
    use crate::store::{ReaderPoolMode, SqliteVecStore, Store};
    use crate::synthesize::ExtractiveSynthesizer;
    use crate::synthesize::Synthesizer;
    use crate::types::SearchResult;
    use crate::types::{SourceConfig, SourceKind};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use tower::ServiceExt;

    static HTTP_FIXTURE_SEQ: AtomicU64 = AtomicU64::new(1);

    fn test_brain() -> BrainService {
        let dir = std::env::temp_dir().join(format!(
            "kurultai-http-{}-{}",
            std::process::id(),
            HTTP_FIXTURE_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(SqliteVecStore::open(dir.join("store.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let synth: Arc<dyn Synthesizer> = Arc::new(ExtractiveSynthesizer::new());
        BrainService::new(store, embedder, Arc::new(NullReranker::new()), synth)
    }

    #[tokio::test]
    async fn health_ok() {
        let app = router(AppState {
            brain: Arc::new(test_brain()),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: HubGate::default(),
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn lazy_reader_pool_serves_concurrent_search_requests() {
        let dir = std::env::temp_dir().join(format!(
            "kurultai-http-lazy-{}-{}",
            std::process::id(),
            HTTP_FIXTURE_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(
            SqliteVecStore::open_with_reader_pool(dir.join("store.db"), 4, ReaderPoolMode::Lazy)
                .unwrap(),
        );
        assert_eq!(store.open_reader_count(), 0);
        let atom = crate::types::KnowledgeAtom {
            id: "lazy-1".into(),
            source: "markdown".into(),
            source_id: "/lazy-1.md".into(),
            title: "Lazy pool fixture".into(),
            summary: "lazy reader concurrency".into(),
            content: "LAZYPOOL_TOKEN concurrent search fixture".into(),
            tags: vec!["test".into()],
            source_updated_at: chrono::Utc::now(),
            indexed_at: chrono::Utc::now(),
            ..Default::default()
        };
        store.upsert(&atom).await.unwrap();
        let brain = Arc::new(BrainService::new(
            Arc::clone(&store) as Arc<dyn Store>,
            Arc::new(NullEmbedder::new(4)) as Arc<dyn Embedder>,
            Arc::new(NullReranker::new()),
            Arc::new(ExtractiveSynthesizer::new()) as Arc<dyn Synthesizer>,
        ));
        let app = router(app_state(
            brain,
            Arc::new(crate::daemon::DaemonStatus::default()),
            MetricsRegistry::shared(),
            HubGate::default(),
        ));
        let mut tasks = Vec::new();
        for i in 0..12 {
            let app = app.clone();
            tasks.push(tokio::spawn(async move {
                app.oneshot(
                    Request::builder()
                        .uri(format!("/search?q=LAZYPOOL_TOKEN&limit=5&req={i}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
                .status()
            }));
        }
        for task in tasks {
            assert_eq!(task.await.unwrap(), StatusCode::OK);
        }
        let opened = store.open_reader_count();
        assert!((1..=8).contains(&opened), "opened {opened} lazy readers");
    }

    #[tokio::test]
    async fn api_ontology_returns_seeded_classes() {
        let app = router(AppState {
            brain: Arc::new(test_brain()),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: HubGate::default(),
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/ontology")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["ok"], true);
        let entities = v["entities"].as_array().expect("entities");
        assert!(entities.len() >= 6);
        let ids: Vec<&str> = entities.iter().filter_map(|e| e["id"].as_str()).collect();
        assert!(ids.contains(&"class:memory"));
        assert!(ids.contains(&"class:note"));
        let links = v["links"].as_array().expect("links");
        assert!(links.len() >= 5);
        let classes = v["classes"].as_array().expect("classes");
        assert!(classes.len() >= 6);
        v["class_counts"].as_object().expect("class_counts");
    }

    // ── O3 proposal queue HTTP tests (#118) ──────────────────────────────────

    async fn seed_atom(brain: &BrainService, id: &str) {
        let atom = crate::types::KnowledgeAtom {
            id: id.into(),
            source: "markdown".into(),
            source_id: format!("/{id}.md"),
            title: "Fixture".into(),
            summary: "s".into(),
            content: "c".into(),
            tags: vec!["t".into()],
            source_updated_at: chrono::Utc::now(),
            indexed_at: chrono::Utc::now(),
            ..Default::default()
        };
        brain.store().upsert(&atom).await.unwrap();
    }

    fn proposal_app(brain: Arc<BrainService>) -> Router {
        router(app_state(
            brain,
            Arc::new(crate::daemon::DaemonStatus::default()),
            MetricsRegistry::shared(),
            HubGate::default(),
        ))
    }

    #[tokio::test]
    async fn api_remember_binds_agent_id_to_bearer_not_header() {
        let brain = Arc::new(test_brain());
        let (_id, key) = brain.store().register_agent("real-agent").await.unwrap();
        let app = proposal_app(Arc::clone(&brain));
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/remember")
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {key}"))
                    .header("x-kurultai-agent-id", "forged")
                    .body(Body::from(
                        r#"{"title":"Prov bind","summary":"KNOWN_REMEMBER_AGENT_BIND xyz","tags":["security"]}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "remember should accept agent bearer"
        );
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let atom_id = v["atom_id"].as_str().unwrap();
        let atom = brain.store().get(atom_id).await.unwrap().unwrap();
        assert_eq!(
            atom.provenance.agent_id.as_deref(),
            Some("real-agent"),
            "forged x-kurultai-agent-id must not override registered bearer"
        );
    }

    #[tokio::test]
    async fn classifier_proposal_needs_a_human_and_shows_relations() {
        let brain = Arc::new(test_brain());
        seed_atom(&brain, "auto-atom").await;
        let atom = brain.store().get("auto-atom").await.unwrap().unwrap();
        let queued = crate::ontology::classify::propose_classes(
            brain.store().as_ref(),
            &crate::types::OntologyConfig::default(),
            None,
            crate::ontology::classify::candidates(&[&atom]),
        )
        .await
        .unwrap();
        assert_eq!(queued, 1);
        let proposal = brain
            .store()
            .list_ontology_proposals(Some("pending"), 10)
            .await
            .unwrap()
            .remove(0);
        assert_eq!(proposal.proposed_by, "auto-classify");
        let entity_id = proposal.payload["id"].as_str().unwrap().to_string();

        let (_agent_id, key) = brain.store().register_agent("proposer").await.unwrap();
        let app = proposal_app(Arc::clone(&brain));
        let decide = |auth: Option<String>| {
            let mut request = Request::builder()
                .method("POST")
                .uri(format!("/api/ontology/proposals/{}/decide", proposal.id))
                .header("content-type", "application/json");
            if let Some(key) = auth {
                request = request.header("authorization", format!("Bearer {key}"));
            }
            request.body(Body::from(r#"{"action":"approve"}"#)).unwrap()
        };
        let refused = app.clone().oneshot(decide(Some(key))).await.unwrap();
        assert!(refused.status().is_client_error(), "{}", refused.status());
        assert!(brain
            .store()
            .get_ontology_entity(&entity_id)
            .await
            .unwrap()
            .is_none());

        let approved = app.clone().oneshot(decide(None)).await.unwrap();
        assert_eq!(approved.status(), StatusCode::OK);

        let relations = |id: &str| {
            Request::builder()
                .uri(format!("/api/ontology/relations?id={id}"))
                .body(Body::empty())
                .unwrap()
        };
        let resp = app.clone().oneshot(relations(&entity_id)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["entity"]["atom_id"], "auto-atom");
        assert_eq!(v["relations"][0]["rel"], "instance_of");
        assert_eq!(v["relations"][0]["outgoing"], true);
        assert_eq!(v["relations"][0]["entity"]["id"], "class:note");

        let back = app.clone().oneshot(relations("class:note")).await.unwrap();
        let bytes = axum::body::to_bytes(back.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(v["relations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["outgoing"] == false && r["entity"]["id"] == entity_id.as_str()));

        let missing = app.oneshot(relations("ent:nope")).await.unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn ontology_propose_requires_agent_bearer() {
        let brain = Arc::new(test_brain());
        let app = proposal_app(brain);
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/ontology/proposals")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"kind":"promote_atom","payload":{"atom_id":"x","class_id":"class:note"}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn ontology_proposal_submit_decide_roundtrip() {
        let brain = Arc::new(test_brain());
        seed_atom(&brain, "http-atom").await;
        let (_agent_id, key) = brain.store().register_agent("proposer").await.unwrap();
        let app = proposal_app(Arc::clone(&brain));

        // Agent submits a draft.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/ontology/proposals")
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {key}"))
                    .body(Body::from(
                        r#"{"kind":"promote_atom","payload":{"atom_id":"http-atom","class_id":"class:note"},"reason":"looks like a note"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let pid = v["proposal"]["id"].as_str().unwrap().to_string();
        assert_eq!(v["proposal"]["status"], "pending");
        assert_eq!(v["proposal"]["proposed_by"], "proposer");
        // Draft only — nothing mutated.
        assert!(brain
            .store()
            .get_ontology_entity("ent:http-atom")
            .await
            .unwrap()
            .is_none());

        // Queue lists it as pending.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/ontology/proposals?status=pending")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let proposals = v["proposals"].as_array().unwrap();
        assert!(proposals.iter().any(|p| p["id"] == pid));

        // An agent bearer may NOT decide — humans only.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/ontology/proposals/{pid}/decide"))
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {key}"))
                    .body(Body::from(r#"{"action":"approve"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        assert!(brain
            .store()
            .get_ontology_entity("ent:http-atom")
            .await
            .unwrap()
            .is_none());

        // Human (solo path, no agent key) approves — mutation applies.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/ontology/proposals/{pid}/decide"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"action":"approve"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let entity = brain
            .store()
            .get_ontology_entity("ent:http-atom")
            .await
            .unwrap()
            .expect("approved proposal applied");
        assert_eq!(entity.atom_id.as_deref(), Some("http-atom"));

        // Double-decide → 409.
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/ontology/proposals/{pid}/decide"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"action":"reject"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn ontology_proposal_reject_mutates_nothing() {
        let brain = Arc::new(test_brain());
        seed_atom(&brain, "rej-atom").await;
        let (_id, key) = brain.store().register_agent("proposer2").await.unwrap();
        let app = proposal_app(Arc::clone(&brain));

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/ontology/proposals")
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {key}"))
                    .body(Body::from(
                        r#"{"kind":"promote_atom","payload":{"atom_id":"rej-atom","class_id":"class:decision"}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let pid = v["proposal"]["id"].as_str().unwrap().to_string();

        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/ontology/proposals/{pid}/decide"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"action":"reject"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["proposal"]["status"], "rejected");
        assert!(brain
            .store()
            .get_ontology_entity("ent:rej-atom")
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn ontology_decide_bulk_refuses_agent_bearer() {
        let brain = Arc::new(test_brain());
        seed_atom(&brain, "bulk-agent-atom").await;
        let (_id, key) = brain.store().register_agent("bulk-proposer").await.unwrap();
        let app = proposal_app(Arc::clone(&brain));

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/ontology/proposals")
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {key}"))
                    .body(Body::from(
                        r#"{"kind":"promote_atom","payload":{"atom_id":"bulk-agent-atom","class_id":"class:note"}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let pid = v["proposal"]["id"].as_str().unwrap().to_string();

        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/ontology/proposals/decide-bulk")
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {key}"))
                    .body(Body::from(format!(
                        r#"{{"action":"approve","ids":["{pid}"]}}"#
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn ontology_decide_bulk_human_approve_reports_counts() {
        let brain = Arc::new(test_brain());
        seed_atom(&brain, "bulk-h-1").await;
        seed_atom(&brain, "bulk-h-2").await;
        let (_id, key) = brain.store().register_agent("bulk-human").await.unwrap();
        let app = proposal_app(Arc::clone(&brain));
        let mut ids = Vec::new();
        for atom in ["bulk-h-1", "bulk-h-2"] {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/ontology/proposals")
                        .header("content-type", "application/json")
                        .header("authorization", format!("Bearer {key}"))
                        .body(Body::from(format!(
                            r#"{{"kind":"promote_atom","payload":{{"atom_id":"{atom}","class_id":"class:note"}}}}"#,
                        )))
                        .unwrap(),
                )
                .await
                .unwrap();
            let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
                .await
                .unwrap();
            let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            ids.push(v["proposal"]["id"].as_str().unwrap().to_string());
        }

        let body = serde_json::json!({ "action": "approve", "ids": ids });
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/ontology/proposals/decide-bulk")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["approved"], 2);
        assert_eq!(v["failed"], 0);
        assert!(brain
            .store()
            .get_ontology_entity("ent:bulk-h-1")
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn ontology_decide_bulk_partial_failure_in_results() {
        let brain = Arc::new(test_brain());
        seed_atom(&brain, "bulk-partial").await;
        let (_id, key) = brain.store().register_agent("bulk-partial").await.unwrap();
        let app = proposal_app(Arc::clone(&brain));

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/ontology/proposals")
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {key}"))
                    .body(Body::from(
                        r#"{"kind":"promote_atom","payload":{"atom_id":"bulk-partial","class_id":"class:note"}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let ok_id = v["proposal"]["id"].as_str().unwrap().to_string();

        let body = serde_json::json!({
            "action": "approve",
            "ids": [ok_id.clone(), "prop:missing"]
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/ontology/proposals/decide-bulk")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["approved"], 1);
        assert_eq!(v["failed"], 1);
        let results = v["results"].as_array().unwrap();
        assert_eq!(results.len(), 2);
    }

    async fn seed_proposal(brain: &BrainService, id: &str, by: &str, at: &str) {
        brain
            .store()
            .insert_ontology_proposal(&crate::types::OntologyProposal {
                id: id.into(),
                kind: crate::ontology::PROPOSAL_PROMOTE_ATOM.into(),
                payload: serde_json::json!({"atom_id": id, "class_id": "class:note"}),
                status: crate::ontology::PROPOSAL_PENDING.into(),
                proposed_by: by.into(),
                reason: None,
                created_at: at.into(),
                decided_by: None,
                decided_at: None,
                proposer_provenance: Default::default(),
            })
            .await
            .unwrap();
    }

    async fn call_json(
        app: Router,
        method: &str,
        uri: &str,
        body: &str,
    ) -> (StatusCode, serde_json::Value) {
        let resp = app
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    async fn pending_count(brain: &BrainService) -> usize {
        brain
            .store()
            .list_ontology_proposals(Some("pending"), 10_000)
            .await
            .unwrap()
            .len()
    }

    const BULK_URI: &str = "/api/ontology/proposals/decide-bulk";

    #[tokio::test]
    async fn ontology_decide_bulk_refuses_unconstrained_requests() {
        let brain = Arc::new(test_brain());
        seed_proposal(&brain, "prop:u1", "agent:a", "2026-01-01 00:00:00").await;
        for body in [
            r#"{"action":"reject"}"#,
            r#"{"action":"reject","ids":[]}"#,
            r#"{"action":"reject","filter":{}}"#,
            r#"{"action":"reject","filter":{"proposer":"  ","kind":""}}"#,
            r#"{"action":"reject","filter":{"proposed_by":"nobody"}}"#,
            r#"{"action":"reject","filter":{"proposer_name":"x","kind":""}}"#,
            r#"{"action":"reject","filters":{"proposer":"a"}}"#,
        ] {
            let (status, v) =
                call_json(proposal_app(Arc::clone(&brain)), "POST", BULK_URI, body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body} -> {v}");
            assert_eq!(pending_count(&brain).await, 1, "{body}");
        }
    }

    #[tokio::test]
    async fn ontology_decide_bulk_caps_ids() {
        let brain = Arc::new(test_brain());
        seed_proposal(&brain, "prop:cap", "agent:a", "2026-01-01 00:00:00").await;
        let mut ids = vec!["prop:cap".to_string()];
        ids.extend((0..500).map(|i| format!("prop:x{i}")));
        let body = serde_json::json!({"action": "reject", "ids": ids}).to_string();
        let (status, v) =
            call_json(proposal_app(Arc::clone(&brain)), "POST", BULK_URI, &body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
        assert_eq!(pending_count(&brain).await, 1);
    }

    #[tokio::test]
    async fn ontology_proposal_list_filters_before_limit() {
        let brain = Arc::new(test_brain());
        seed_proposal(&brain, "prop:old", "agent:rare", "2026-01-01 00:00:00").await;
        for i in 0..3 {
            let id = format!("prop:new{i}");
            seed_proposal(&brain, &id, "agent:common", "2026-02-01 00:00:00").await;
        }
        let (status, v) = call_json(
            proposal_app(Arc::clone(&brain)),
            "GET",
            "/api/ontology/proposals?status=pending&proposer=rare&limit=2",
            "",
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(v["proposals"].as_array().unwrap().len(), 1, "{v}");
    }

    #[tokio::test]
    async fn ontology_decide_bulk_filter_reports_truncation() {
        let brain = Arc::new(test_brain());
        seed_proposal(&brain, "prop:old", "agent:rare", "2026-01-01 00:00:00").await;
        for i in 0..501 {
            let id = format!("prop:c{i:03}");
            seed_proposal(&brain, &id, "agent:common", "2026-02-01 00:00:00").await;
        }
        let run = |filter: &str| {
            let body = format!(r#"{{"action":"reject","filter":{{"proposer":"{filter}"}}}}"#);
            let app = proposal_app(Arc::clone(&brain));
            async move { call_json(app, "POST", BULK_URI, &body).await }
        };
        let (status, v) = run("rare").await;
        assert_eq!(status, StatusCode::OK, "{v}");
        assert_eq!(v["rejected"], 1);
        assert_eq!(v["truncated"], false);
        let (status, v) = run("common").await;
        assert_eq!(status, StatusCode::OK, "{v}");
        assert_eq!(v["rejected"], 500);
        assert_eq!(v["truncated"], true);
        assert_eq!(pending_count(&brain).await, 1);
    }

    #[tokio::test]
    async fn api_activity_empty_then_after_search() {
        let brain = Arc::new(test_brain());
        let app = router(AppState {
            brain: Arc::clone(&brain),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: HubGate::default(),
        });
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/activity?since=0")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["next_seq"], 0);
        assert_eq!(v["events"].as_array().unwrap().len(), 0);

        let _ = brain.search("anything", 3).await;

        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/activity?since=0")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(v["next_seq"].as_u64().unwrap() >= 1);
        assert_eq!(v["events"][0]["tool"], "search");
        assert_eq!(v["events"][0]["query"], "anything");
    }

    #[tokio::test]
    async fn ask_empty_store_json() {
        let app = router(AppState {
            brain: Arc::new(test_brain()),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: HubGate::default(),
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/ask")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"question":"anything?"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let answer: Answer = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(answer.confidence, 0.0);
        assert!(answer.citations.is_empty());
    }

    /// `web: true` must degrade to a local answer when the daemon has no web
    /// searcher configured — the flag is opt-in, never an error.
    #[tokio::test]
    async fn ask_web_flag_degrades_to_local_answer() {
        let app = router(AppState {
            brain: Arc::new(test_brain()),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: HubGate::default(),
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/ask")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"question":"anything?","web":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let answer: Answer = serde_json::from_slice(&bytes).unwrap();
        assert!(answer.citations.iter().all(|c| c.source != "web"));
    }

    async fn fixture_brain_app() -> (Router, tempfile::TempDir) {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault");
        let db_dir = tempfile::tempdir().unwrap();
        let store = Arc::new(SqliteVecStore::open(db_dir.path().join("store.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let pipeline =
            IndexPipeline::new(Arc::clone(&store) as Arc<dyn Store>, Arc::clone(&embedder));

        let mut connector = MarkdownConnector::new();
        let mut extra = HashMap::new();
        extra.insert("root_path".into(), fixture.to_string_lossy().into_owned());
        let source_name = format!(
            "notes-http-{}",
            HTTP_FIXTURE_SEQ.fetch_add(1, Ordering::Relaxed)
        );
        connector
            .init(&SourceConfig {
                name: source_name.clone(),
                kind: SourceKind::Markdown,
                enabled: true,
                poll_interval_secs: 60,
                extra,
            })
            .await
            .unwrap();
        pipeline
            .index_connector(&source_name, &connector, true)
            .await
            .unwrap();

        let brain = BrainService::new(
            store,
            embedder,
            Arc::new(NullReranker::new()),
            Arc::new(ExtractiveSynthesizer::new()),
        );
        let app = router(AppState {
            brain: Arc::new(brain),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: HubGate::default(),
        });
        (app, db_dir)
    }

    #[tokio::test]
    async fn fixture_vault_search_ask_who_knows() {
        let (app, _db_dir) = fixture_brain_app().await;

        // POST /search
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/search")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"query":"KNOWN_PHRASE_KURULTAI_42","limit":5}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let results: Vec<SearchResult> = serde_json::from_slice(&bytes).unwrap();
        assert!(!results.is_empty());

        // GET /search
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/search?q=KNOWN_PHRASE_KURULTAI_42&limit=5")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let results: Vec<SearchResult> = serde_json::from_slice(&bytes).unwrap();
        assert!(!results.is_empty());

        // POST /ask
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/ask")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"question":"what is KNOWN_PHRASE_KURULTAI_42"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let answer: Answer = serde_json::from_slice(&bytes).unwrap();
        assert!(answer.confidence > 0.0);
        assert!(!answer.citations.is_empty());

        // GET /ask
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/ask?question=what%20is%20KNOWN_PHRASE_KURULTAI_42")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let answer: Answer = serde_json::from_slice(&bytes).unwrap();
        assert!(answer.confidence > 0.0);
        assert!(!answer.citations.is_empty());

        // POST /who_knows
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/who_knows")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"topic":"KNOWN_PHRASE_KURULTAI_42","limit":10}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let entries: Vec<WhoKnowsEntry> = serde_json::from_slice(&bytes).unwrap();
        assert!(!entries.is_empty());
    }

    #[tokio::test]
    async fn api_db_table_browse_and_rejects_unknown() {
        let (app, _db_dir) = fixture_brain_app().await;

        // atoms: happy path — 200 + row shape
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/db/atoms?limit=5")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["ok"], true);
        assert_eq!(body["table"], "atoms");
        let rows = body["rows"].as_array().unwrap();
        assert!(!rows.is_empty());
        assert!(rows[0].get("id").is_some() && rows[0].get("title").is_some());

        // atoms: filter + sort params are accepted
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/db/atoms?sort=title&dir=asc&q=test&limit=10")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        // links: derived shared-tag view — 200
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/db/links?limit=5")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        // unknown table → 400, no SQL error leakage shape
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/db/nope")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(body["error"].as_str().unwrap().contains("unknown db table"));
    }

    fn browse_atom(
        id: &str,
        source: &str,
        indexed_days: i64,
        accessed_days: i64,
    ) -> crate::types::KnowledgeAtom {
        let now = chrono::Utc::now();
        crate::types::KnowledgeAtom {
            id: id.into(),
            source: source.into(),
            source_id: format!("{id}.md"),
            title: format!("title {id}"),
            content: format!("content {id}"),
            source_updated_at: now,
            indexed_at: now - chrono::Duration::days(indexed_days),
            last_accessed_at: now - chrono::Duration::days(accessed_days),
            ..Default::default()
        }
    }

    async fn browse_app(
        atoms: &[crate::types::KnowledgeAtom],
        policy: crate::memory::TierPolicy,
    ) -> (Router, Arc<BrainService>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
        store.upsert_batch(atoms).await.unwrap();
        let brain = Arc::new(
            BrainService::new(
                store,
                Arc::new(NullEmbedder::new(4)),
                Arc::new(NullReranker::new()),
                Arc::new(ExtractiveSynthesizer::new()),
            )
            .with_tier_policy(policy),
        );
        let app = router(app_state(
            Arc::clone(&brain),
            Arc::new(crate::daemon::DaemonStatus::default()),
            MetricsRegistry::shared(),
            HubGate::default(),
        ));
        (app, brain, dir)
    }

    async fn browse_json(app: &Router, uri: &str) -> serde_json::Value {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{uri}");
        let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn row_ids(body: &serde_json::Value) -> Vec<String> {
        body["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_string())
            .collect()
    }

    #[tokio::test]
    async fn api_db_atoms_pages_with_total_and_filters_source() {
        let atoms: Vec<_> = (0..120)
            .map(|i| {
                let source = if i < 30 { "repos" } else { "notes" };
                browse_atom(&format!("a{i:03}"), source, 1, 1)
            })
            .collect();
        let (app, _, _dir) = browse_app(&atoms, Default::default()).await;

        let body = browse_json(&app, "/api/db/atoms?limit=50&offset=50").await;
        assert_eq!(body["rows"].as_array().unwrap().len(), 50);
        assert_eq!(body["count"], 50);
        assert_eq!(body["total"], 120);
        assert_eq!(body["sources"], serde_json::json!(["notes", "repos"]));

        let body = browse_json(&app, "/api/db/atoms?source=repos&limit=10").await;
        assert_eq!(body["total"], 30);
        assert_eq!(body["rows"].as_array().unwrap().len(), 10);
        assert!(body["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["source"] == "repos"));
        assert_eq!(body["sources"], serde_json::json!(["notes", "repos"]));

        // Equal sort keys must not repeat or drop rows across pages.
        let mut seen = std::collections::HashSet::new();
        for offset in (0..120).step_by(50) {
            let uri = format!("/api/db/atoms?sort=source&limit=50&offset={offset}");
            seen.extend(row_ids(&browse_json(&app, &uri).await));
        }
        assert_eq!(seen.len(), 120);

        let body = browse_json(&app, "/api/db/atoms?source=none").await;
        assert_eq!(body["total"], 0);
        assert!(body["rows"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn api_db_atoms_memory_tier_matches_count_by_tier() {
        let atoms = vec![
            browse_atom("accessed", "notes", 400, 1),
            browse_atom("fresh", "notes", 1, 400),
            browse_atom("warm", "notes", 30, 30),
            browse_atom("cold", "notes", 400, 400),
            browse_atom("capped", "pond", 1, 1),
        ];
        let policy = crate::memory::TierPolicy {
            rules: vec![crate::memory::TierRule {
                source: Some("pond".into()),
                tag: None,
                trust_lane: None,
                cap: crate::memory::MemoryTier::Cold,
            }],
            ..Default::default()
        };
        let (app, brain, _dir) = browse_app(&atoms, policy).await;
        let (hot, warm, cold) = brain.tier_counts().await.unwrap();
        assert_eq!((hot, warm, cold), (2, 1, 2));

        for (tier, expected) in [("hot", hot), ("warm", warm), ("cold", cold)] {
            let body = browse_json(&app, &format!("/api/db/atoms?tier={tier}")).await;
            assert_eq!(body["total"], expected, "{tier}");
            assert_eq!(body["rows"].as_array().unwrap().len() as u64, expected);
            assert!(body["rows"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["memory_tier"] == tier));
        }

        let body = browse_json(
            &app,
            "/api/db/atoms?tier=hot&sort=id&dir=asc&limit=1&offset=1",
        )
        .await;
        assert_eq!(row_ids(&body), ["fresh"]);
        assert_eq!(body["total"], 2);
        assert!(body["rows"][0]["corpus_tier"].is_string());

        let body = browse_json(&app, "/api/db/atoms?tier=hot&source=pond").await;
        assert_eq!(body["total"], 0);
    }

    #[tokio::test]
    async fn api_atoms_rows_carry_memory_tier() {
        let atoms = [
            browse_atom("hot", "notes", 1, 1),
            browse_atom("cold", "notes", 400, 400),
        ];
        let (app, _, _dir) = browse_app(&atoms, Default::default()).await;

        let body = browse_json(&app, "/api/atoms?limit=10").await;
        let rows = body.as_array().unwrap();
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert_eq!(row["memory_tier"], row["atom"]["id"], "{row}");
            assert_eq!(row["matched_by"], serde_json::json!(["list"]));
        }
    }

    #[tokio::test]
    async fn api_db_atoms_quarantine_row_carries_reason_and_links_have_total() {
        let mut bad = browse_atom("bad", "notes", 1, 1);
        bad.trust_lane = crate::types::TrustLane::Quarantine;
        bad.quarantine_reason = Some("duplicate".into());
        let mut a = browse_atom("a", "notes", 1, 1);
        let mut b = browse_atom("b", "notes", 1, 1);
        let mut c = browse_atom("c", "notes", 1, 1);
        for atom in [&mut a, &mut b, &mut c] {
            atom.tags = vec!["shared".into()];
        }
        let (app, _, _dir) = browse_app(&[bad, a, b, c], Default::default()).await;

        let body = browse_json(&app, "/api/db/atoms?lane=quarantine").await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["rows"][0]["quarantine_reason"], "duplicate");

        let body = browse_json(&app, "/api/db/links?limit=2").await;
        assert_eq!(body["total"], 3);
        assert_eq!(body["rows"].as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn new_reads_answer_501_on_a_store_without_them() {
        let brain = BrainService::new(
            Arc::new(FailCountStore),
            Arc::new(NullEmbedder::new(4)),
            Arc::new(NullReranker::new()),
            Arc::new(ExtractiveSynthesizer::new()),
        );
        let app = router(app_state(
            Arc::new(brain),
            Arc::new(crate::daemon::DaemonStatus::default()),
            MetricsRegistry::shared(),
            HubGate::default(),
        ));
        for uri in [
            "/api/db/atoms",
            "/api/repos",
            "/api/repos/tree?repo=o/r",
            "/api/repos/file?path=o/r/a",
            "/api/agents",
        ] {
            let mut req = Request::builder().uri(uri).body(Body::empty()).unwrap();
            let addr: std::net::SocketAddr = "127.0.0.1:41234".parse().unwrap();
            req.extensions_mut()
                .insert(axum::extract::ConnectInfo(addr));
            let resp = app.clone().oneshot(req).await.unwrap();
            assert_eq!(resp.status(), StatusCode::NOT_IMPLEMENTED, "{uri}");
        }
    }

    #[tokio::test]
    async fn api_atoms_lists_and_limits_atoms() {
        let (app, _db_dir) = fixture_brain_app().await;

        // No limit: returns all fixture atoms with expected shape
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/atoms")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let results: Vec<SearchResult> = serde_json::from_slice(&bytes).unwrap();
        assert!(!results.is_empty());
        assert_eq!(results[0].rank, 0);
        assert!(results[0].matched_by.iter().any(|m| m == "list"));

        // Limit respected
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/atoms?limit=1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let results: Vec<SearchResult> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].rank, 0);

        // Invalid limit falls back to default (fixture has fewer than 500 atoms)
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/atoms?limit=bad")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let results: Vec<SearchResult> = serde_json::from_slice(&bytes).unwrap();
        assert!(!results.is_empty());

        // Invalid / symbolic limits fall back to the full-atom ceiling (500),
        // not a bulk dump — max-mode clients must use /api/graph instead.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/atoms?limit=max")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let max_results: Vec<SearchResult> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(max_results.len(), results.len());
    }

    #[test]
    fn parse_graph_limit_max_uses_ceiling() {
        assert_eq!(parse_graph_limit(Some("max")), 20_000);
        assert_eq!(parse_graph_limit(Some("all")), 20_000);
        assert_eq!(parse_graph_limit(None), 20_000);
        assert_eq!(parse_graph_limit(Some("2500")), 2500);
        assert_eq!(parse_graph_limit(Some("999999")), 50_000);
        assert_eq!(parse_atoms_limit(Some("max")), 500);
        assert_eq!(parse_atoms_limit(Some("100000")), ATOMS_LIST_CEILING);
        assert_eq!(parse_atoms_limit(Some("1000")), 1000);
        assert_eq!(parse_atoms_limit(Some("12")), 12);
    }

    #[tokio::test]
    async fn api_atoms_refreshes_client_activity() {
        let status = Arc::new(crate::daemon::DaemonStatus::default());
        assert_eq!(
            status
                .last_client_activity_unix
                .load(std::sync::atomic::Ordering::Relaxed),
            0
        );
        let app = router(AppState {
            brain: Arc::new(test_brain()),
            status: Arc::clone(&status),
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: HubGate::default(),
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/atoms")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(
            status
                .last_client_activity_unix
                .load(std::sync::atomic::Ordering::Relaxed)
                > 0
        );
    }

    /// Store stub: `count` always fails (the `/api/status` failure path) and it
    /// keeps the trait's agent methods, like a store with no agent registry.
    pub(super) struct FailCountStore;

    #[async_trait::async_trait]
    impl Store for FailCountStore {
        async fn upsert(&self, _atom: &crate::types::KnowledgeAtom) -> crate::Result<()> {
            Ok(())
        }
        async fn upsert_batch(&self, _atoms: &[crate::types::KnowledgeAtom]) -> crate::Result<()> {
            Ok(())
        }
        async fn vector_search(
            &self,
            _query_embed: &[f32],
            _limit: usize,
            _filter: crate::store::SearchFilter,
        ) -> crate::Result<Vec<(crate::types::KnowledgeAtom, f64)>> {
            Ok(vec![])
        }
        async fn fts_search(
            &self,
            _query: &str,
            _limit: usize,
            _filter: crate::store::SearchFilter,
        ) -> crate::Result<Vec<(crate::types::KnowledgeAtom, f64)>> {
            Ok(vec![])
        }
        async fn fts_search_ids(
            &self,
            _query: &str,
            _limit: usize,
            _filter: crate::store::SearchFilter,
        ) -> crate::Result<Vec<(String, f64)>> {
            Ok(vec![])
        }
        async fn vector_search_ids(
            &self,
            _query_embed: &[f32],
            _limit: usize,
            _filter: crate::store::SearchFilter,
        ) -> crate::Result<Vec<(String, f64)>> {
            Ok(vec![])
        }
        async fn get_many(
            &self,
            _ids: &[String],
        ) -> crate::Result<Vec<crate::types::KnowledgeAtom>> {
            Ok(vec![])
        }
        async fn get(&self, _id: &str) -> crate::Result<Option<crate::types::KnowledgeAtom>> {
            Ok(None)
        }
        async fn delete_atom(&self, _id: &str) -> crate::Result<()> {
            Ok(())
        }
        async fn apply_auto_merge(
            &self,
            _survivor: &crate::types::KnowledgeAtom,
            _loser_id: &str,
            _audit_detail: &serde_json::Value,
        ) -> crate::Result<()> {
            Ok(())
        }
        async fn delete_source(&self, _source: &str) -> crate::Result<()> {
            Ok(())
        }
        async fn count(&self) -> crate::Result<u64> {
            Err(crate::KurultaiError::Store("count failed".into()))
        }
        async fn count_by_lane(&self, _lane: crate::types::TrustLane) -> crate::Result<u64> {
            Ok(0)
        }
        async fn list_atoms(
            &self,
            _limit: usize,
            _filter: crate::store::SearchFilter,
        ) -> crate::Result<Vec<crate::types::KnowledgeAtom>> {
            Ok(vec![])
        }
        async fn list_atoms_visible(
            &self,
            _limit: usize,
            _filter: crate::store::SearchFilter,
        ) -> crate::Result<Vec<crate::types::KnowledgeAtom>> {
            Ok(vec![])
        }
        async fn get_by_source_id(
            &self,
            _source: &str,
            _source_id: &str,
        ) -> crate::Result<Option<crate::types::KnowledgeAtom>> {
            Ok(None)
        }
        async fn get_by_chunk_meta(
            &self,
            _source: &str,
            _rel_path: &str,
            _chunk_index: u32,
        ) -> crate::Result<Option<crate::types::KnowledgeAtom>> {
            Ok(None)
        }
        async fn get_chunk_neighbors(
            &self,
            _requests: &[crate::store::ChunkNeighborRequest],
            _filter: &crate::store::SearchFilter,
        ) -> crate::Result<
            std::collections::HashMap<
                (String, crate::store::ChunkNeighborDirection),
                crate::types::KnowledgeAtom,
            >,
        > {
            Ok(std::collections::HashMap::new())
        }
        async fn has_fresh_embedding(
            &self,
            _id: &str,
            _content_hash: &str,
            _input_hash: &str,
        ) -> crate::Result<bool> {
            Ok(false)
        }
        async fn find_trusted_by_content_hash(
            &self,
            _content_hash: &str,
        ) -> crate::Result<Option<String>> {
            Ok(None)
        }
        async fn set_trust_lane(
            &self,
            _id: &str,
            _lane: crate::types::TrustLane,
            _quarantine_reason: Option<&str>,
        ) -> crate::Result<()> {
            Ok(())
        }
        async fn insert_quality_audit(
            &self,
            _action: &str,
            _atom_id: &str,
            _actor: &str,
            _detail: &serde_json::Value,
        ) -> crate::Result<()> {
            Ok(())
        }
        async fn insert_merge_candidate(
            &self,
            _atom_a: &str,
            _atom_b: &str,
            _reason: &str,
        ) -> crate::Result<bool> {
            Ok(false)
        }
        async fn count_merge_candidates_pending(&self) -> crate::Result<u64> {
            Ok(0)
        }
        async fn list_near_dupe_candidates(
            &self,
            _limit: usize,
        ) -> crate::Result<Vec<crate::types::KnowledgeAtom>> {
            Ok(vec![])
        }
        async fn touch_access(&self, _id: &str) -> crate::Result<()> {
            Ok(())
        }
        async fn count_by_tier(
            &self,
            _policy: crate::memory::TierPolicy,
        ) -> crate::Result<(u64, u64, u64)> {
            Ok((0, 0, 0))
        }
        async fn list_graph_nodes(
            &self,
            _tier: Option<crate::memory::MemoryTier>,
            _limit: usize,
            _filter: crate::store::SearchFilter,
            _policy: crate::memory::TierPolicy,
        ) -> crate::Result<Vec<crate::memory::GraphNode>> {
            Ok(vec![])
        }
        async fn record_ingestion_start(
            &self,
            _batch_id: &str,
            _source: &str,
            _file_path: &str,
        ) -> crate::Result<i64> {
            Ok(0)
        }
        async fn record_ingestion_finish(
            &self,
            _job_id: i64,
            _atoms_count: Option<i64>,
            _error_message: Option<&str>,
        ) -> crate::Result<()> {
            Ok(())
        }
        async fn list_pending_ingestion_jobs(
            &self,
        ) -> crate::Result<Vec<crate::store::IngestionJob>> {
            Ok(vec![])
        }
        async fn find_atoms_by_source_id_patterns(
            &self,
            _patterns: &[&str],
        ) -> crate::Result<Vec<crate::types::KnowledgeAtom>> {
            Ok(vec![])
        }
        async fn upsert_ontology_entity(
            &self,
            _e: &crate::types::OntologyEntity,
        ) -> crate::Result<()> {
            Ok(())
        }
        async fn get_ontology_entity(
            &self,
            _id: &str,
        ) -> crate::Result<Option<crate::types::OntologyEntity>> {
            Ok(None)
        }
        async fn list_ontology_entities(
            &self,
            _limit: usize,
        ) -> crate::Result<Vec<crate::types::OntologyEntity>> {
            Ok(vec![])
        }
        async fn list_ontology_entities_by_kind(
            &self,
            _kind: &str,
            _limit: usize,
        ) -> crate::Result<Vec<crate::types::OntologyEntity>> {
            Ok(vec![])
        }
        async fn ontology_instance_of_counts(
            &self,
        ) -> crate::Result<std::collections::BTreeMap<String, usize>> {
            Ok(std::collections::BTreeMap::new())
        }
        async fn list_ontology_instances_of_class(
            &self,
            _class_id: &str,
            _limit: usize,
        ) -> crate::Result<Vec<crate::types::OntologyEntity>> {
            Ok(vec![])
        }
        async fn upsert_ontology_link(&self, _l: &crate::types::OntologyLink) -> crate::Result<()> {
            Ok(())
        }
        async fn list_ontology_links(
            &self,
            _endpoint: Option<&str>,
        ) -> crate::Result<Vec<crate::types::OntologyLink>> {
            Ok(vec![])
        }
        async fn delete_ontology_entity(&self, _id: &str) -> crate::Result<()> {
            Ok(())
        }
        async fn delete_ontology_link(&self, _id: &str) -> crate::Result<()> {
            Ok(())
        }
        async fn insert_ontology_proposal(
            &self,
            _p: &crate::types::OntologyProposal,
        ) -> crate::Result<()> {
            Ok(())
        }
        async fn get_ontology_proposal(
            &self,
            _id: &str,
        ) -> crate::Result<Option<crate::types::OntologyProposal>> {
            Ok(None)
        }
        async fn list_ontology_proposals(
            &self,
            _status: Option<&str>,
            _limit: usize,
        ) -> crate::Result<Vec<crate::types::OntologyProposal>> {
            Ok(vec![])
        }
        async fn has_pending_link_proposal(
            &self,
            _from_id: &str,
            _rel: &str,
            _to_id: &str,
        ) -> crate::Result<bool> {
            Ok(false)
        }

        async fn decide_ontology_proposal(
            &self,
            _id: &str,
            _status: &str,
            _decided_by: &str,
            _decided_at: &str,
        ) -> crate::Result<crate::types::OntologyProposal> {
            Err(crate::error::KurultaiError::Store(
                "proposal not found".into(),
            ))
        }
    }

    #[tokio::test]
    async fn api_status_shows_reconcile_only_to_callers_who_may_write() {
        let status = Arc::new(crate::daemon::DaemonStatus::default());
        *status.reconcile_modes.lock().unwrap() =
            vec![("notes".into(), crate::pipeline::ReconcileMode::Report)];
        let brain = test_brain();
        let recorded = r#"{"mode":"report","at":"2026-01-01T00:00:00Z",
            "blocked":"RootChanged { seen: \"/srv/secret-root\" }","refused":true,
            "documents":4,"absent_documents":3,"marked":0,"purged":0,
            "held":{"documents":4,"paths":["private-name.md"]},"error":"at /srv/secret-root"}"#;
        brain
            .store()
            .record_reconcile_status("notes", recorded)
            .await
            .unwrap();
        let app = router(AppState {
            brain: Arc::new(brain),
            status,
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: HubGate::default(),
        })
        .layer(axum::Extension(auth::WriteAuthConfig {
            mode: crate::write_policy::WriteMode::SharedClosed,
            admin_token: Some("owner-token".into()),
            admin_emails: Vec::new(),
            public_url: None,
        }));
        for (token, shown) in [(None, false), (Some("owner-token"), true)] {
            let mut request = Request::builder().uri("/api/status");
            if let Some(token) = token {
                request = request.header("authorization", format!("Bearer {token}"));
            }
            let resp = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
                .await
                .unwrap();
            let body = String::from_utf8(bytes.to_vec()).unwrap();
            let v: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(v.get("reconcile").is_some(), shown, "{body}");
            assert!(!body.contains("secret-root"), "{body}");
            assert!(!body.contains("private-name"), "{body}");
            if shown {
                let last = &v["reconcile"][0]["last"];
                assert_eq!(last["blocked"], "RootChanged");
                assert_eq!(last["held_documents"], 1);
                assert_eq!(last["failed"], true);
            }
        }
    }

    #[tokio::test]
    async fn api_status_ok_includes_scheduler() {
        let status = Arc::new(crate::daemon::DaemonStatus::default());
        let app = router(AppState {
            brain: Arc::new(test_brain()),
            status: Arc::clone(&status),
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: HubGate::default(),
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let cache = resp
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert_eq!(cache, "no-store");
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
        assert!(v["atoms"].is_number());
        assert!(v["memory"]["hot"].is_number());
        assert!(v["memory"]["warm"].is_number());
        assert!(v["memory"]["cold"].is_number());
        assert!(v["scheduler"]["last_client_activity_unix"].is_number());
        let rid = v["request_id"].as_str().unwrap_or("");
        assert!(
            !rid.is_empty(),
            "success request_id must be present and non-empty"
        );
    }

    #[tokio::test]
    async fn api_status_store_failure_is_503() {
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let synth: Arc<dyn Synthesizer> = Arc::new(ExtractiveSynthesizer::new());
        let brain = BrainService::new(
            Arc::new(FailCountStore),
            embedder,
            Arc::new(NullReranker::new()),
            synth,
        );
        let app = router(AppState {
            brain: Arc::new(brain),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: HubGate::default(),
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["atoms"].is_null());
        assert!(v["error"].as_str().unwrap_or("").contains("count failed"));
        let rid = v["request_id"].as_str().unwrap_or("");
        assert!(
            !rid.is_empty(),
            "error request_id must be present and non-empty"
        );
    }

    #[tokio::test]
    async fn search_and_ask_refresh_client_activity() {
        let status = Arc::new(crate::daemon::DaemonStatus::default());
        assert_eq!(
            status
                .last_client_activity_unix
                .load(std::sync::atomic::Ordering::Relaxed),
            0
        );
        let app = router(AppState {
            brain: Arc::new(test_brain()),
            status: Arc::clone(&status),
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: HubGate::default(),
        });

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/search?q=hello&limit=1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let after_get = status
            .last_client_activity_unix
            .load(std::sync::atomic::Ordering::Relaxed);
        assert!(after_get > 0);

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/search")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"query":"hello","limit":1}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let after_post = status
            .last_client_activity_unix
            .load(std::sync::atomic::Ordering::Relaxed);
        assert!(after_post > 0);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/ask")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"question":"anything?"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(
            status
                .last_client_activity_unix
                .load(std::sync::atomic::Ordering::Relaxed)
                >= after_post
        );
    }

    #[tokio::test]
    async fn promote_gate_audit_and_quarantine_exclusion() {
        use crate::quality::gate::{apply_gate, GateOutcome};
        use crate::types::{KnowledgeAtom, TrustLane};
        use chrono::Utc;

        let dir = std::env::temp_dir().join(format!(
            "kurultai-http-lanes-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let sqlite = Arc::new(SqliteVecStore::open(dir.join("store.db"), 4).unwrap());
        let store: Arc<dyn Store> = Arc::clone(&sqlite) as Arc<dyn Store>;
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let synth: Arc<dyn Synthesizer> = Arc::new(ExtractiveSynthesizer::new());
        let brain = Arc::new(BrainService::new(
            Arc::clone(&store),
            embedder,
            Arc::new(NullReranker::new()),
            synth,
        ));

        let mut trusted = KnowledgeAtom {
            id: "http-t1".into(),
            source: "agent".into(),
            source_id: "/http-t1".into(),
            title: "Trusted Hit".into(),
            summary: "HTTPTRUSTTOKEN trusted summary".into(),
            content: "HTTPTRUSTTOKEN trusted content body".into(),
            tags: vec!["ops".into()],
            source_updated_at: Utc::now(),
            indexed_at: Utc::now(),
            metadata: HashMap::new(),
            ..Default::default()
        };
        apply_gate(&mut trusted, GateOutcome::Trusted);

        let mut quarantine = KnowledgeAtom {
            id: "http-q1".into(),
            source: "agent".into(),
            source_id: "/http-q1".into(),
            title: "Quarantine Hit".into(),
            summary: "HTTPTRUSTTOKEN quarantine summary".into(),
            content: "HTTPTRUSTTOKEN quarantine content body with enough operational detail for promote after tags".into(),
            tags: vec![],
            source_updated_at: Utc::now(),
            indexed_at: Utc::now(),
            metadata: HashMap::new(),
            ..Default::default()
        };
        apply_gate(
            &mut quarantine,
            GateOutcome::Quarantine {
                reason: "untagged".into(),
            },
        );

        store.upsert(&trusted).await.unwrap();
        store.upsert(&quarantine).await.unwrap();

        let app = router(AppState {
            brain: Arc::clone(&brain),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: HubGate::default(),
        });

        // Default list excludes quarantine.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/atoms")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let listed: Vec<SearchResult> = serde_json::from_slice(&bytes).unwrap();
        assert!(listed.iter().any(|r| r.atom.id == "http-t1"));
        assert!(!listed.iter().any(|r| r.atom.id == "http-q1"));

        // include_quarantine=true includes quarantine.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/atoms?include_quarantine=true")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let listed: Vec<SearchResult> = serde_json::from_slice(&bytes).unwrap();
        assert!(listed.iter().any(|r| r.atom.id == "http-q1"));

        // Default search excludes quarantine.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/search?q=HTTPTRUSTTOKEN&limit=10")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let hits: Vec<SearchResult> = serde_json::from_slice(&bytes).unwrap();
        assert!(hits.iter().any(|r| r.atom.id == "http-t1"));
        assert!(!hits.iter().any(|r| r.atom.id == "http-q1"));

        // include_quarantine on search.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/search?q=HTTPTRUSTTOKEN&limit=10&include_quarantine=true")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let hits: Vec<SearchResult> = serde_json::from_slice(&bytes).unwrap();
        assert!(hits.iter().any(|r| r.atom.id == "http-q1"));

        // Promote gate refuses untagged quarantine.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/promote")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"atom_id":"http-q1"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

        // Fix tags, then promote succeeds + audit row.
        quarantine.tags = vec!["ops".into()];
        store.upsert(&quarantine).await.unwrap();
        store
            .set_trust_lane("http-q1", TrustLane::Quarantine, Some("untagged"))
            .await
            .unwrap();

        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/promote")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"atom_id":"http-q1","reason":"added tags via http test"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["atom_id"], "http-q1");

        let promoted = store.get("http-q1").await.unwrap().unwrap();
        assert_eq!(promoted.trust_lane, TrustLane::Trusted);

        let conn = rusqlite::Connection::open(sqlite.path()).unwrap();
        let audit_n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM quality_audit WHERE action = 'promote' AND atom_id = 'http-q1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(audit_n >= 1);
    }
    #[tokio::test]
    async fn api_graph_invalid_tier_includes_request_id() {
        let app = router(AppState {
            brain: Arc::new(test_brain()),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: HubGate::default(),
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/graph?tier=invalid")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let rid = v["request_id"].as_str().unwrap_or("");
        assert!(!rid.is_empty(), "request_id must be present and non-empty");
    }

    /// #324: the second identical `/api/graph` call serves the prepared
    /// snapshot (same `graph_epoch`, byte-identical `nodes`); an atom mutation
    /// bumps the epoch and republishes.
    #[tokio::test]
    async fn api_graph_serves_prepared_until_mutation() {
        let brain = Arc::new(test_brain());
        let app = proposal_app(Arc::clone(&brain));

        async fn graph(app: &Router, uri: &str) -> serde_json::Value {
            let resp = app
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
                .await
                .unwrap();
            serde_json::from_slice(&bytes).unwrap()
        }

        let first = graph(&app, "/api/graph?tier=hot&limit=100").await;
        let second = graph(&app, "/api/graph?tier=hot&limit=100").await;
        assert_eq!(first["graph_epoch"], second["graph_epoch"]);
        assert_eq!(first["nodes"], second["nodes"]);
        assert_ne!(first["request_id"], second["request_id"]);

        seed_atom(&brain, "graph-p1").await;
        let third = graph(&app, "/api/graph?tier=hot&limit=100").await;
        assert_ne!(third["graph_epoch"], second["graph_epoch"]);
        let ids: Vec<&str> = third["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|n| n["id"].as_str())
            .collect();
        assert!(ids.contains(&"graph-p1"), "nodes={ids:?}");
    }

    #[tokio::test]
    async fn api_metrics_prometheus_after_search() {
        let metrics = MetricsRegistry::shared();
        let app = router(AppState {
            brain: Arc::new(test_brain()),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: Arc::clone(&metrics),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: HubGate::default(),
        });
        let _ = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/search?q=hello&limit=3")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/metrics")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let ct = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(ct.contains("text/plain"), "content-type={ct}");
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let body = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(
            body.contains("kurultai_query_requests_total{op=\"search\"} 1"),
            "body={body}"
        );
        assert!(body.contains("kurultai_query_latency_ms_bucket"));
    }

    #[tokio::test]
    async fn api_status_includes_metrics_summary() {
        let app = router(AppState {
            brain: Arc::new(test_brain()),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: HubGate::default(),
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(v["metrics"]["search"]["requests"].is_number());
        assert!(v["metrics"]["ask"]["requests"].is_number());
    }

    #[tokio::test]
    async fn api_touch_missing_atom_is_404() {
        let (app, _db_dir) = fixture_brain_app().await;
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/touch")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"atom_id":"does-not-exist"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap_or("").contains("atom not found"));
        assert!(!v["request_id"].as_str().unwrap_or("").is_empty());
    }

    #[tokio::test]
    async fn api_touch_ok_is_lean_without_full_content() {
        let (app, _db_dir) = fixture_brain_app().await;
        let list = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/atoms?limit=1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(list.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let results: Vec<SearchResult> = serde_json::from_slice(&bytes).unwrap();
        let atom_id = results[0].atom.id.clone();

        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/touch")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(r#"{{"atom_id":"{atom_id}"}}"#)))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["atom_id"], atom_id);
        assert!(v.get("atom").is_none(), "must not dump full atom payload");
        assert!(v.get("content").is_none());
        assert!(!v["request_id"].as_str().unwrap_or("").is_empty());
    }

    fn mcp_http_app(brain: BrainService, secret: &str) -> Router {
        let brain = Arc::new(brain);
        let state = AppState {
            brain: Arc::clone(&brain),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: MetricsRegistry::shared(),
            #[cfg(feature = "postgres")]
            hub_activity: None,
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            hub: HubGate::default(),
        };
        router(state).merge(mcp::routes(mcp::McpHttpState::new(
            brain,
            Some(secret.to_string()),
        )))
    }

    #[tokio::test]
    async fn mcp_http_rejects_missing_bearer() {
        let app = mcp_http_app(test_brain(), "test-secret");
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn mcp_http_search_roundtrip_with_bearer() {
        let brain = {
            let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault");
            let db_dir = tempfile::tempdir().unwrap();
            let store = Arc::new(SqliteVecStore::open(db_dir.path().join("store.db"), 4).unwrap());
            let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
            let pipeline =
                IndexPipeline::new(Arc::clone(&store) as Arc<dyn Store>, Arc::clone(&embedder));
            let mut connector = MarkdownConnector::new();
            let mut extra = HashMap::new();
            extra.insert("root_path".into(), fixture.to_string_lossy().into_owned());
            connector
                .init(&SourceConfig {
                    name: "notes".into(),
                    kind: SourceKind::Markdown,
                    enabled: true,
                    poll_interval_secs: 60,
                    extra,
                })
                .await
                .unwrap();
            pipeline
                .index_connector("notes", &connector, true)
                .await
                .unwrap();
            let brain = BrainService::new(
                store,
                embedder,
                Arc::new(NullReranker::new()),
                Arc::new(ExtractiveSynthesizer::new()),
            );
            std::mem::forget(db_dir);
            brain
        };
        let app = mcp_http_app(brain, "s3cr3t");
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .header("authorization", "Bearer s3cr3t")
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"search","arguments":{"query":"KNOWN_PHRASE_KURULTAI_42","limit":3}}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(v.get("result").is_some(), "{v}");
        let text = v["result"]["content"][0]["text"].as_str().unwrap_or("");
        assert!(
            text.contains("KNOWN_PHRASE_KURULTAI_42") || text.contains("notes"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn mcp_http_rejects_remember_on_readonly_surface() {
        let app = mcp_http_app(test_brain(), "s3cr3t");
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .header("authorization", "Bearer s3cr3t")
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"remember","arguments":{"title":"x","summary":"y","tags":["t"]}}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let msg = v["error"]["message"].as_str().unwrap_or("");
        assert!(
            msg.contains("read-only") || msg.contains("not available"),
            "{v}"
        );
    }

    #[tokio::test]
    async fn mcp_sse_requires_auth() {
        let app = mcp_http_app(test_brain(), "s3cr3t");
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/mcp/sse")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn hub_api_key_rejects_missing_and_wrong_bearer() {
        let app = router(AppState {
            brain: Arc::new(test_brain()),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: MetricsRegistry::shared(),
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            #[cfg(feature = "postgres")]
            hub_activity: None,
            hub: HubGate {
                auth: HubAuth::ApiKey,
                api_keys: vec!["hub-secret".into()],
                agent_store: None,
                cf_access: None,
                #[cfg(feature = "postgres")]
                key_store: None,
            },
        });
        let missing = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);
        let wrong = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .header("authorization", "Bearer nope")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
        let ok = app
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .header("authorization", "Bearer hub-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn hub_api_key_leaves_health_open() {
        let app = router(AppState {
            brain: Arc::new(test_brain()),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: MetricsRegistry::shared(),
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            #[cfg(feature = "postgres")]
            hub_activity: None,
            hub: HubGate {
                auth: HubAuth::ApiKey,
                api_keys: vec!["hub-secret".into()],
                agent_store: None,
                cf_access: None,
                #[cfg(feature = "postgres")]
                key_store: None,
            },
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn hub_api_key_blocks_unprefixed_query_aliases_without_bearer() {
        let app = router(AppState {
            brain: Arc::new(test_brain()),
            status: Arc::new(crate::daemon::DaemonStatus::default()),
            metrics: MetricsRegistry::shared(),
            graph_cache: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth: None,
            #[cfg(feature = "postgres")]
            hub_activity: None,
            hub: HubGate {
                auth: HubAuth::ApiKey,
                api_keys: vec!["hub-secret".into()],
                agent_store: None,
                cf_access: None,
                #[cfg(feature = "postgres")]
                key_store: None,
            },
        });
        for path in &["/search?q=test", "/ask?question=test"] {
            let resp = app
                .clone()
                .oneshot(Request::builder().uri(*path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(
                resp.status(),
                StatusCode::UNAUTHORIZED,
                "path {path} should require auth under HubAuth::ApiKey"
            );
        }

        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/search?q=test")
                    .header("authorization", "Bearer hub-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }
}
