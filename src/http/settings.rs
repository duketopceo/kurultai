//! `/api/settings`: the owner's view of the instance and the few safe edits.
//!
//! The gate here (`require_admin`, also used for the model-key routes) is
//! self-contained and stricter than the write guard. It admits
//! the admin token, a verified Cloudflare Access admin, or the zero-auth solo
//! operator on a direct loopback connection. Every other bearer (agent, seat,
//! OAuth, hub key) is refused. Responses are built field by field: no secret,
//! and nothing from a source's free-form options, is ever serialized.

use super::approver::is_direct_loopback;
use super::auth::{
    admin_token_matches, extract_bearer, is_cross_origin, is_same_origin, is_zero_auth_loopback,
    read_only_response, verified_admin_email, HubGate, WriteAuthConfig,
};
use super::AppState;
use crate::openrouter_connect::{FileKeyStore, KeyStore};
use crate::security::KeyHolder;
use crate::settings::{self, Overrides};
use crate::types::{Config, SourceConfig, SourceKind};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{Extensions, HeaderMap, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

pub const ENV_API_URL: &str = "KURULTAI_API_URL";

/// Mutable state the routes touch. A request extension overrides it in tests;
/// clients cannot set extensions.
#[derive(Clone)]
pub(crate) struct SettingsDeps {
    pub overrides: Overrides,
    pub key: KeyHolder,
    pub key_file: Option<PathBuf>,
    /// The environment supplies the model key, so the key file is shadowed.
    pub key_env: bool,
}

impl SettingsDeps {
    fn resolve(extensions: &Extensions) -> Self {
        extensions.get::<Self>().cloned().unwrap_or_else(|| Self {
            overrides: Overrides::global(),
            key: KeyHolder::global(),
            key_file: FileKeyStore::default_location()
                .ok()
                .map(|s| s.path().to_path_buf()),
            key_env: ["OPENROUTER_API_KEY", "KURULTAI_API_KEY"]
                .iter()
                .any(|k| set_from_env(k)),
        })
    }
}

pub(crate) fn routes(hub: HubGate) -> Router<AppState> {
    let table = Router::new()
        .route("/api/settings", get(read).patch(update))
        .route("/api/settings/oauth-clients", delete(delete_client))
        .route(
            "/api/settings/openrouter-key",
            post(replace_openrouter_key).delete(clear_openrouter_key),
        );
    gated(table, hub)
}

/// Admin-gate every route in `router`, whatever its handler checks: hub auth
/// skips the whole `/api/settings/` prefix.
fn gated<S: Clone + Send + Sync + 'static>(router: Router<S>, hub: HubGate) -> Router<S> {
    router.route_layer(middleware::from_fn_with_state(hub, admin_only))
}

async fn admin_only(State(hub): State<HubGate>, req: Request, next: Next) -> Response {
    let write = !matches!(*req.method(), Method::GET | Method::HEAD);
    match require_admin(&hub, req.headers(), req.uri(), req.extensions(), write).await {
        Ok(_) => next.run(req).await,
        Err(refusal) => *refusal,
    }
}

/// Seconds since the first caller asked; the daemon calls this at startup.
pub(crate) fn uptime_secs() -> u64 {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    STARTED.get_or_init(Instant::now).elapsed().as_secs()
}

/// Base URL agents should connect to, from configuration only.
pub(crate) fn agent_api_url(state: &AppState) -> Option<String> {
    let env = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|v| v.trim().trim_end_matches('/').to_string())
            .filter(|v| v.starts_with("http://") || v.starts_with("https://"))
    };
    env(ENV_API_URL)
        .or_else(|| state.oauth.as_ref().map(|o| o.issuer.clone()))
        .or_else(|| env(super::oauth::ENV_PUBLIC_URL))
        .and_then(|url| shown_url(&url))
}

/// `url` without userinfo, query or fragment, or `None` when it cannot be read
/// safely: an unencoded `?`, `#` or `/` in a password pushes the `@` past the
/// authority, so any later `@` means part of it could still be on show.
fn shown_url(url: &str) -> Option<String> {
    let bare = !url.contains("://");
    let full = if bare {
        format!("http://{url}")
    } else {
        url.to_string()
    };
    let mut parsed = reqwest::Url::parse(&full).ok()?;
    let later_at = [Some(parsed.path()), parsed.query(), parsed.fragment()]
        .into_iter()
        .flatten()
        .any(|part| part.contains('@'));
    if later_at || parsed.host_str().is_none() {
        return None;
    }
    parsed.set_username("").ok()?;
    parsed.set_password(None).ok()?;
    parsed.set_query(None);
    parsed.set_fragment(None);
    let shown = parsed.as_str().trim_end_matches('/');
    let shown = if bare {
        shown.strip_prefix("http://").unwrap_or(shown)
    } else {
        shown
    };
    Some(shown.to_string())
}

