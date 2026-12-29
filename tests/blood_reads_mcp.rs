#![cfg(feature = "blood-core")]

use chrono::Utc;
use kurultai::brain::AgentAtomView;
use kurultai::embed::NullEmbedder;
use kurultai::mcp::brain::BrainService;
use kurultai::mcp::server::{handle_message, ToolSurface};
use kurultai::rerank::NullReranker;
use kurultai::store::{SqliteVecStore, Store};
use kurultai::synthesize::{ExtractiveSynthesizer, WhoKnowsEntry};
use kurultai::types::{Citation, KnowledgeAtom, TrustLane};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MARKER: &str = "BLOODREADMARKER";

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

async fn call(brain: &BrainService, name: &str, args: Value) -> Value {
    handle_message(
        brain,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": args }
        }),
        ToolSurface::Full,
    )
    .await
    .expect("handle_message")
    .expect("response")
}

fn text_of(resp: &Value) -> &str {
    resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("missing text: {resp}"))
}

fn views_of(resp: &Value) -> Vec<AgentAtomView> {
    serde_json::from_str(text_of(resp)).unwrap_or_else(|e| panic!("views parse: {e}: {resp}"))
}

fn entries_of(resp: &Value) -> Vec<WhoKnowsEntry> {
    serde_json::from_str(text_of(resp)).unwrap_or_else(|e| panic!("entries parse: {e}: {resp}"))
}

