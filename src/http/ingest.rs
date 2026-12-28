//! Loopback dump ingest: `POST /ingest` (not under `/api/`).
//!
//! Requires `KURULTAI_INGEST_SECRET` (route disabled when unset). Peer must be
//! loopback unless the `remote_ingest` feature flag
//! (`KURULTAI_FEATURE_REMOTE_INGEST=1`) is set — then secret-authenticated
//! remote callers are accepted too. Shared-secret compare is constant-time.
//!
//! IMPORTANT — the secret is a footgun-reducer for loopback callers, not an
//! access control: on a shared box every session runs as the same uid and can
//! read the daemon's environment via `/proc/<pid>/environ`, and every session
//! already *is* loopback. With `remote_ingest` on, the secret becomes a real
//! access control for remote callers — keep exposure tunnel/VPN-scoped.
//! Containment comes from [`crate::write_policy`]: under the closed policy
//! ingested atoms are forced to quarantine and stamped with the caller's
//! claimed provenance.

use crate::embed::Embedder;
use crate::hashutil::sha256_hex;
use crate::ingest::dump::{self, DumpFormat};
use crate::quality::{apply_gate, evaluate};
use crate::store::Store;
use crate::types::TrustLane;
use crate::write_policy::{WriteContext, WriteMode, WriteTransport};
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::Arc;

