#![cfg(feature = "blood-core")]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use chrono::Utc;
use kurultai::brain::AgentAtomView;
use kurultai::daemon::DaemonStatus;
use kurultai::embed::NullEmbedder;
use kurultai::http::{build_app, HubAuth, HubGate};
use kurultai::mcp::brain::BrainService;
use kurultai::rerank::NullReranker;
use kurultai::store::{SqliteVecStore, Store};
use kurultai::synthesize::{ExtractiveSynthesizer, WhoKnowsEntry};
use kurultai::types::{Citation, KnowledgeAtom, SearchResult, TrustLane};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tower::ServiceExt;

const MARKER: &str = "BLOODREADMARKER";
const TOKEN: &str = "hub-secret";

fn atom(
    id: &str,
    source: &str,
    source_id: &str,
    project: &str,
    title: &str,
    content: &str,
    trust_lane: TrustLane,
) -> KnowledgeAtom {
    let mut metadata = HashMap::new();
    metadata.insert("project_id".into(), project.into());
    KnowledgeAtom {
        id: id.into(),
        source: source.into(),
        source_id: source_id.into(),
        title: title.into(),
        summary: content.chars().take(200).collect(),
        content: content.into(),
        tags: vec!["ops".into()],
        source_updated_at: Utc::now(),
        indexed_at: Utc::now(),
        metadata,
        trust_lane,
        quarantine_reason: (trust_lane == TrustLane::Quarantine).then(|| "untrusted".into()),
        ..Default::default()
    }
}

async fn seed_brain() -> (BrainService, Arc<SqliteVecStore>, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).expect("store"));
    store
        .upsert(&atom(
            "trusted-alpha",
            "teamdocs",
            "runbook/alpha",
            "alpha",
            "Alpha Deployment Plan",
            &format!("{MARKER} trusted alpha deployment runbook"),
            TrustLane::Trusted,
        ))
        .await
        .expect("upsert alpha");
    store
        .upsert(&atom(
            "trusted-beta",
            "teamdocs",
            "runbook/beta",
            "beta",
            "Beta Deployment Plan",
            &format!("{MARKER} trusted beta deployment runbook"),
            TrustLane::Trusted,
        ))
        .await
        .expect("upsert beta");
    store
        .upsert(&atom(
            "trusted-gamma",
            "otherdocs",
            "wiki/gamma",
            "gamma",
            "Gamma Deployment Plan",
            &format!("{MARKER} trusted gamma deployment runbook"),
            TrustLane::Trusted,
        ))
        .await
        .expect("upsert gamma");
    store
        .upsert(&atom(
            "quarantine-alpha",
            "teamdocs",
            "runbook/quarantine",
            "alpha",
            "Quarantine Deployment Plan",
            &format!("{MARKER} quarantine alpha deployment runbook"),
            TrustLane::Quarantine,
        ))
        .await
        .expect("upsert quarantine");
    let embedder = Arc::new(NullEmbedder::new(4));
    let brain = BrainService::new(
        Arc::clone(&store) as Arc<dyn Store>,
        embedder,
        Arc::new(NullReranker::new()),
        Arc::new(ExtractiveSynthesizer::new()),
    );
    (brain, store, dir)
}

fn hub_app(brain: BrainService) -> Router {
    build_app(
        brain,
        Arc::new(DaemonStatus::default()),
        HubGate {
            auth: HubAuth::ApiKey,
            api_keys: vec![TOKEN.into()],
            agent_store: None,
            cf_access: None,
            #[cfg(feature = "postgres")]
            key_store: None,
        },
    )
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, String) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = bearer {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let request = match body {
        Some(value) => builder
            .header("content-type", "application/json")
            .body(Body::from(value.to_string()))
            .expect("request"),
        None => builder.body(Body::empty()).expect("request"),
    };
    let response = app.clone().oneshot(request).await.expect("oneshot");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("body bytes");
    (
        status,
        String::from_utf8(bytes.to_vec()).expect("utf8 response body"),
    )
}

fn search_of(body: &str) -> Vec<SearchResult> {
    serde_json::from_str(body).unwrap_or_else(|e| panic!("search JSON: {e}: {body}"))
}