fn titles(views: &[AgentAtomView]) -> Vec<&str> {
    views.iter().map(|v| v.title.as_str()).collect()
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

async fn assert_read_semantics(brain: &BrainService) {
    // Trusted search excludes quarantine by default.
    let trusted = views_of(&call(brain, "search", json!({"query": MARKER, "limit": 5})).await);
    assert_eq!(trusted.len(), 3, "trusted search: {:?}", titles(&trusted));
    assert!(titles(&trusted).contains(&"Alpha Deployment Plan"));
    assert!(titles(&trusted).contains(&"Beta Deployment Plan"));
    assert!(titles(&trusted).contains(&"Gamma Deployment Plan"));
    assert!(trusted.iter().all(|v| v.trust_lane == "trusted"));
    assert!(!titles(&trusted).contains(&"Quarantine Deployment Plan"));

    // Explicit include_quarantine maps to trusted_only=false.
    let all = views_of(
        &call(
            brain,
            "search",
            json!({"query": MARKER, "limit": 5, "include_quarantine": true}),
        )
        .await,
    );
    assert_eq!(all.len(), 4, "all-visible search: {:?}", titles(&all));
    assert!(titles(&all).contains(&"Quarantine Deployment Plan"));

    // Source pinning still applies after typed-plan validation.
    let pinned = views_of(
        &call(
            brain,
            "search",
            json!({"query": MARKER, "limit": 5, "source": "teamdocs"}),
        )
        .await,
    );
    assert_eq!(pinned.len(), 2, "pinned search: {:?}", titles(&pinned));
    assert!(pinned.iter().all(|v| v.source == "teamdocs"));
    assert!(!titles(&pinned).contains(&"Gamma Deployment Plan"));
    assert!(!titles(&pinned).contains(&"Quarantine Deployment Plan"));

    // Recall normalizes project names and keeps SQL/project scoping intact.
    let alpha = views_of(
        &call(
            brain,
            "recall",
            json!({"query": MARKER, "project": " Alpha ", "limit": 5}),
        )
        .await,
    );
    assert_eq!(titles(&alpha), vec!["Alpha Deployment Plan"]);
    assert_eq!(alpha[0].project, "alpha");
    assert_eq!(alpha[0].trust_lane, "trusted");

    let alpha_all = views_of(
        &call(
            brain,
            "recall",
            json!({
                "query": MARKER,
                "project": "Alpha",
                "limit": 5,
                "include_quarantine": true
            }),
        )
        .await,
    );
    assert_eq!(
        titles(&alpha_all),
        vec!["Alpha Deployment Plan", "Quarantine Deployment Plan"]
    );

    // Cite stays exact source/source_id lookup; misses keep the existing text.
    let cite = call(
        brain,
        "cite",
        json!({"source": "teamdocs", "source_id": "runbook/alpha"}),
    )
    .await;
    let citation: Citation = serde_json::from_str(text_of(&cite)).expect("citation JSON");
    assert_eq!(citation.source, "teamdocs");
    assert_eq!(citation.source_id, "runbook/alpha");
    assert_eq!(citation.title, "Alpha Deployment Plan");

    let miss = call(
        brain,
        "cite",
        json!({"source": "agent", "source_id": "missing"}),
    )
    .await;
    assert!(text_of(&miss).contains("No atom for agent/missing"));

    // who_knows still aggregates trusted hits by source.
    let entries =
        entries_of(&call(brain, "who_knows", json!({"topic": MARKER, "limit": 10})).await);
    let team = entries
        .iter()
        .find(|e| e.source == "teamdocs")
        .expect("teamdocs aggregate");
    assert_eq!(team.hit_count, 2);
    assert!(team
        .sample_titles
        .iter()
        .any(|t| t == "Alpha Deployment Plan"));
    assert!(team
        .sample_titles
        .iter()
        .any(|t| t == "Beta Deployment Plan"));
    let other = entries
        .iter()
        .find(|e| e.source == "otherdocs")
        .expect("otherdocs aggregate");
    assert_eq!(other.hit_count, 1);
    assert!(entries.iter().all(|e| e
        .sample_titles
        .iter()
        .all(|t| t != "Quarantine Deployment Plan")));
}

#[tokio::test]
async fn mcp_read_paths_use_bloodql_plan_and_fall_back_safely() {
    let real_bin = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("blood/kurultai-core");
    assert!(
        real_bin.is_file(),
        "Blood sidecar binary missing at {}; build it with: cd blood && blood build --release -o kurultai-core",
        real_bin.display()
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let log = dir.path().join("requests.log");
    let wrapper = write_logging_wrapper(dir.path(), &real_bin, &log);
    let (brain, store, _seed_dir) = seed_brain().await;

    // Flag off: all four MCP reads stay on Rust and never spawn the sidecar.
    std::env::set_var("KURULTAI_FEATURE_BLOOD_CORE", "0");
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &wrapper);
    assert_read_semantics(&brain).await;
    assert!(
        !log.exists()
            || fs::read_to_string(&log)
                .expect("log read")
                .trim()
                .is_empty(),
        "flag-off read path must not call the Blood sidecar"
    );

    // Flag on: read-only auth gate rejects before any sidecar dispatch.
    std::env::set_var("KURULTAI_FEATURE_BLOOD_CORE", "1");
    let denied = handle_message(
        &brain,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "promote", "arguments": { "atom_id": "trusted-alpha" } }
        }),
        ToolSurface::ReadOnly,
    )
    .await
    .expect("handle_message")
    .expect("response");
    assert!(denied["error"]["message"]
        .as_str()
        .unwrap_or("")
        .contains("read-only"));
    assert!(
        !log.exists()
            || fs::read_to_string(&log)
                .expect("log read")
                .trim()
                .is_empty(),
        "auth rejection must happen before Blood plan dispatch"
    );

    // Flag on: every read op goes through the typed BloodQL plan with the same
    // trust, project, source, and citation behavior.
    assert_read_semantics(&brain).await;
    let queries = logged_queries(&log);
    for expected in [
        format!("search \"{MARKER}\" limit 5 trusted"),
        format!("search \"{MARKER}\" limit 5 all"),
        format!("recall \"{MARKER}\" project \"alpha\" limit 5 trusted"),
        format!("recall \"{MARKER}\" project \"alpha\" limit 5 all"),
        "cite \"teamdocs/runbook/alpha\" trusted".to_string(),
        "cite \"agent/missing\" trusted".to_string(),
        format!("who_knows \"{MARKER}\" limit 10 trusted"),
    ] {
        assert!(
            queries.iter().any(|q| q == &expected),
            "missing BloodQL plan request {expected:?}; got {queries:?}"
        );
    }
    assert!(
        queries
            .iter()
            .all(|q| !q.to_ascii_lowercase().contains("select ")),
        "no read plan may carry raw SQL: {queries:?}"
    );
    let fts_queries = logged_fts_queries(&log);
    assert!(
        !fts_queries.is_empty(),
        "feature-on MCP reads must dispatch fts_sanitize"
    );
    assert!(
        fts_queries.iter().all(|q| q == MARKER),
        "unexpected fts_sanitize requests: {fts_queries:?}"
    );
    assert!(
        !logged_rrf_requests(&log).is_empty(),
        "feature-on MCP reads must dispatch rrf"
    );

    let ranking_ops = logged_ranking_ops(&log);
    for expected in ["soft_label_boost", "quality_boost"] {
        assert!(
            ranking_ops.iter().any(|op| op == expected),
            "feature-on reads must dispatch {expected}: {ranking_ops:?}"
        );
    }

    // Missing sidecar with the flag on: all four reads fall back to Rust.
    std::env::set_var(
        "KURULTAI_BLOOD_CORE_BIN",
        dir.path().join("missing-blood-core"),
    );
    assert_read_semantics(&brain).await;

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
    let widened = views_of(&call(&brain, "search", json!({"query": MARKER, "limit": 5})).await);
    assert!(mismatch_marker.exists(), "mismatch sidecar must be invoked");
    assert_eq!(titles(&widened).len(), 3);
    assert!(!titles(&widened).contains(&"Quarantine Deployment Plan"));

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
    let raw_sql = views_of(&call(&brain, "search", json!({"query": MARKER, "limit": 5})).await);
    assert!(sql_marker.exists(), "raw-SQL sidecar must be invoked");
    assert_eq!(titles(&raw_sql).len(), 3);
    assert!(!titles(&raw_sql).contains(&"Quarantine Deployment Plan"));
    assert_eq!(store.count().await.expect("store count"), 4);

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
    let entries =
        entries_of(&call(&brain, "who_knows", json!({"topic": MARKER, "limit": 10})).await);
    assert!(reject_marker.exists(), "rejecting sidecar must be invoked");
    assert!(entries
        .iter()
        .any(|e| e.source == "teamdocs" && e.hit_count == 2));

    std::env::remove_var("KURULTAI_FEATURE_BLOOD_CORE");
    std::env::remove_var("KURULTAI_BLOOD_CORE_BIN");
}