/// [`shown_url`] for a row that must show something.
fn strip_userinfo(url: &str) -> String {
    shown_url(url).unwrap_or_else(|| "(hidden: unreadable URL)".into())
}

pub(crate) fn loopback_host(headers: &HeaderMap, uri: &Uri) -> bool {
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|v| v.to_str().ok())
        .or_else(|| uri.authority().map(|a| a.as_str()));
    // A request without any Host is not from a browser.
    let Some(host) = host else { return true };
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    matches!(
        name.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "::1"
    )
}

/// Who is calling, or the refusal to send back. `write` demands positive
/// same-origin evidence from browser sessions.
pub(super) async fn require_admin(
    hub: &HubGate,
    headers: &HeaderMap,
    uri: &Uri,
    extensions: &Extensions,
    write: bool,
) -> Result<String, Box<Response>> {
    let config = WriteAuthConfig::resolve(extensions);
    let peer = extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    let public = config.public_url.as_deref();
    let cross = || {
        Box::new(read_only_response(
            StatusCode::FORBIDDEN,
            "cross-origin request refused: use the Kurultai UI",
        ))
    };
    let refused = || {
        Box::new(read_only_response(
            StatusCode::UNAUTHORIZED,
            "settings need an admin sign-in or the admin token",
        ))
    };

    if headers.contains_key(axum::http::header::AUTHORIZATION) {
        // A presented credential must be the admin token. Agent and hub keys
        // never fall through to a cookie identity.
        return match (&config.admin_token, extract_bearer(headers)) {
            (Some(expected), Some(token)) if admin_token_matches(expected, &token) => {
                if is_cross_origin(headers, uri, public) {
                    Err(cross())
                } else {
                    Ok("admin-token".into())
                }
            }
            _ => Err(refused()),
        };
    }
    if let Some(email) = verified_admin_email(hub, &config, headers).await {
        let ok = !is_cross_origin(headers, uri, public)
            && (!write || is_same_origin(headers, uri, public));
        return if ok { Ok(email) } else { Err(cross()) };
    }
    if is_zero_auth_loopback(hub, &config, peer)
        && is_direct_loopback(headers, peer)
        && loopback_host(headers, uri)
    {
        return if is_cross_origin(headers, uri, public) {
            Err(cross())
        } else {
            Ok("loopback".into())
        };
    }
    Err(refused())
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "ok": false, "error": message }))).into_response()
}

fn store_error(what: &str, e: crate::KurultaiError) -> Response {
    match e {
        crate::KurultaiError::Unsupported(msg) => error(StatusCode::NOT_IMPLEMENTED, &msg),
        e => {
            tracing::warn!(error = %e, "{what} failed");
            error(StatusCode::INTERNAL_SERVER_ERROR, "settings store failed")
        }
    }
}

/// One row of the page.
struct Row {
    key: String,
    group: &'static str,
    label: String,
    value: Value,
    source: &'static str,
    editable: bool,
    hint: String,
    /// The environment's value and the stored one, for feature switches.
    env: Option<bool>,
    stored: Option<String>,
}

impl Row {
    fn fixed(group: &'static str, key: &str, value: Value, hint: &str) -> Self {
        Self {
            key: key.into(),
            group,
            label: key.into(),
            value,
            source: "config",
            editable: false,
            hint: hint.into(),
            env: None,
            stored: None,
        }
    }

    fn json(self) -> Value {
        json!({
            "env": self.env, "stored": self.stored,
            "key": self.key, "group": self.group, "label": self.label, "value": self.value,
            "source": self.source, "editable": self.editable, "hint": self.hint,
        })
    }
}

