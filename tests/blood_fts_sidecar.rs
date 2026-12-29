#![cfg(feature = "blood-core")]

use chrono::Utc;
use kurultai::blood_core::BloodCore;
use kurultai::store::{SearchFilter, SqliteVecStore, Store};
use kurultai::types::{KnowledgeAtom, TrustLane};
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;

fn atom(id: &str, content: &str) -> KnowledgeAtom {
    KnowledgeAtom {
        id: id.into(),
        source: "agent".into(),
        source_id: format!("/{id}"),
        title: "fts test".into(),
        summary: content.into(),
        content: content.into(),
        tags: vec!["ops".into()],
        source_updated_at: Utc::now(),
        indexed_at: Utc::now(),
        metadata: HashMap::new(),
        trust_lane: TrustLane::Trusted,
        ..Default::default()
    }
}

fn write_script(path: &std::path::Path, body: &str) {
    std::fs::write(path, body).expect("write fake sidecar");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake sidecar");
}

async fn hits_for(store: &SqliteVecStore, query: &str) -> Vec<(String, f64)> {
    store
        .fts_search_ids(query, 10, SearchFilter::default())
        .await
        .expect("fts search")
}

#[tokio::test]
async fn fts_sanitizer_uses_blood_when_enabled_and_falls_back() {
    const RAW_QUERY: &str = "the beta?";

    std::env::remove_var("KURULTAI_FEATURE_BLOOD_CORE");
    std::env::remove_var("KURULTAI_BLOOD_CORE_BIN");
    std::env::remove_var("KURULTAI_BLOOD_CORE_TIMEOUT_MS");

    let dir = tempfile::tempdir().expect("tempdir");
    let script = dir.path().join("fake-blood.sh");
    write_script(
        &script,
        r#"#!/bin/sh
cat > "$(dirname "$0")/requests.log"
printf '%s' '{"query":"\"from_sidecar\""}'
"#,
    );

    let store = SqliteVecStore::open(dir.path().join("store.db"), 4).expect("open store");
    store
        .upsert_batch(&[atom("f1", "alpha beta")])
        .await
        .expect("seed atom");

    // The raw query is invalid FTS5; only the Rust sanitizer turns it into "beta".
    std::env::set_var("KURULTAI_FEATURE_BLOOD_CORE", "0");
    let hits = hits_for(&store, RAW_QUERY).await;
    assert_eq!(hits.len(), 1, "flag off must use the Rust sanitizer");
    assert!(
        !dir.path().join("requests.log").exists(),
        "flag off must not spawn the sidecar"
    );

    std::env::set_var("KURULTAI_FEATURE_BLOOD_CORE", "1");
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &script);
    let hits = hits_for(&store, RAW_QUERY).await;
    assert!(
        hits.is_empty(),
        "enabled flag must use the validated query returned by Blood"
    );
    let request = std::fs::read_to_string(dir.path().join("requests.log")).expect("request log");
    let request: serde_json::Value = serde_json::from_str(&request).expect("request JSON");
    assert_eq!(
        request,
        serde_json::json!({"op": "fts_sanitize", "query": RAW_QUERY})
    );

    std::env::set_var("KURULTAI_BLOOD_CORE_TIMEOUT_MS", "not-a-number");
    let hits = hits_for(&store, RAW_QUERY).await;
    assert_eq!(
        hits.len(),
        1,
        "invalid timeout config must fall back to Rust"
    );

    std::env::remove_var("KURULTAI_BLOOD_CORE_TIMEOUT_MS");
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", dir.path().join("missing-bin"));
    let hits = hits_for(&store, RAW_QUERY).await;
    assert_eq!(hits.len(), 1, "missing sidecar must fall back to Rust");

    let bad_script = dir.path().join("bad-blood.sh");
    write_script(
        &bad_script,
        "#!/bin/sh\ncat >/dev/null\nprintf '%s' '{\"wrong\":1}'\n",
    );
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &bad_script);
    let hits = hits_for(&store, RAW_QUERY).await;
    assert_eq!(
        hits.len(),
        1,
        "malformed sidecar output must fall back to Rust"
    );

    let invalid_syntax_script = dir.path().join("invalid-syntax.sh");
    write_script(
        &invalid_syntax_script,
        r#"#!/bin/sh
cat >/dev/null
printf '%s' '{"query":"\"unterminated"}'
"#,
    );
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &invalid_syntax_script);
    let hits = hits_for(&store, RAW_QUERY).await;
    assert_eq!(
        hits.len(),
        1,
        "invalid FTS5 syntax from the sidecar must fall back to Rust"
    );

    let operator_script = dir.path().join("operator.sh");
    write_script(
        &operator_script,
        r#"#!/bin/sh
cat >/dev/null
printf '%s' '{"query":"beta OR alpha"}'
"#,
    );
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &operator_script);
    let hits = hits_for(&store, RAW_QUERY).await;
    assert_eq!(
        hits.len(),
        1,
        "unquoted FTS5 operators from the sidecar must fall back to Rust"
    );

    let empty_script = dir.path().join("empty.sh");
    write_script(
        &empty_script,
        "#!/bin/sh\ncat >/dev/null\nprintf '%s' '{\"query\":\"\"}'\n",
    );
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &empty_script);
    let hits = hits_for(&store, RAW_QUERY).await;
    assert!(
        hits.is_empty(),
        "empty sanitized query is valid and matches nothing"
    );

    std::env::remove_var("KURULTAI_FEATURE_BLOOD_CORE");
    std::env::remove_var("KURULTAI_BLOOD_CORE_BIN");
}

#[tokio::test]
async fn real_blood_sanitizes_unicode_whitespace() {
    let path = kurultai::blood_core::default_binary_path();
    assert!(
        path.is_file(),
        "Blood sidecar binary missing at {}; build it with: cd blood && blood build --release -o kurultai-core",
        path.display()
    );
    let core = BloodCore::new(path);
    for raw in [
        "database\u{3000}migration",
        "database\u{00a0}migration",
        "database\u{000b}migration",
        "database\u{2028}migration",
    ] {
        assert_eq!(
            core.fts_sanitize(raw).await.expect("fts sanitize"),
            "\"database\" \"migration\"",
            "raw query: {raw:?}"
        );
    }
    assert_eq!(
        core.fts_sanitize("the beta?").await.expect("fts sanitize"),
        "\"beta\""
    );
}
