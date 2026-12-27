//! Keep Receipts receiving side: tombstone receipts as a typed collection.
//!
//! Keep Receipts (duketopceo/jev-compact) compacts agent context by keeping
//! load-bearing spans verbatim, replacing the rest with one-line tombstone
//! receipts, and restoring verbatim text on demand through its own MCP
//! server. This module lets those receipts sync into kurultai so they are
//! searchable in the brain: "what did we decide three sessions ago" finds
//! the receipt, and restore stays a second hop back to Keep Receipts.
//!
//! Privacy contract, enforced here and not just documented:
//! - Receipts only. The import shape has no verbatim field, and unknown
//!   fields are rejected, so a buggy exporter cannot smuggle span text in.
//! - `sensitivity = "secret"` receipts are refused. Redaction-gated spans
//!   never sync; their receipts stay local to Keep Receipts.
//! - Summaries are capped at [`MAX_SUMMARY_CHARS`]: a receipt is one line,
//!   not a transcript chunk.
//!
//! Rows are ordinary collection rows (`collection:context_tombstone`), so
//! they reuse FTS/vector search, visibility, trust lanes, and export.
//! Sync is file/HTTP first: `POST /api/collections/context_tombstone/receipts/import`
//! with `{"receipts": [...]}`. Re-import is idempotent by receipt id.

use crate::collections::{
    self, Collection, CollectionsError, PropertyDef, PropertyType, RowInput,
};
use crate::embed::Embedder;
use crate::store::Store;
use crate::write_policy::WriteContext;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// Collection slug receipts land in.
pub const CONTEXT_TOMBSTONE_SLUG: &str = "context_tombstone";
/// A receipt summary is one line. Anything longer is verbatim text trying
/// to move in, and is refused.
pub const MAX_SUMMARY_CHARS: usize = 500;
/// Upper bound on one import batch. Exporters chunk larger syncs.
pub const MAX_IMPORT_BATCH: usize = 1_000;

/// One tombstone receipt as exported by Keep Receipts.
///
/// Mirrors the Keep Receipts store receipt shape. There is deliberately
/// no `verbatim` field; `deny_unknown_fields` makes an exporter that
/// tries to send one fail loudly instead of leaking span text.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptInput {
    /// Unguessable tombstone id from Keep Receipts (restore pointer).
    pub id: String,
    /// One-line receipt summary. This is the searchable text.
    pub summary: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    /// Harness the span came from (claude-code, opencode, codex, ...).
    #[serde(default)]
    pub harness: Option<String>,
    /// Span kind (user, assistant, tool, error, ...).
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub token_count: Option<u64>,
    #[serde(default)]
    pub content_hash: Option<String>,
    /// public | internal | sensitive. `secret` is refused at import.
    #[serde(default)]
    pub sensitivity: Option<String>,
    /// Receipt id that replaced this span's fact, when known.
    #[serde(default)]
    pub superseded_by: Option<String>,
    /// Quality flag types raised for this span at compaction time.
    #[serde(default)]
    pub flags: Vec<String>,
    /// RFC3339 creation time from Keep Receipts.
    #[serde(default)]
    pub created_at: Option<String>,
}

/// Per-receipt rejection inside an import report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReceiptRejection {
    pub id: String,
    pub reason: String,
}

/// Outcome of one [`import_receipts`] batch. Partial success is normal:
/// good receipts land, bad ones are named with reasons.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReceiptImportReport {
    pub collection: String,
    pub imported: usize,
    pub rejected: Vec<ReceiptRejection>,
}

fn prop(name: &str, kind: PropertyType) -> PropertyDef {
    PropertyDef {
        name: name.into(),
        kind,
        options: None,
        relation_collection: None,
    }
}

fn select(name: &str, options: &[&str]) -> PropertyDef {
    PropertyDef {
        name: name.into(),
        kind: PropertyType::Select,
        options: Some(options.iter().map(|o| o.to_string()).collect()),
        relation_collection: None,
    }
}