/// An editable row: the override if present, else `base` from the next layer.
fn editable(
    overrides: &Overrides,
    group: &'static str,
    key: &str,
    base: (Value, &'static str),
    hint: &str,
) -> Row {
    let (value, source) = match overrides.get(key) {
        Some(v) if base.0.is_boolean() => (Value::Bool(v == "true"), "db"),
        Some(v) => (Value::String(v), "db"),
        None => base,
    };
    Row {
        key: key.into(),
        group,
        label: key.into(),
        value,
        source,
        editable: true,
        hint: hint.into(),
        env: None,
        stored: None,
    }
}

fn text_or_default(value: Option<&str>, default: &str) -> (Value, &'static str) {
    match value.filter(|v| !v.trim().is_empty()) {
        Some(v) => (json!(v), "config"),
        None => (json!(default), "default"),
    }
}

fn model_rows(config: &Config, o: &Overrides) -> Vec<Row> {
    let mut rows = vec![editable(
        o,
        "models",
        settings::SYNTHESIZER_MODEL,
        (json!("openai/gpt-4o-mini"), "default"),
        "Writes answers for Ask. Needs an OpenRouter key.",
    )];
    let mut rerank = editable(
        o,
        "models",
        settings::RERANKER_MODEL,
        text_or_default(config.reranker_model.as_deref(), ""),
        "Reorders search results. Off unless a model is set here or in config.",
    );
    if config.embed_late.backend != "off" {
        rerank.editable = false;
        rerank.hint = "Unused while [embed.late] reranks. Change it in config.toml.".into();
    }
    rows.push(rerank);
    rows.push(editable(
        o,
        "models",
        settings::JUDGE_ENABLED,
        (json!(config.judge_enabled), "config"),
        "Grades whether local context is enough for ask --web.",
    ));
    rows.push(editable(
        o,
        "models",
        settings::JUDGE_MODEL,
        text_or_default(
            config.judge_model.as_deref(),
            crate::eval::judge::DEFAULT_JUDGE_MODEL,
        ),
        "Judge model.",
    ));
    let embed_hint = "Fixes the vector dimension: set [embed] or KURULTAI_EMBED_* and re-index.";
    rows.push(Row::fixed(
        "models",
        "embed.backend",
        json!(config.embed_backend.as_deref().unwrap_or("openrouter")),
        embed_hint,
    ));
    rows.push(Row::fixed(
        "models",
        "embed.model",
        json!(config.embed_model),
        embed_hint,
    ));
    rows.push(Row::fixed(
        "models",
        "embed.dimension",
        json!(config.embed_dim),
        embed_hint,
    ));
    rows
}

fn config_rows(config: &Config) -> Vec<Row> {
    let file = "Set in config.toml and restart.";
    let tiers = &config.tier_policy;
    vec![
        Row::fixed(
            "config",
            "environment",
            json!(config.environment.to_string()),
            "Set --env, KURULTAI_ENV or `environment` and restart.",
        ),
        Row::fixed("config", "storage.path", json!(config.storage_path), file),
        Row::fixed(
            "config",
            "embed.late.backend",
            json!(config.embed_late.backend),
            file,
        ),
        Row::fixed(
            "config",
            "embed.late.url",
            json!(config.embed_late.url.as_deref().map(strip_userinfo)),
            file,
        ),
        Row::fixed(
            "config",
            "runtime.poll_interval_secs",
            json!(config.poll_interval_secs),
            file,
        ),
        Row::fixed(
            "config",
            "runtime.nightly_full_sync_hour",
            json!(config.nightly_full_sync_hour),
            file,
        ),
        Row::fixed(
            "config",
            "runtime.inactivity_threshold_hours",
            json!(config.inactivity_threshold_hours),
            file,
        ),
        Row::fixed(
            "config",
            "tiers.hot_access_days",
            json!(tiers.hot_access_days),
            file,
        ),
        Row::fixed(
            "config",
            "tiers.hot_index_hours",
            json!(tiers.hot_index_hours),
            file,
        ),
        Row::fixed("config", "tiers.cold_days", json!(tiers.cold_days), file),
        Row::fixed(
            "config",
            "broker.upstream_url",
            json!(config.broker.upstream_url.as_deref().map(strip_userinfo)),
            file,
        ),
    ]
}

fn feature_rows(o: &Overrides) -> Vec<Row> {
    crate::features::ALL
        .iter()
        .map(|spec| {
            let env = crate::features::env_value(spec.id);
            let base = (
                json!(env.unwrap_or(spec.default_on)),
                if env.is_some() { "env" } else { "default" },
            );
            let key = format!("feature.{}", spec.id);
            let mut row = if settings::EDITABLE_FEATURES.contains(&spec.id) {
                let mut row = editable(o, "features", &key, base, spec.summary);
                row.env = env;
                row.stored = o.get(&key);
                // An env `false` is the operator's kill switch.
                if env == Some(false) {
                    row.value = Value::Bool(false);
                    row.source = "env";
                }
                row
            } else {
                let mut row = Row::fixed("features", &key, base.0, "");
                row.source = base.1;
                row.hint = format!(
                    "{}. Set KURULTAI_FEATURE_{} and restart.",
                    spec.summary,
                    spec.id.to_ascii_uppercase()
                );
                row
            };
            row.label = spec.id.into();
            row
        })
        .collect()
}

fn source_json(source: &SourceConfig, o: &Overrides) -> Value {
    let github = matches!(source.kind, SourceKind::GitHub);
    let key = format!("{}{}", settings::REPOS_PREFIX, source.name);
    let stored = o.get(&key);
    let repos: Vec<String> = stored
        .as_ref()
        .or_else(|| source.extra.get("repos"))
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    json!({
        "name": source.name,
        "kind": format!("{:?}", source.kind).to_ascii_lowercase(),
        "enabled": source.enabled,
        "poll_interval_secs": source.poll_interval_secs,
        "root": source.extra.get("root_path").or_else(|| source.extra.get("vault_path")),
        "repos": github.then_some(repos),
        "repos_key": github.then_some(key),
        "repos_source": if stored.is_some() { "db" } else { "config" },
    })
}

fn set_from_env(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| !v.trim().is_empty())
}

