//! Keep Receipts receiving-side acceptance tests.
//!
//! Synthetic receipts only: ensure/import idempotence, privacy guard
//! (secret + verbatim-sized summaries refused, batch still lands),
//! and searchability of imported receipts as collection rows.

use chrono::Utc;
use kurultai::collections::{self, RowQuery};
use kurultai::receipts::{self, ReceiptInput, CONTEXT_TOMBSTONE_SLUG};
use kurultai::store::SqliteVecStore;
use kurultai::write_policy::{WriteContext, WriteTransport};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

static N: AtomicU64 = AtomicU64::new(0);

fn store() -> Arc<SqliteVecStore> {
    let dir = std::env::temp_dir().join(format!(
        "kurultai-keep-receipts-{}-{}-{}",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or(0),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    Arc::new(SqliteVecStore::open(dir.join("store.db"), 4).unwrap())
}

fn ctx() -> WriteContext {
    WriteContext::solo(WriteTransport::Http)
}

fn receipt(id: &str, summary: &str) -> ReceiptInput {
    ReceiptInput {
        id: id.into(),
        summary: summary.into(),
        project: Some("keep-receipts".into()),
        session_id: Some("session-1".into()),
        harness: Some("claude-code".into()),
        kind: Some("user".into()),
        token_count: Some(412),
        content_hash: Some("abcdef0123456789".into()),
        sensitivity: Some("internal".into()),
        superseded_by: None,
        flags: vec![],
        created_at: Some("2026-12-27T00:00:00Z".into()),
    }
}

#[tokio::test]
async fn import_creates_collection_and_is_idempotent_by_receipt_id() {
    let store = store();
    let batch = vec![
        receipt(
            "tsb_01AAAAAAAAAAAAAAAAAAAAAAAA_aaaaaaaaaaaa",
            "Decided: pin budget capped at 60% of compaction budget.",
        ),
        receipt(
            "tsb_01BBBBBBBBBBBBBBBBBBBBBBBB_bbbbbbbbbbbb",
            "Error: decision model rejected 11-level rubric, max is 10.",
        ),
    ];

    let first = receipts::import_receipts(store.as_ref(), None, &ctx(), None, batch.clone())
        .await
        .unwrap();
    assert_eq!(first.collection, CONTEXT_TOMBSTONE_SLUG);
    assert_eq!(first.imported, 2);
    assert!(first.rejected.is_empty());

    // Re-syncing the same receipts updates in place, no duplicates.
    let second = receipts::import_receipts(store.as_ref(), None, &ctx(), None, batch)
        .await
        .unwrap();
    assert_eq!(second.imported, 2);

    let rows = collections::query_rows(
        store.as_ref(),
        CONTEXT_TOMBSTONE_SLUG,
        RowQuery::default(),
        None,
    )
    .await
    .unwrap();
    assert_eq!(rows.total, 2);
    let pin_row = rows
        .rows
        .iter()
        .find(|r| r.row_id.starts_with("tsb_01AAAA"))
        .unwrap();
    assert_eq!(
        pin_row.properties.get("harness").unwrap(),
        "claude-code"
    );
    assert_eq!(pin_row.properties.get("token_count").unwrap(), 412);
    assert!(pin_row.content.contains("pin budget capped"));
}

#[tokio::test]
async fn privacy_guard_rejects_secret_and_verbatim_but_batch_lands() {
    let store = store();
    let mut secret = receipt(
        "tsb_01CCCCCCCCCCCCCCCCCCCCCCCC_cccccccccccc",
        "Receipt for a redaction-gated span.",
    );
    secret.sensitivity = Some("secret".into());
    let verbatim = receipt(
        "tsb_01DDDDDDDDDDDDDDDDDDDDDDDD_dddddddddddd",
        &"span text ".repeat(80),
    );
    let good = receipt(
        "tsb_01EEEEEEEEEEEEEEEEEEEEEEEE_eeeeeeeeeeee",
        "Kept: onboarding skill tunes setup from old chats locally.",
    );

    let report = receipts::import_receipts(
        store.as_ref(),
        None,
        &ctx(),
        None,
        vec![secret, verbatim, good],
    )
    .await
    .unwrap();
    assert_eq!(report.imported, 1);
    assert_eq!(report.rejected.len(), 2);
    assert!(report.rejected[0].reason.contains("never sync"));
    assert!(report.rejected[1].reason.contains("one line"));

    let rows = collections::query_rows(
        store.as_ref(),
        CONTEXT_TOMBSTONE_SLUG,
        RowQuery::default(),
        None,
    )
    .await
    .unwrap();
    assert_eq!(rows.total, 1);
}

#[tokio::test]
async fn ensure_is_idempotent_and_preserves_existing_schema() {
    let store = store();
    let created = receipts::ensure_context_tombstone_collection(store.as_ref())
        .await
        .unwrap();
    let again = receipts::ensure_context_tombstone_collection(store.as_ref())
        .await
        .unwrap();
    assert_eq!(created.slug, again.slug);
    assert_eq!(created.properties.len(), again.properties.len());
    assert_eq!(created.created_at, again.created_at);
}