/// The `context_tombstone` collection schema.
///
/// `sensitivity` has no `secret` option on purpose: secret receipts are
/// refused before they reach row validation, and the schema is a second
/// line of defense if a row is written through the generic routes.
pub fn context_tombstone_collection() -> Collection {
    Collection {
        slug: CONTEXT_TOMBSTONE_SLUG.into(),
        name: "Context Tombstones".into(),
        description: "Keep Receipts tombstone receipts: one-line summaries of compacted \
                      agent context. Search finds the receipt; verbatim restore is a \
                      second hop via the Keep Receipts MCP server. Receipts only, \
                      never verbatim span text."
            .into(),
        properties: vec![
            prop("receipt_id", PropertyType::Text),
            prop("project", PropertyType::Text),
            prop("session_id", PropertyType::Text),
            prop("harness", PropertyType::Text),
            prop("kind", PropertyType::Text),
            prop("token_count", PropertyType::Number),
            prop("content_hash", PropertyType::Text),
            select("sensitivity", &["public", "internal", "sensitive"]),
            prop("superseded_by", PropertyType::Text),
            prop("flags", PropertyType::MultiSelect),
            prop("receipt_created_at", PropertyType::Date),
        ],
        created_at: String::new(),
        updated_at: String::new(),
    }
}

/// Create the `context_tombstone` collection if absent; return the
/// existing one untouched if present. Idempotent, so exporters can call
/// import without a setup step, and a user-narrowed schema is never
/// silently overwritten.
pub async fn ensure_context_tombstone_collection(
    store: &dyn Store,
) -> Result<Collection, CollectionsError> {
    if let Some(existing) = collections::get_collection(store, CONTEXT_TOMBSTONE_SLUG).await? {
        return Ok(existing);
    }
    match collections::create_collection(store, context_tombstone_collection()).await {
        Ok(created) => Ok(created),
        // Lost a create race: the collection exists now, which is all
        // ensure promises.
        Err(CollectionsError::Conflict(_)) => {
            collections::get_collection(store, CONTEXT_TOMBSTONE_SLUG)
                .await?
                .ok_or_else(|| {
                    CollectionsError::Conflict(format!(
                        "collection '{CONTEXT_TOMBSTONE_SLUG}' already exists"
                    ))
                })
        }
        Err(e) => Err(e),
    }
}

/// Validate one receipt against the privacy contract. Returns the
/// rejection reason, or `None` when the receipt may sync.
pub fn receipt_rejection(receipt: &ReceiptInput) -> Option<String> {
    let id = receipt.id.trim();
    if id.is_empty() || id.chars().count() > 200 || id.chars().any(char::is_whitespace) {
        return Some("receipt id must be 1-200 characters without whitespace".into());
    }
    let summary = receipt.summary.trim();
    if summary.is_empty() {
        return Some("receipt summary must not be empty".into());
    }
    if summary.chars().count() > MAX_SUMMARY_CHARS {
        return Some(format!(
            "receipt summary is {} characters; receipts are one line \
             (max {MAX_SUMMARY_CHARS}), verbatim text does not sync",
            summary.chars().count()
        ));
    }
    if let Some(sensitivity) = receipt.sensitivity.as_deref() {
        match sensitivity.trim().to_ascii_lowercase().as_str() {
            "public" | "internal" | "sensitive" => {}
            "secret" => {
                return Some(
                    "sensitivity 'secret' receipts never sync; they stay local \
                     to Keep Receipts"
                        .into(),
                )
            }
            other => {
                return Some(format!(
                    "unknown sensitivity '{other}' (expected public, internal, or sensitive)"
                ))
            }
        }
    }
    None
}

fn receipt_properties(receipt: &ReceiptInput) -> Map<String, Value> {
    let mut props = Map::new();
    props.insert("receipt_id".into(), json!(receipt.id.trim()));
    let mut put_text = |name: &str, value: &Option<String>| {
        if let Some(v) = value.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            props.insert(name.into(), json!(v));
        }
    };
    put_text("project", &receipt.project);
    put_text("session_id", &receipt.session_id);
    put_text("harness", &receipt.harness);
    put_text("kind", &receipt.kind);
    put_text("content_hash", &receipt.content_hash);
    put_text("superseded_by", &receipt.superseded_by);
    put_text("receipt_created_at", &receipt.created_at);
    if let Some(sensitivity) = receipt
        .sensitivity
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    {
        props.insert("sensitivity".into(), json!(sensitivity));
    }
    if let Some(token_count) = receipt.token_count {
        props.insert("token_count".into(), json!(token_count));
    }
    let flags: Vec<String> = receipt
        .flags
        .iter()
        .map(|f| f.trim().to_string())
        .filter(|f| !f.is_empty())
        .collect();
    if !flags.is_empty() {
        props.insert("flags".into(), json!(flags));
    }
    props
}