const KEY_FROM_ENV: &str =
    "Set by the environment (OPENROUTER_API_KEY or KURULTAI_API_KEY). Change it there.";

/// Presence only. No value, prefix, suffix or length leaves the process.
fn secrets(state: &AppState, config: &WriteAuthConfig, deps: &SettingsDeps) -> Vec<Value> {
    let row = |id: &str, set: bool, editable: bool, hint: &str| json!({ "id": id, "set": set, "editable": editable, "hint": hint });
    let mcp_file = state
        .brain
        .config()
        .is_some_and(|c| c.mcp_http_secret.is_some());
    vec![
        row(
            "openrouter",
            deps.key.is_set(),
            !deps.key_env,
            if deps.key_env {
                KEY_FROM_ENV
            } else {
                "Stored in the 0600 key file. Replace or clear it here."
            },
        ),
        row(
            "perplexity",
            set_from_env("PERPLEXITY_API_KEY"),
            false,
            "Set PERPLEXITY_API_KEY and restart.",
        ),
        row(
            "admin_token",
            config.admin_token.is_some(),
            false,
            "Set KURULTAI_ADMIN_TOKEN and restart.",
        ),
        row(
            "mcp_http_secret",
            mcp_file || set_from_env("KURULTAI_MCP_HTTP_SECRET"),
            false,
            "Set KURULTAI_MCP_HTTP_SECRET and restart.",
        ),
        row(
            "ingest_secret",
            set_from_env("KURULTAI_INGEST_SECRET"),
            false,
            "Set KURULTAI_INGEST_SECRET and restart.",
        ),
        row(
            "hub_api_keys",
            !state.hub.api_keys.is_empty(),
            false,
            "Set KURULTAI_HUB_API_KEYS and restart.",
        ),
    ]
}

async fn snapshot(
    state: &AppState,
    extensions: &Extensions,
    deps: &SettingsDeps,
) -> Result<Value, Box<Response>> {
    let write = WriteAuthConfig::resolve(extensions);
    let o = &deps.overrides;
    let config = state.brain.config();
    let mut rows = Vec::new();
    let mut sources = Vec::new();
    if let Some(config) = config {
        rows.extend(model_rows(config, o));
        rows.extend(config_rows(config));
        sources = config.sources.iter().map(|s| source_json(s, o)).collect();
    }
    rows.extend(feature_rows(o));
    let clients = state
        .brain
        .store()
        .oauth_list_clients()
        .await
        .map_err(|e| Box::new(store_error("oauth_list_clients", e)))?;
    let api_url = agent_api_url(state);
    let cf_access = state.hub.cf_access.is_some();
    let mode = if cf_access {
        "cloudflare"
    } else if state.hub.auth == super::HubAuth::ApiKey {
        "token"
    } else {
        "open"
    };
    Ok(json!({
        "ok": true,
        "instance": {
            "name": std::env::var("KURULTAI_INSTANCE_NAME").ok().filter(|v| !v.trim().is_empty()),
            "version": env!("CARGO_PKG_VERSION"),
            "uptime_secs": uptime_secs(),
            "public_url": write.public_url.as_deref().map(strip_userinfo),
            "api_url": api_url,
            "mcp_url": api_url.as_ref().map(|u| format!("{u}/mcp")),
            "config_loaded": config.is_some(),
        },
        "auth": {
            "mode": mode,
            "cf_access": cf_access,
            "oauth": state.oauth.is_some(),
            "write_policy": format!("{:?}", write.mode),
            "admin_emails": write.admin_emails.len(),
        },
        "settings": rows.into_iter().map(Row::json).collect::<Vec<_>>(),
        "secrets": secrets(state, &write, deps),
        "sources": sources,
        "oauth_clients": clients,
    }))
}

