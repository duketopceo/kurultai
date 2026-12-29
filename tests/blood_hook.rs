#![cfg(feature = "blood-core")]

use chrono::Utc;
use kurultai::quality::gate::{evaluate, GateOutcome};
use kurultai::store::{SqliteVecStore, Store};
use kurultai::types::{KnowledgeAtom, TrustLane};
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;

fn atom(id: &str, content: &str) -> KnowledgeAtom {
    KnowledgeAtom {
        id: id.into(),
        source: "agent".into(),
        source_id: format!("/{id}"),
        title: "hook test".into(),
        summary: content.chars().take(80).collect(),
        content: content.into(),
        tags: vec!["ops".into()],
        soft_labels: vec![],
        source_updated_at: Utc::now(),
        indexed_at: Utc::now(),
        metadata: HashMap::new(),
        trust_lane: TrustLane::Trusted,
        ..Default::default()
    }
}

fn long_body(seed: &str) -> String {
    format!(
        "{seed} — detailed operational notes about deployments, migrations, \
         rollbacks, checksums, and verification steps for the production cluster."
    )
}

#[tokio::test]
async fn runtime_flag_dispatches_to_blood_and_falls_back_to_rust() {
    let dir = tempfile::tempdir().expect("tempdir");
    let script = dir.path().join("fake-blood.sh");
    std::fs::write(
        &script,
        r#"#!/bin/sh
cat >/dev/null
printf '%s' '{"outcome":"quarantine","reason":"from_sidecar"}'
"#,
    )
    .expect("write fake sidecar");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake sidecar");

    let store = SqliteVecStore::open(dir.path().join("store.db"), 4).expect("open store");
    let body = long_body("runtime flag unique");
    let a = atom("h1", &body);

    std::env::set_var("KURULTAI_FEATURE_BLOOD_CORE", "1");
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &script);
    let out = evaluate(&store as &dyn Store, &a)
        .await
        .expect("gate via fake sidecar");
    assert_eq!(
        out,
        GateOutcome::Quarantine {
            reason: "from_sidecar".into()
        },
        "runtime flag on must dispatch to the Blood sidecar"
    );
    assert_eq!(
        store.count().await.expect("count after fake sidecar"),
        0,
        "sidecar dispatch must not write to Rust storage"
    );

    std::env::set_var("KURULTAI_FEATURE_BLOOD_CORE", "0");
    let out = evaluate(&store as &dyn Store, &a)
        .await
        .expect("gate with flag off");
    assert_eq!(
        out,
        GateOutcome::Trusted,
        "runtime flag off must stay on the Rust gate path"
    );

    std::env::set_var("KURULTAI_FEATURE_BLOOD_CORE", "1");
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", dir.path().join("missing-bin"));
    let out = evaluate(&store as &dyn Store, &a)
        .await
        .expect("gate with missing sidecar");
    assert_eq!(
        out,
        GateOutcome::Trusted,
        "missing sidecar must fall back to the Rust gate"
    );
    assert_eq!(
        store.count().await.expect("count after fallback"),
        0,
        "fallback gate must not write to Rust storage"
    );

    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &script);
    std::env::set_var("KURULTAI_BLOOD_CORE_TIMEOUT_MS", "not-a-number");
    let out = evaluate(&store as &dyn Store, &a)
        .await
        .expect("gate with invalid timeout config");
    assert_eq!(
        out,
        GateOutcome::Trusted,
        "invalid timeout config must fall back to the Rust gate"
    );
    assert_eq!(
        store
            .count()
            .await
            .expect("count after invalid timeout fallback"),
        0,
        "invalid timeout fallback must not write to Rust storage"
    );
}