/// Import a batch of receipts into `context_tombstone`, creating the
/// collection on first use. Idempotent by receipt id: re-syncing the
/// same receipts updates rows in place instead of duplicating them.
///
/// Privacy-rejected receipts and row-validation failures are collected
/// in the report; the rest of the batch still lands.
pub async fn import_receipts(
    store: &dyn Store,
    embedder: Option<&dyn Embedder>,
    ctx: &WriteContext,
    hub_team_id: Option<&str>,
    receipts: Vec<ReceiptInput>,
) -> Result<ReceiptImportReport, CollectionsError> {
    if receipts.len() > MAX_IMPORT_BATCH {
        return Err(CollectionsError::Validation(format!(
            "receipt import batch is {} receipts; max is {MAX_IMPORT_BATCH}, chunk the sync",
            receipts.len()
        )));
    }
    ensure_context_tombstone_collection(store).await?;
    let mut report = ReceiptImportReport {
        collection: CONTEXT_TOMBSTONE_SLUG.into(),
        imported: 0,
        rejected: Vec::new(),
    };
    for receipt in &receipts {
        if let Some(reason) = receipt_rejection(receipt) {
            report.rejected.push(ReceiptRejection {
                id: receipt.id.clone(),
                reason,
            });
            continue;
        }
        let summary = receipt.summary.trim().to_string();
        let title: String = summary.chars().take(300).collect();
        let input = RowInput {
            row_id: receipt.id.trim().to_string(),
            title,
            properties: receipt_properties(receipt),
            // Searchable content is the receipt line plus typed
            // properties (build_content would do the same); setting it
            // explicitly keeps the summary first for FTS snippets.
            content: Some(summary),
            tags: Some(vec!["keep-receipts".into()]),
            visibility: None,
        };
        match collections::upsert_row(
            store,
            embedder,
            ctx,
            hub_team_id,
            CONTEXT_TOMBSTONE_SLUG,
            input,
        )
        .await
        {
            Ok(_) => report.imported += 1,
            Err(e) => report.rejected.push(ReceiptRejection {
                id: receipt.id.clone(),
                reason: e.to_string(),
            }),
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receipt() -> ReceiptInput {
        ReceiptInput {
            id: "tsb_01TESTRECEIPT0000000000_abcdef012345".into(),
            summary: "Decided: pin budget capped at 60% of compaction budget.".into(),
            project: Some("keep-receipts".into()),
            session_id: Some("session-1".into()),
            harness: Some("claude-code".into()),
            kind: Some("user".into()),
            token_count: Some(412),
            content_hash: Some("abcdef0123456789".into()),
            sensitivity: Some("internal".into()),
            superseded_by: None,
            flags: vec!["pin_overflow".into()],
            created_at: Some("2026-12-27T00:00:00Z".into()),
        }
    }

    #[test]
    fn schema_is_valid_and_has_no_secret_option() {
        let schema = context_tombstone_collection();
        collections::validate_collection(&schema).unwrap();
        let sensitivity = schema
            .properties
            .iter()
            .find(|p| p.name == "sensitivity")
            .unwrap();
        assert!(!sensitivity
            .options
            .as_ref()
            .unwrap()
            .iter()
            .any(|o| o == "secret"));
    }

    #[test]
    fn privacy_guard_rejects_secret_and_verbatim_sized_summaries() {
        assert!(receipt_rejection(&receipt()).is_none());

        let mut secret = receipt();
        secret.sensitivity = Some("secret".into());
        assert!(receipt_rejection(&secret).unwrap().contains("never sync"));

        let mut verbatim = receipt();
        verbatim.summary = "x".repeat(MAX_SUMMARY_CHARS + 1);
        assert!(receipt_rejection(&verbatim).unwrap().contains("one line"));
    }

    #[test]
    fn import_shape_rejects_verbatim_field() {
        let raw = json!({
            "id": "tsb_x",
            "summary": "one line",
            "verbatim": "the whole span text"
        });
        assert!(serde_json::from_value::<ReceiptInput>(raw).is_err());
    }
}
