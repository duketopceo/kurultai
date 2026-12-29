#![cfg(feature = "blood-core")]

use chrono::Utc;
use kurultai::blood_core::{
    evaluate_gate_via_store, BloodCore, BloodCoreError, BloodQlError, BloodQlOp, BloodQlPlan,
    BloodQlResult,
};
use kurultai::quality::gate::{apply_gate, evaluate as rust_gate, GateOutcome};
use kurultai::store::{SqliteVecStore, Store};
use kurultai::types::{KnowledgeAtom, TrustLane};
use std::collections::HashMap;

fn test_core() -> BloodCore {
    let path = kurultai::blood_core::default_binary_path();
    assert!(
        path.is_file(),
        "Blood sidecar binary missing at {}; build it with: cd blood && blood build --release -o kurultai-core",
        path.display()
    );
    BloodCore::new(path)
}

fn atom(id: &str, content: &str) -> KnowledgeAtom {
    KnowledgeAtom {
        id: id.into(),
        source: "agent".into(),
        source_id: format!("/{id}"),
        title: "test".into(),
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
async fn typed_plan_matches_sidecar_contract() {
    let core = test_core();

    let parsed = core
        .plan("search \"kurultai deploy\" project Team-A limit 5 tags ops,release all")
        .await
        .expect("valid search plan");
    assert_eq!(
        parsed,
        BloodQlResult::Plan(BloodQlPlan {
            op: BloodQlOp::Search,
            query: "kurultai deploy".into(),
            project: Some("team-a".into()),
            limit: 5,
            trusted_only: false,
            tags: vec!["ops".into(), "release".into()],
        })
    );

    let cite = core
        .plan("cite 'some quote' project Default")
        .await
        .expect("valid cite plan");
    assert_eq!(
        cite,
        BloodQlResult::Plan(BloodQlPlan {
            op: BloodQlOp::Cite,
            query: "some quote".into(),
            project: Some("default".into()),
            limit: 1,
            trusted_only: true,
            tags: vec![],
        })
    );

    let rejected = core
        .plan("cite foo limit 2")
        .await
        .expect("sidecar response");
    match rejected {
        BloodQlResult::Rejected(err) => {
            assert_eq!(
                err,
                BloodQlError {
                    code: "unsupported_clause".into(),
                    message: "limit is not supported for cite".into(),
                }
            );
        }
        BloodQlResult::Plan(plan) => panic!("expected rejection, got {plan:?}"),
    }
}

#[tokio::test]
async fn blood_gate_preserves_rust_store_and_matches_gate() {
    let core = test_core();
    let dir = tempfile::tempdir().expect("tempdir");
    let store = SqliteVecStore::open(dir.path().join("store.db"), 4).expect("open store");

    let body = long_body("blood gate unique");
    let mut first = atom("a1", &body);
    apply_gate(&mut first, GateOutcome::Trusted);
    store.upsert(&first).await.expect("upsert trusted atom");
    assert_eq!(store.count().await.expect("count"), 1);

    let rust_same = rust_gate(&store as &dyn Store, &first)
        .await
        .expect("Rust gate same id");
    let blood_same = evaluate_gate_via_store(&core, &store, &first)
        .await
        .expect("Blood gate same id");
    assert_eq!(rust_same, GateOutcome::Trusted);
    assert_eq!(blood_same, GateOutcome::Trusted);

    let duplicate = atom("a2", &body);
    let rust_dup = rust_gate(&store as &dyn Store, &duplicate)
        .await
        .expect("Rust gate duplicate");
    let blood_dup = evaluate_gate_via_store(&core, &store, &duplicate)
        .await
        .expect("Blood gate duplicate");
    assert_eq!(rust_dup, blood_dup);
    match &blood_dup {
        GateOutcome::Quarantine { reason } => assert_eq!(reason, "exact_duplicate:a1"),
        GateOutcome::Trusted => panic!("expected duplicate quarantine"),
    }

    let fresh = atom("a3", &long_body("completely new body"));
    let rust_fresh = rust_gate(&store as &dyn Store, &fresh)
        .await
        .expect("Rust gate fresh");
    let blood_fresh = evaluate_gate_via_store(&core, &store, &fresh)
        .await
        .expect("Blood gate fresh");
    assert_eq!(rust_fresh, GateOutcome::Trusted);
    assert_eq!(blood_fresh, GateOutcome::Trusted);

    let direct = core.gate(&fresh, &[]).await.expect("direct gate fresh");
    assert_eq!(direct, GateOutcome::Trusted);
    let direct_dup = core
        .gate(&duplicate, std::slice::from_ref(&first))
        .await
        .expect("direct gate duplicate");
    assert_eq!(direct_dup, blood_dup);

    assert_eq!(
        store.count().await.expect("count after Blood gates"),
        1,
        "sidecar gate evaluation must not write to Rust storage"
    );
}

#[tokio::test]
async fn missing_binary_reports_unavailable() {
    let dir = tempfile::tempdir().expect("tempdir");
    let core = BloodCore::new(dir.path().join("does-not-exist"));

    let err = core
        .plan("search foo")
        .await
        .expect_err("missing binary must fail plan");
    assert!(
        matches!(err, BloodCoreError::Unavailable { .. }),
        "unexpected error: {err:?}"
    );

    let err = core
        .gate(&atom("x", "tiny"), &[])
        .await
        .expect_err("missing binary must fail gate");
    assert!(
        matches!(err, BloodCoreError::Unavailable { .. }),
        "unexpected error: {err:?}"
    );
}

#[test]
fn feature_is_default_off() {
    let spec = kurultai::features::ALL
        .iter()
        .find(|f| f.id == kurultai::blood_core::FEATURE_ID)
        .expect("blood_core feature spec");
    assert!(!spec.default_on);
    assert_eq!(spec.since, "0.5.2");
}