async fn read(
    State(state): State<AppState>,
    uri: Uri,
    headers: HeaderMap,
    extensions: Extensions,
) -> Response {
    if let Err(refusal) = require_admin(&state.hub, &headers, &uri, &extensions, false).await {
        return *refusal;
    }
    let deps = SettingsDeps::resolve(&extensions);
    match snapshot(&state, &extensions, &deps).await {
        Ok(body) => Json(body).into_response(),
        Err(refusal) => *refusal,
    }
}

#[derive(serde::Deserialize)]
struct UpdateRequest {
    /// Key to new value; `null` removes the override.
    changes: BTreeMap<String, Value>,
}

/// Validate one change. `Ok(None)` resets the key.
async fn checked(
    config: Option<&Config>,
    key: &str,
    value: &Value,
) -> Result<Option<String>, String> {
    if let Some(source) = key.strip_prefix(settings::REPOS_PREFIX) {
        let known = config.is_some_and(|c| {
            c.sources
                .iter()
                .any(|s| s.name == source && matches!(s.kind, SourceKind::GitHub))
        });
        if !known {
            return Err("no such github source".into());
        }
    }
    let raw = match value {
        // Still refuse unknown keys on reset.
        Value::Null => {
            let probe = match key {
                settings::JUDGE_ENABLED | settings::FEATURE_WEB_SEARCH => "true",
                _ => "a/b",
            };
            return settings::normalize(key, probe)
                .map(|_| None)
                .map_err(|e| e.to_string());
        }
        Value::Bool(b) => b.to_string(),
        Value::String(s) => s.clone(),
        _ => return Err(format!("{key} takes a string, boolean or null")),
    };
    let value = settings::normalize(key, &raw).map_err(|e| e.to_string())?;
    if let Some(source) = key.strip_prefix(settings::REPOS_PREFIX) {
        let root = config
            .and_then(|c| c.sources.iter().find(|s| s.name == source))
            .and_then(|s| s.extra.get("root_path"))
            .and_then(|p| crate::config::expand_path(p).ok());
        let missing = match root {
            Some(root) => {
                let list = value.clone();
                // Directory reads block; keep them off the request workers.
                tokio::task::spawn_blocking(move || matches_no_checkout(&root, &list))
                    .await
                    .map_err(|e| {
                        tracing::warn!(error = %e, "checkout scan failed");
                        "could not check the repository list".to_string()
                    })?
            }
            None => false,
        };
        if missing {
            return Err("none of those repositories is checked out under this source".into());
        }
    }
    Ok(Some(value))
}

/// True only when `root` is readable and holds none of the listed `owner/repo`
/// directories: such a list would make every full sync of the source fail.
fn matches_no_checkout(root: &std::path::Path, list: &str) -> bool {
    let children = |dir: &std::path::Path| -> Option<Vec<(String, PathBuf)>> {
        let entries = std::fs::read_dir(dir).ok()?;
        Some(
            entries
                .flatten()
                .map(|e| {
                    let name = e.file_name().to_string_lossy().to_ascii_lowercase();
                    (name, e.path())
                })
                .collect(),
        )
    };
    let Some(owners) = children(root) else {
        return false;
    };
    !list.split(',').any(|entry| {
        entry.split_once('/').is_some_and(|(owner, repo)| {
            owners
                .iter()
                .filter(|(name, _)| name == owner)
                .any(|(_, path)| children(path).is_some_and(|r| r.iter().any(|(n, _)| n == repo)))
        })
    })
}