/// Resolve ingest secret from env only (required — no config fallback).
pub fn resolve_ingest_secret() -> Option<String> {
    std::env::var("KURULTAI_INGEST_SECRET")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Whether non-loopback peers may ingest (the shared secret is required
/// either way). Off by default — enable via `KURULTAI_FEATURE_REMOTE_INGEST`.
pub fn resolve_ingest_remote() -> bool {
    crate::features::enabled("remote_ingest")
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

fn is_loopback(addr: &SocketAddr) -> bool {
    match addr.ip() {
        std::net::IpAddr::V4(v4) => v4.is_loopback(),
        std::net::IpAddr::V6(v6) => v6.is_loopback(),
    }
}

fn extract_secret(headers: &HeaderMap) -> Option<String> {
    if let Some(v) = headers.get("x-kurultai-ingest-secret") {
        let s = v.to_str().ok()?.trim();
        if !s.is_empty() {
            return Some(s.to_string());
        }
    }
    if let Some(v) = headers.get(axum::http::header::AUTHORIZATION) {
        let value = v.to_str().ok()?;
        let lower = value.to_ascii_lowercase();
        if lower.starts_with("bearer ") {
            let token = value["bearer ".len()..].trim();
            if !token.is_empty() {
                return Some(token.to_string());
            }
        }
    }
    None
}

#[derive(Clone)]
pub struct IngestState {
    pub store: Arc<dyn Store>,
    pub embedder: Arc<dyn Embedder>,
    pub secret: String,
    /// Write containment policy, resolved once at route-mount time (not per request).
    pub mode: WriteMode,
    /// Accept non-loopback callers when the `remote_ingest` feature flag is on.
    pub remote: bool,
}

#[derive(Debug, Deserialize)]
pub struct IngestQuery {
    /// Optional dump format override: markdown|json|ndjson|txt|text
    pub format: Option<String>,
    /// Optional logical path for stable source_id (default: ingest/body).
    pub name: Option<String>,
    /// Self-asserted writer identity stamped on the resulting atoms.
    pub agent_id: Option<String>,
    /// Namespace (`project_id`) stamped on the resulting atoms.
    pub namespace: Option<String>,
    /// App-native conversation id (wins over `x-kurultai-chat` header).
    pub conversation_id: Option<String>,
    /// App-native message id (wins over `x-kurultai-message-id` header).
    pub message_id: Option<String>,
}

/// Header fallbacks for the query params, so callers can keep provenance out of URLs.
fn header_str(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn parse_format(raw: Option<&str>, content_type: Option<&str>) -> DumpFormat {
    if let Some(f) = raw {
        match f.trim().to_ascii_lowercase().as_str() {
            "md" | "markdown" => return DumpFormat::Markdown,
            "json" => return DumpFormat::Json,
            "jsonl" | "ndjson" => return DumpFormat::Ndjson,
            "txt" | "text" | "plain" => return DumpFormat::PlainText,
            _ => {}
        }
    }
    if let Some(ct) = content_type {
        let ct = ct.to_ascii_lowercase();
        if ct.contains("application/json") {
            return DumpFormat::Json;
        }
        if ct.contains("ndjson") || ct.contains("jsonl") {
            return DumpFormat::Ndjson;
        }
        if ct.contains("text/markdown") {
            return DumpFormat::Markdown;
        }
        if ct.contains("text/plain") {
            return DumpFormat::PlainText;
        }
    }
    DumpFormat::PlainText
}

/// Mount `POST /ingest` when a secret is configured.
pub fn routes(state: IngestState) -> Router {
    Router::new()
        .route("/ingest", post(ingest_post))
        .with_state(state)
}

async fn ingest_post(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    State(state): State<IngestState>,
    headers: HeaderMap,
    Query(q): Query<IngestQuery>,
    body: Bytes,
) -> std::result::Result<(StatusCode, Json<Value>), (StatusCode, Json<Value>)> {
    let loopback = is_loopback(&addr);
    if !loopback && !state.remote {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "ok": false, "error": "loopback only" })),
        ));
    }

    let provided = extract_secret(&headers).ok_or((
        StatusCode::UNAUTHORIZED,
        Json(json!({ "ok": false, "error": "missing ingest secret" })),
    ))?;
    if !secrets_equal(&provided, &state.secret) {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "invalid ingest secret" })),
        ));
    }

    if !loopback {
        // Provenance for remote callers: the peer is the proxy (cloudflared,
        // docker bridge), so prefer the client IP headers it forwards.
        let client_ip = header_str(&headers, "cf-connecting-ip")
            .or_else(|| header_str(&headers, "x-forwarded-for"));
        tracing::info!(peer = %addr, client_ip = ?client_ip, "remote ingest accepted");
    }

    if body.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "empty body" })),
        ));
    }

    let agent_header = header_str(&headers, "x-kurultai-agent-id");
    let namespace_header = header_str(&headers, "x-kurultai-namespace");
    let ct = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok());
    let format = parse_format(q.format.as_deref(), ct);
    let rel_path = q
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("ingest/body")
        .replace('\\', "/");

    let mut atoms =
        dump::atomize_bytes("ingest", &rel_path, &body, format, Utc::now()).map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": e.to_string() })),
            )
        })?;

    if atoms.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "no atoms in dump" })),
        ));
    }

    let mut ctx = WriteContext::resolve(
        WriteTransport::Ingest,
        q.agent_id.as_deref().or(agent_header.as_deref()),
        q.namespace.as_deref().or(namespace_header.as_deref()),
    );
    ctx.mode = state.mode;
    let hints = crate::provenance::hints_from_headers(&headers);
    crate::provenance::apply_hints(&mut ctx, &hints);
    crate::provenance::apply_remember_lineage(
        &mut ctx,
        q.conversation_id.as_deref(),
        q.message_id.as_deref(),
    );

    let mut batch_seen = std::collections::HashSet::new();
    for atom in &mut atoms {
        // Stamp before the gate so provenance survives quarantine.
        ctx.stamp(&mut atom.metadata);
        crate::provenance::stamp_atom(atom, &ctx, "ingest");
        let hash = sha256_hex(&atom.content);
        let outcome = if batch_seen.contains(&hash) {
            crate::quality::GateOutcome::Quarantine {
                reason: format!("exact_duplicate:batch:{hash}"),
            }
        } else {
            evaluate(state.store.as_ref(), atom).await.map_err(|e| {
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({ "ok": false, "error": e.to_string() })),
                )
            })?
        };
        apply_gate(atom, outcome);
        // Containment: ingested content is attacker-controllable (frontmatter `tags:`
        // clears the tag gate), so it never enters the globally-searchable lane under
        // the closed policy.
        if ctx.contains_writes() && atom.trust_lane == TrustLane::Trusted {
            apply_gate(
                atom,
                crate::quality::GateOutcome::Quarantine {
                    reason: crate::write_policy::CONTAINED_REASON.to_string(),
                },
            );
        }
        if atom.trust_lane == TrustLane::Trusted {
            // Only a trusted copy holds its hash against the rest of the batch.
            batch_seen.insert(hash);
        }
        if atom.trust_lane == TrustLane::Quarantine {
            atom.embedding = None;
        } else if state.embedder.is_live() {
            let text = crate::embed::embed_input(atom);
            if let Ok(emb) = state.embedder.embed(&text).await {
                atom.embedding = Some(emb);
                atom.embed_model = Some(crate::embed::embed_model_id(state.embedder.as_ref()));
            }
        }
    }

    state.store.upsert_batch(&atoms).await.map_err(|e| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "ok": false, "error": e.to_string() })),
        )
    })?;

    let atom_ids: Vec<String> = atoms.iter().map(|a| a.id.clone()).collect();
    let all_trusted = atoms.iter().all(|a| a.trust_lane == TrustLane::Trusted);
    let lane = if all_trusted { "trusted" } else { "quarantine" };
    let quarantine_reason = atoms.iter().find_map(|a| a.quarantine_reason.clone());

    // Minimal response — no brain dump.
    Ok((
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "atom_ids": atom_ids,
            "lane": lane,
            "quarantine_reason": quarantine_reason,
        })),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embed::NullEmbedder;
    use crate::store::SqliteVecStore;
    use axum::body::Body;
    use axum::http::{Request, StatusCode as Sc};
    use tower::ServiceExt;

    fn state(secret: &str) -> IngestState {
        state_with_remote(secret, false)
    }

    fn state_with_remote(secret: &str, remote: bool) -> IngestState {
        let dir = tempfile::tempdir().unwrap();
        // Leak tempdir path for test process lifetime (test-only).
        let path = dir.path().join("store.db");
        let store = Arc::new(SqliteVecStore::open(path, 4).unwrap());
        std::mem::forget(dir);
        IngestState {
            mode: WriteMode::Solo,
            store,
            embedder: Arc::new(NullEmbedder::new(4)),
            secret: secret.into(),
            remote,
        }
    }

    async fn call(
        app: Router,
        addr: SocketAddr,
        secret: Option<&str>,
        body: &str,
        format: &str,
    ) -> (Sc, Value) {
        let mut builder = Request::builder()
            .method("POST")
            .uri(format!("/ingest?format={format}&name=hook.md"))
            .header("content-type", "text/markdown");
        if let Some(s) = secret {
            builder = builder.header("x-kurultai-ingest-secret", s);
        }
        let req = builder.body(Body::from(body.to_string())).unwrap();
        // Inject ConnectInfo via extensions (tower/axum test pattern).
        let mut req = req;
        req.extensions_mut().insert(ConnectInfo(addr));
        let resp = app.oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: Value = serde_json::from_slice(&bytes).unwrap_or(json!({}));
        (status, v)
    }

    #[tokio::test]
    async fn rejects_missing_secret() {
        let app = routes(state("s3cret"));
        let (status, v) = call(
            app,
            "127.0.0.1:1".parse().unwrap(),
            None,
            "---\ntags: [ops]\n---\n\nBody with enough detail for ingest webhook quality gate pass.\n",
            "markdown",
        )
        .await;
        assert_eq!(status, Sc::UNAUTHORIZED);
        assert_eq!(v["ok"], false);
    }

    #[tokio::test]
    async fn rejects_non_loopback() {
        let app = routes(state("s3cret"));
        let (status, v) = call(
            app,
            "8.8.8.8:1".parse().unwrap(),
            Some("s3cret"),
            "---\ntags: [ops]\n---\n\nBody with enough detail for ingest webhook quality gate pass.\n",
            "markdown",
        )
        .await;
        assert_eq!(status, Sc::FORBIDDEN);
        assert_eq!(v["ok"], false);
    }

    #[tokio::test]
    async fn accepts_loopback_with_secret() {
        let app = routes(state("s3cret"));
        let body = "---\ntags: [ops]\n---\n\nBody with enough detail for ingest webhook quality gate pass.\n";
        let (status, v) = call(
            app,
            "127.0.0.1:9".parse().unwrap(),
            Some("s3cret"),
            body,
            "markdown",
        )
        .await;
        assert_eq!(status, Sc::OK, "{v}");
        assert_eq!(v["ok"], true);
        assert!(!v["atom_ids"].as_array().unwrap().is_empty());
        assert!(v.get("atoms").is_none()); // no brain dump
        assert!(v["lane"].is_string());
    }

    const BODY: &str =
        "---\ntags: [ops]\n---\n\nBody with enough detail for ingest webhook quality gate pass.\n";

    #[tokio::test]
    async fn accepts_remote_with_flag_and_secret() {
        let app = routes(state_with_remote("s3cret", true));
        let (status, v) = call(
            app,
            "172.18.0.1:9".parse().unwrap(), // docker bridge peer, as seen behind the tunnel
            Some("s3cret"),
            BODY,
            "markdown",
        )
        .await;
        assert_eq!(status, Sc::OK, "{v}");
        assert_eq!(v["ok"], true);
    }

    #[tokio::test]
    async fn rejects_remote_without_secret_with_flag() {
        let app = routes(state_with_remote("s3cret", true));
        let (status, v) = call(app, "8.8.8.8:1".parse().unwrap(), None, BODY, "markdown").await;
        assert_eq!(status, Sc::UNAUTHORIZED);
        assert_eq!(v["ok"], false);
    }

    #[tokio::test]
    async fn rejects_remote_bad_secret_with_flag() {
        let app = routes(state_with_remote("s3cret", true));
        let (status, v) = call(
            app,
            "8.8.8.8:1".parse().unwrap(),
            Some("wrong"),
            BODY,
            "markdown",
        )
        .await;
        assert_eq!(status, Sc::UNAUTHORIZED);
        assert_eq!(v["ok"], false);
    }

    #[tokio::test]
    async fn remote_flag_off_keeps_loopback_gate() {
        // state() defaults remote=false — the 403 path is covered by
        // rejects_non_loopback; this pins that enabling the flag is the
        // ONLY way remote callers get in.
        let app = routes(state("s3cret"));
        let (status, _) = call(
            app,
            "10.0.0.5:1".parse().unwrap(),
            Some("s3cret"),
            BODY,
            "markdown",
        )
        .await;
        assert_eq!(status, Sc::FORBIDDEN);
    }

    #[test]
    fn resolve_ingest_remote_reads_feature_env() {
        {
            let _unset = crate::testutil::EnvGuard::remove("KURULTAI_FEATURE_REMOTE_INGEST");
            assert!(!resolve_ingest_remote());
        }
        {
            let _on = crate::testutil::EnvGuard::set("KURULTAI_FEATURE_REMOTE_INGEST", "1");
            assert!(resolve_ingest_remote());
        }
        let _off = crate::testutil::EnvGuard::set("KURULTAI_FEATURE_REMOTE_INGEST", "0");
        assert!(!resolve_ingest_remote());
    }

    #[test]
    fn resolve_ingest_secret_reads_env() {
        {
            let _guard = crate::testutil::EnvGuard::set("KURULTAI_INGEST_SECRET", "  abc  ");
            assert_eq!(resolve_ingest_secret().as_deref(), Some("abc"));
        }
        let _unset = crate::testutil::EnvGuard::remove("KURULTAI_INGEST_SECRET");
        assert_eq!(resolve_ingest_secret(), None);
    }
}