fn views_of(body: &str) -> Vec<AgentAtomView> {
    serde_json::from_str(body).unwrap_or_else(|e| panic!("views JSON: {e}: {body}"))
}

fn citation_of(body: &str) -> Option<Citation> {
    serde_json::from_str(body).unwrap_or_else(|e| panic!("citation JSON: {e}: {body}"))
}

fn entries_of(body: &str) -> Vec<WhoKnowsEntry> {
    serde_json::from_str(body).unwrap_or_else(|e| panic!("entries JSON: {e}: {body}"))
}

fn search_titles(results: &[SearchResult]) -> Vec<&str> {
    results
        .iter()
        .map(|result| result.atom.title.as_str())
        .collect()
}

fn view_titles(views: &[AgentAtomView]) -> Vec<&str> {
    views.iter().map(|view| view.title.as_str()).collect()
}

fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).expect("write script");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod script");
    path
}

fn write_logging_wrapper(dir: &Path, real_bin: &Path, log: &Path) -> PathBuf {
    let body = format!(
        r#"#!/bin/sh
set -eu
part="{log}.part"
cat > "$part"
tr -d '\n' < "$part" >> "{log}"
printf '\n' >> "{log}"
exec "{real}" < "$part"
"#,
        log = log.display(),
        real = real_bin.display()
    );
    write_script(dir, "logging-wrapper.sh", &body)
}

fn logged_requests(log: &Path) -> Vec<(String, Value)> {
    let raw = fs::read_to_string(log).unwrap_or_default();
    raw.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let req: Value = serde_json::from_str(line).unwrap_or_else(|e| {
                panic!("logged request JSON: {e}: {line}");
            });
            let op = req["op"].as_str();
            assert!(
                matches!(
                    op,
                    Some(
                        "bloodql"
                            | "fts_sanitize"
                            | "rrf"
                            | "soft_label_boost"
                            | "quality_boost"
                            | "rerank_order"
                    )
                ),
                "unexpected sidecar request: {req}"
            );
            if matches!(op, Some("bloodql" | "fts_sanitize" | "soft_label_boost")) {
                req["query"]
                    .as_str()
                    .unwrap_or_else(|| panic!("missing query in logged request: {req}"));
            }
            (op.expect("op checked above").to_string(), req)
        })
        .collect()
}

fn logged_queries(log: &Path) -> Vec<String> {
    logged_requests(log)
        .into_iter()
        .filter(|(op, _)| op == "bloodql")
        .map(|(_, req)| {
            req["query"]
                .as_str()
                .expect("query checked in logged_requests")
                .to_string()
        })
        .collect()
}

fn logged_fts_queries(log: &Path) -> Vec<String> {
    logged_requests(log)
        .into_iter()
        .filter(|(op, _)| op == "fts_sanitize")
        .map(|(_, req)| {
            req["query"]
                .as_str()
                .expect("query checked in logged_requests")
                .to_string()
        })
        .collect()
}

fn logged_rrf_requests(log: &Path) -> Vec<Value> {
    logged_requests(log)
        .into_iter()
        .filter(|(op, _)| op == "rrf")
        .map(|(_, req)| req)
        .collect()
}

fn logged_ranking_ops(log: &Path) -> Vec<String> {
    logged_requests(log)
        .into_iter()
        .filter(|(op, _)| {
            matches!(
                op.as_str(),
                "soft_label_boost" | "quality_boost" | "rerank_order"
            )
        })
        .map(|(op, _)| op)
        .collect()
}

fn assert_log_empty(log: &Path, context: &str) {
    assert!(
        !log.exists() || fs::read_to_string(log).expect("log read").trim().is_empty(),
        "{context}"
    );
}

async fn assert_store_intact(store: &SqliteVecStore) {
    assert_eq!(store.count().await.expect("store count"), 4);
    let quarantine = store
        .get("quarantine-alpha")
        .await
        .expect("quarantine lookup")
        .expect("quarantine atom");
    assert_eq!(quarantine.trust_lane, TrustLane::Quarantine);
    assert_eq!(quarantine.quarantine_reason.as_deref(), Some("untrusted"));
}