async fn update(
    State(state): State<AppState>,
    uri: Uri,
    headers: HeaderMap,
    extensions: Extensions,
    body: Result<Json<UpdateRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let actor = match require_admin(&state.hub, &headers, &uri, &extensions, true).await {
        Ok(actor) => actor,
        Err(refusal) => return *refusal,
    };
    // The rejection text can quote the body, so it is not echoed.
    let Ok(Json(body)) = body else {
        return error(
            StatusCode::BAD_REQUEST,
            "expected {\"changes\": {…}} as JSON",
        );
    };
    if body.changes.is_empty() {
        return error(StatusCode::BAD_REQUEST, "no changes given");
    }
    // Everything validates before anything is written.
    let mut accepted = Vec::new();
    for (key, value) in &body.changes {
        match checked(state.brain.config(), key, value).await {
            Ok(v) => accepted.push((key.clone(), v)),
            Err(message) => return error(StatusCode::BAD_REQUEST, &message),
        }
    }
    let deps = SettingsDeps::resolve(&extensions);
    {
        // One writer at a time, so memory is updated in commit order.
        static WRITING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _writing = WRITING.lock().await;
        if let Err(e) = state.brain.store().settings_apply(&accepted, &actor).await {
            return store_error("settings_apply", e);
        }
        // Already normalized by `checked`, so this cannot refuse in practice.
        if let Err(e) = deps.overrides.apply(&accepted) {
            return store_error("settings apply", e);
        }
    }
    for (key, value) in &accepted {
        tracing::info!(%actor, %key, reset = value.is_none(), "setting changed");
    }
    match snapshot(&state, &extensions, &deps).await {
        Ok(body) => Json(body).into_response(),
        Err(refusal) => *refusal,
    }
}

#[derive(serde::Deserialize)]
struct DeleteClientRequest {
    client_id: String,
}

async fn delete_client(
    State(state): State<AppState>,
    uri: Uri,
    headers: HeaderMap,
    extensions: Extensions,
    body: Result<Json<DeleteClientRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let actor = match require_admin(&state.hub, &headers, &uri, &extensions, true).await {
        Ok(actor) => actor,
        Err(refusal) => return *refusal,
    };
    let Ok(Json(body)) = body else {
        return error(
            StatusCode::BAD_REQUEST,
            "expected {\"client_id\": …} as JSON",
        );
    };
    match state
        .brain
        .store()
        .oauth_delete_client(&body.client_id)
        .await
    {
        Ok(true) => {
            tracing::info!(%actor, "OAuth client removed");
            Json(json!({ "ok": true })).into_response()
        }
        Ok(false) => error(StatusCode::NOT_FOUND, "no such client"),
        Err(e) => store_error("oauth_delete_client", e),
    }
}

#[derive(serde::Deserialize)]
struct KeyRequest {
    key: String,
}

/// Set or replace the key file. The value is never echoed or logged.
async fn replace_openrouter_key(
    State(state): State<AppState>,
    uri: Uri,
    headers: HeaderMap,
    extensions: Extensions,
    body: Result<Json<KeyRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let actor = match require_admin(&state.hub, &headers, &uri, &extensions, true).await {
        Ok(actor) => actor,
        Err(refusal) => return *refusal,
    };
    let Some(key) = body
        .ok()
        .map(|Json(b)| b.key.trim().to_string())
        .filter(|k| super::openrouter::valid_key_shape(k))
    else {
        return error(StatusCode::BAD_REQUEST, "not an OpenRouter key");
    };
    let deps = SettingsDeps::resolve(&extensions);
    if deps.key_env {
        return error(StatusCode::BAD_REQUEST, KEY_FROM_ENV);
    }
    let Some(path) = deps.key_file.clone() else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, "no key file location");
    };
    if let Err(e) = FileKeyStore::new(path).store(&key) {
        tracing::warn!(error = %e, "OpenRouter key store failed");
        return error(StatusCode::INTERNAL_SERVER_ERROR, "could not store key");
    }
    deps.key.set_file_key(&key);
    tracing::info!(%actor, "OpenRouter key replaced");
    Json(json!({ "ok": true })).into_response()
}

async fn clear_openrouter_key(
    State(state): State<AppState>,
    uri: Uri,
    headers: HeaderMap,
    extensions: Extensions,
) -> Response {
    let actor = match require_admin(&state.hub, &headers, &uri, &extensions, true).await {
        Ok(actor) => actor,
        Err(refusal) => return *refusal,
    };
    let deps = SettingsDeps::resolve(&extensions);
    if let Some(path) = &deps.key_file {
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!(error = %e, "could not remove the OpenRouter key file");
                return error(StatusCode::INTERNAL_SERVER_ERROR, "could not clear the key");
            }
        }
    }
    deps.key.clear_file_key();
    tracing::info!(%actor, "OpenRouter key cleared");
    Json(json!({ "ok": true, "still_set": deps.key.is_set() })).into_response()
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