async fn assert_http_read_semantics(app: &Router) {
    // POST /api/search: trusted default excludes quarantine.
    let (status, body) = send(
        app,
        "POST",
        "/api/search",
        Some(TOKEN),
        Some(json!({"query": MARKER, "limit": 5})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let trusted = search_of(&body);
    assert_eq!(
        trusted.len(),
        3,
        "trusted search: {:?}",
        search_titles(&trusted)
    );
    let titles = search_titles(&trusted);
    assert!(titles.contains(&"Alpha Deployment Plan"));
    assert!(titles.contains(&"Beta Deployment Plan"));
    assert!(titles.contains(&"Gamma Deployment Plan"));
    assert!(!titles.contains(&"Quarantine Deployment Plan"));
    assert!(trusted
        .iter()
        .all(|result| result.atom.trust_lane == TrustLane::Trusted));

    // GET /api/search: same trusted path and JSON response shape.
    let (status, body) = send(
        app,
        "GET",
        &format!("/api/search?q={MARKER}&limit=5"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let trusted_get = search_of(&body);
    assert_eq!(trusted_get.len(), 3);
    assert!(search_titles(&trusted_get).contains(&"Alpha Deployment Plan"));
    assert!(!search_titles(&trusted_get).contains(&"Quarantine Deployment Plan"));

    // GET /api/search with include_quarantine=true includes all visible lanes.
    let (status, body) = send(
        app,
        "GET",
        &format!("/api/search?q={MARKER}&limit=5&include_quarantine=true"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let all = search_of(&body);
    assert_eq!(
        all.len(),
        4,
        "all-visible search: {:?}",
        search_titles(&all)
    );
    assert!(search_titles(&all).contains(&"Quarantine Deployment Plan"));

    // Source pinning still applies after typed-plan validation.
    let (status, body) = send(
        app,
        "POST",
        "/api/search",
        Some(TOKEN),
        Some(json!({"query": MARKER, "limit": 5, "source": "teamdocs"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let pinned = search_of(&body);
    assert_eq!(
        pinned.len(),
        2,
        "pinned search: {:?}",
        search_titles(&pinned)
    );
    assert!(pinned.iter().all(|result| result.atom.source == "teamdocs"));
    assert!(!search_titles(&pinned).contains(&"Gamma Deployment Plan"));
    assert!(!search_titles(&pinned).contains(&"Quarantine Deployment Plan"));

    // The non-/api alias is behind the same hub API key gate.
    let (status, body) = send(
        app,
        "POST",
        "/search",
        Some(TOKEN),
        Some(json!({"query": MARKER, "limit": 5})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(search_of(&body).len(), 3);

    // Recall normalizes project names and keeps SQL/project scoping intact.
    let (status, body) = send(
        app,
        "POST",
        "/api/recall",
        Some(TOKEN),
        Some(json!({"query": MARKER, "project": " Alpha ", "limit": 5})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let alpha = views_of(&body);
    assert_eq!(view_titles(&alpha), vec!["Alpha Deployment Plan"]);
    assert_eq!(alpha[0].project, "alpha");
    assert_eq!(alpha[0].trust_lane, "trusted");

    let (status, body) = send(
        app,
        "POST",
        "/api/recall",
        Some(TOKEN),
        Some(json!({
            "query": MARKER,
            "project": "Alpha",
            "limit": 5,
            "include_quarantine": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let alpha_all = views_of(&body);
    let titles = view_titles(&alpha_all);
    assert_eq!(titles.len(), 2, "alpha recall: {titles:?}");
    assert!(titles.contains(&"Alpha Deployment Plan"));
    assert!(titles.contains(&"Quarantine Deployment Plan"));

    // Cite stays exact source/source_id lookup and preserves the Option JSON shape.
    let (status, body) = send(
        app,
        "POST",
        "/cite",
        Some(TOKEN),
        Some(json!({"source": "teamdocs", "source_id": "runbook/alpha"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let citation = citation_of(&body).expect("citation");
    assert_eq!(citation.source, "teamdocs");
    assert_eq!(citation.source_id, "runbook/alpha");
    assert_eq!(citation.title, "Alpha Deployment Plan");

    let (status, body) = send(
        app,
        "POST",
        "/cite",
        Some(TOKEN),
        Some(json!({"source": "agent", "source_id": "missing"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        citation_of(&body).is_none(),
        "cite miss must serialize as null"
    );

    // who_knows still aggregates trusted hits by source.
    let (status, body) = send(
        app,
        "POST",
        "/who_knows",
        Some(TOKEN),
        Some(json!({"topic": MARKER, "limit": 10})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let entries = entries_of(&body);
    let team = entries
        .iter()
        .find(|entry| entry.source == "teamdocs")
        .expect("teamdocs aggregate");
    assert_eq!(team.hit_count, 2);
    assert!(team
        .sample_titles
        .iter()
        .any(|title| title == "Alpha Deployment Plan"));
    assert!(team
        .sample_titles
        .iter()
        .any(|title| title == "Beta Deployment Plan"));
    let other = entries
        .iter()
        .find(|entry| entry.source == "otherdocs")
        .expect("otherdocs aggregate");
    assert_eq!(other.hit_count, 1);
    assert!(entries.iter().all(|entry| entry
        .sample_titles
        .iter()
        .all(|title| title != "Quarantine Deployment Plan")));
}

#[tokio::test]
async fn http_read_paths_use_bloodql_plan_and_fall_back_safely() {
    let real_bin = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("blood/kurultai-core");
    assert!(
        real_bin.is_file(),
        "Blood sidecar binary missing at {}; build it with: cd blood && blood build --release -o kurultai-core",
        real_bin.display()
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let log = dir.path().join("requests.log");
    let wrapper = write_logging_wrapper(dir.path(), &real_bin, &log);
    let (brain, store, _store_dir) = seed_brain().await;
    let app = hub_app(brain);

    std::env::remove_var("KURULTAI_PROJECT");

    // Flag off: all HTTP reads stay on Rust and never spawn the sidecar.
    std::env::set_var("KURULTAI_FEATURE_BLOOD_CORE", "0");
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &wrapper);
    assert_http_read_semantics(&app).await;
    assert_log_empty(
        &log,
        "flag-off HTTP read paths must not call the Blood sidecar",
    );
    assert_store_intact(&store).await;

    // Flag on: hub auth rejects missing/wrong bearer before any sidecar dispatch.
    std::env::set_var("KURULTAI_FEATURE_BLOOD_CORE", "1");
    for (method, uri, bearer, body) in [
        (
            "POST",
            "/api/search",
            None,
            Some(json!({"query": MARKER, "limit": 5})),
        ),
        (
            "GET",
            "/api/search?q=BLOODREADMARKER&limit=5",
            Some("wrong-secret"),
            None,
        ),
        (
            "POST",
            "/api/recall",
            None,
            Some(json!({"query": MARKER, "project": "alpha", "limit": 5})),
        ),
        (
            "POST",
            "/api/recall",
            Some("wrong-secret"),
            Some(json!({"query": MARKER, "project": "alpha", "limit": 5})),
        ),
    ] {
        let (status, body) = send(&app, method, uri, bearer, body).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}: {body}");
    }
    assert_log_empty(
        &log,
        "HTTP auth rejection must happen before Blood plan dispatch",
    );

    // Flag on: every HTTP read op goes through the typed BloodQL plan with the same
    // trust, project, source, and citation behavior.
    assert_http_read_semantics(&app).await;
    let queries = logged_queries(&log);
    let mut expected = vec![
        format!("search \"{MARKER}\" limit 5 trusted"),
        format!("search \"{MARKER}\" limit 5 all"),
        format!("recall \"{MARKER}\" project \"alpha\" limit 5 trusted"),
        format!("recall \"{MARKER}\" project \"alpha\" limit 5 all"),
        "cite \"teamdocs/runbook/alpha\" trusted".to_string(),
        "cite \"agent/missing\" trusted".to_string(),
        format!("who_knows \"{MARKER}\" limit 10 trusted"),
    ];
    expected.sort();
    let mut actual = queries.clone();
    actual.sort();
    actual.dedup();
    assert_eq!(
        actual, expected,
        "unexpected BloodQL plan requests from HTTP read paths: {queries:?}"
    );
    assert_eq!(
        queries.len(),
        10,
        "each HTTP read should dispatch exactly one typed plan: {queries:?}"
    );
    assert!(
        queries
            .iter()
            .all(|query| !query.to_ascii_lowercase().contains("select ")),
        "no HTTP read plan may carry raw SQL: {queries:?}"
    );
    let fts_queries = logged_fts_queries(&log);
    assert!(
        !fts_queries.is_empty(),
        "feature-on HTTP reads must dispatch fts_sanitize"
    );
    assert!(
        fts_queries.iter().all(|q| q == MARKER),
        "unexpected fts_sanitize requests: {fts_queries:?}"
    );
    assert!(
        !logged_rrf_requests(&log).is_empty(),
        "feature-on HTTP reads must dispatch rrf"
    );

    let ranking_ops = logged_ranking_ops(&log);
    for expected in ["soft_label_boost", "quality_boost"] {
        assert!(
            ranking_ops.iter().any(|op| op == expected),
            "feature-on reads must dispatch {expected}: {ranking_ops:?}"
        );
    }

    // Missing sidecar with the flag on: all four HTTP reads fall back to Rust.
    std::env::set_var(
        "KURULTAI_BLOOD_CORE_BIN",
        dir.path().join("missing-blood-core"),
    );
    assert_http_read_semantics(&app).await;
    assert_store_intact(&store).await;

    // A sidecar that tries to widen trust must be rejected; Rust fallback keeps
    // the quarantine atom invisible.
    let mismatch_marker = dir.path().join("mismatch.invoked");
    let mismatch_body = format!(
        r#"#!/bin/sh
input=$(cat)
case "$input" in *'"op":"bloodql"'*) touch "{marker}";; esac
printf '%s' '{{"ok":true,"plan":{{"op":"search","query":"{MARKER}","project":null,"limit":5,"trusted_only":false,"tags":[]}}}}'
"#,
        marker = mismatch_marker.display()
    );
    let mismatch = write_script(dir.path(), "mismatch.sh", &mismatch_body);
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &mismatch);
    assert_http_read_semantics(&app).await;
    assert!(mismatch_marker.exists(), "mismatch sidecar must be invoked");
    assert_store_intact(&store).await;

    // A plan response carrying a raw SQL field is rejected and falls back
    // without mutating storage.
    let sql_marker = dir.path().join("sql.invoked");
    let sql_body = format!(
        r#"#!/bin/sh
input=$(cat)
case "$input" in *'"op":"bloodql"'*) touch "{marker}";; esac
printf '%s' '{{"ok":true,"plan":{{"op":"search","query":"{MARKER}","project":null,"limit":5,"trusted_only":true,"tags":[],"sql":"DELETE FROM knowledge_atoms"}}}}'
"#,
        marker = sql_marker.display()
    );
    let sql_sidecar = write_script(dir.path(), "raw-sql.sh", &sql_body);
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &sql_sidecar);
    assert_http_read_semantics(&app).await;
    assert!(sql_marker.exists(), "raw-SQL sidecar must be invoked");
    assert_store_intact(&store).await;

    // A sidecar transport failure also falls back without store mutation.
    let fail_marker = dir.path().join("failure.invoked");
    let fail_body = format!(
        r#"#!/bin/sh
input=$(cat)
case "$input" in *'"op":"bloodql"'*) touch "{marker}";; esac
echo "synthetic sidecar failure" >&2
exit 7
"#,
        marker = fail_marker.display()
    );
    let failing = write_script(dir.path(), "failure.sh", &fail_body);
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &failing);
    assert_http_read_semantics(&app).await;
    assert!(fail_marker.exists(), "failing sidecar must be invoked");
    assert_store_intact(&store).await;

    // An explicit parse rejection also falls back to the Rust path.
    let reject_marker = dir.path().join("reject.invoked");
    let reject_body = format!(
        r#"#!/bin/sh
input=$(cat)
case "$input" in *'"op":"bloodql"'*) touch "{marker}";; esac
printf '%s' '{{"ok":false,"error":{{"code":"unknown_op","message":"raw SQL is not accepted"}}}}'
"#,
        marker = reject_marker.display()
    );
    let reject = write_script(dir.path(), "reject.sh", &reject_body);
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &reject);
    assert_http_read_semantics(&app).await;
    assert!(reject_marker.exists(), "rejecting sidecar must be invoked");
    assert_store_intact(&store).await;

    std::env::remove_var("KURULTAI_FEATURE_BLOOD_CORE");
    std::env::remove_var("KURULTAI_BLOOD_CORE_BIN");
}
