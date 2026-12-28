//! Which stored rows of a folder source a full scan may remove, and which must
//! stay (#607). Pure planning; the pipeline applies it.

use crate::connectors::{DeletionBlock, Manifest};
use crate::error::{KurultaiError, Result};
use crate::store::{SourceRow, Store};
use crate::types::{SourceConfig, SourceKind};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};

/// Refusal floor: this many absent documents never trips the percentage cap.
const ABSENT_FLOOR: usize = 20;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReconcileMode {
    /// Absent rows are removed by the replacement itself, as before.
    #[default]
    Off,
    /// As `Off`, and record what `Apply` would have done.
    Report,
    /// Mark absent rows pending, and purge them to the archive once confirmed.
    Apply,
}

impl ReconcileMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Report => "report",
            Self::Apply => "apply",
        }
    }

    /// The `reconcile` key of a source config.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "report" => Some(Self::Report),
            "apply" => Some(Self::Apply),
            _ => None,
        }
    }

    /// The mode of a configured source. Folder sources list everything, so
    /// they report by default on a local store; a shared Postgres store and a
    /// Partial source default to off.
    pub fn for_source(source: &SourceConfig, shared_store: bool) -> Result<Self> {
        if let Some(value) = source.extra.get("reconcile") {
            return Self::parse(value).ok_or_else(|| {
                KurultaiError::config(format!(
                    "source '{}': reconcile must be \"off\", \"report\" or \"apply\", got {value:?}",
                    source.name
                ))
            });
        }
        let folder = matches!(
            source.kind,
            SourceKind::Markdown | SourceKind::Json | SourceKind::GitHub
        );
        Ok(if folder && !shared_store {
            Self::Report
        } else {
            Self::Off
        })
    }
}

/// Per-source reconcile settings. The default changes nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct ReconcileSettings {
    pub mode: ReconcileMode,
    /// Skip the mass-removal caps for this source.
    pub allow_mass_delete: bool,
    /// Scan time to use instead of the clock.
    pub now: Option<DateTime<Utc>>,
}

/// A refusal that stands until those files are back or removal is allowed, so
/// that files added afterwards cannot dilute it below the caps.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hold {
    /// Stored documents when it was refused.
    pub documents: usize,
    /// The documents that were absent then.
    pub paths: BTreeSet<String>,
}

/// What a reconcile saw and did.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ReconcileReport {
    pub mode: ReconcileMode,
    pub at: DateTime<Utc>,
    /// Why nothing may be removed, if nothing may.
    pub blocked: Option<String>,
    /// The absent share is above the caps.
    pub refused: bool,
    pub documents: usize,
    pub absent_documents: usize,
    /// Carried from one report to the next while a refusal stands.
    pub held: Option<Hold>,
    /// Atoms marked pending; in report mode, atoms that would be.
    pub marked: usize,
    pub purged: usize,
    /// A step after the index failed; nothing further was removed.
    pub error: Option<String>,
}

/// What a full index would do to one source, computed without writing.
#[derive(Debug, Clone)]
pub struct Preview {
    pub report: ReconcileReport,
    /// Rows the replacement itself would delete now, without archiving them.
    pub would_remove: usize,
    /// Rows the confirming rule would move to the archive.
    pub would_purge: u64,
    /// Rows held over from apply mode that the current mode leaves in place.
    pub kept: usize,
    /// The full index would refuse this scan outright.
    pub refused_empty: bool,
}

/// Reconcile state of one source, as `status` shows it.
#[derive(Debug, Clone, Serialize)]
pub struct SourceReconcile {
    pub source: String,
    pub mode: ReconcileMode,
    /// Atoms marked and not yet purged.
    pub pending: u64,
    /// Absent documents apply mode is holding on to.
    pub kept_documents: usize,
    pub archived: u64,
    pub last: Option<LastReport>,
}

/// The last recorded report, without file paths or error text.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastReport {
    pub mode: String,
    pub at: DateTime<Utc>,
    /// Name of the reason only.
    pub blocked: Option<String>,
    pub refused: bool,
    pub documents: usize,
    pub absent_documents: usize,
    /// Documents named by a standing refusal.
    pub held_documents: usize,
    pub marked: usize,
    pub purged: usize,
    pub failed: bool,
    /// For the local CLI only.
    #[serde(skip)]
    pub error: Option<String>,
}

/// The paths apply mode is holding on to.
pub(crate) async fn kept_paths(store: &dyn Store, source: &str) -> Result<BTreeSet<String>> {
    let Some(json) = store.reconcile_kept(source).await? else {
        return Ok(BTreeSet::new());
    };
    serde_json::from_str(&json)
        .map_err(|e| KurultaiError::Store(format!("reconcile kept paths: {e}")))
}

/// Rows apply mode held on to, which a replacement in another mode must not
/// delete: still marked, or of a kept path, and with no file in this scan.
pub(crate) fn retained(
    rows: &[SourceRow],
    manifest: Option<&Manifest>,
    incoming: &HashSet<String>,
    pending: &HashSet<String>,
    kept: &BTreeSet<String>,
) -> HashSet<String> {
    rows.iter()
        .filter(|row| !incoming.contains(&row.id))
        .filter(|row| {
            let path = row.rel_path.as_deref();
            let present =
                path.is_some_and(|p| manifest.is_some_and(|m| m.present_paths.contains(p)));
            !present && (pending.contains(&row.id) || path.is_some_and(|p| kept.contains(p)))
        })
        .map(|row| row.id.clone())
        .collect()
}

/// Forget what apply mode held on to for `source`: the next full index in
/// `off` or `report` removes those rows without archiving them. Returns how
/// many marks were dropped.
pub async fn clear(store: &dyn Store, source: &str) -> Result<usize> {
    let ids: Vec<String> = store
        .source_rows(source)
        .await?
        .into_iter()
        .map(|row| row.id)
        .collect();
    let cleared = store.clear_pending_removal(&ids).await?.len();
    store.record_reconcile_kept(source, "[]").await?;
    Ok(cleared)
}

/// The reconcile state of each of `modes`.
pub async fn overview(
    store: &dyn Store,
    modes: &[(String, ReconcileMode)],
) -> Result<Vec<SourceReconcile>> {
    let mut out = Vec::with_capacity(modes.len());
    for (source, mode) in modes {
        let (pending, archived) = store.reconcile_counts(source).await?;
        let last = match store.reconcile_status(source).await? {
            Some(json) => Some(last_report(&json)?),
            None => None,
        };
        out.push(SourceReconcile {
            source: source.clone(),
            mode: *mode,
            pending,
            kept_documents: kept_paths(store, source).await?.len(),
            archived,
            last,
        });
    }
    Ok(out)
}

fn last_report(json: &str) -> Result<LastReport> {
    #[derive(Deserialize)]
    struct Recorded {
        mode: String,
        at: DateTime<Utc>,
        blocked: Option<String>,
        refused: bool,
        documents: usize,
        absent_documents: usize,
        held: Option<Hold>,
        marked: usize,
        purged: usize,
        error: Option<String>,
    }
    let r: Recorded = serde_json::from_str(json)
        .map_err(|e| KurultaiError::Store(format!("reconcile status: {e}")))?;
    Ok(LastReport {
        mode: r.mode,
        at: r.at,
        blocked: r.blocked.as_deref().map(block_name),
        refused: r.refused,
        documents: r.documents,
        absent_documents: r.absent_documents,
        held_documents: r.held.map_or(0, |h| h.paths.len()),
        marked: r.marked,
        purged: r.purged,
        failed: r.error.is_some(),
        error: r.error,
    })
}

/// A recorded block without its details, which name paths on disk.
fn block_name(recorded: &str) -> String {
    recorded
        .split(|c: char| !c.is_ascii_alphanumeric())
        .next()
        .unwrap_or_default()
        .to_string()
}

#[derive(Debug, Default)]
pub(crate) struct Plan {
    /// Rows the replacement may delete: chunks a file read in full no longer has.
    pub removable: HashSet<String>,
    /// Kept rows whose file this scan did not see.
    pub absent: HashSet<String>,
    /// The files of `absent`, which apply mode records as kept.
    pub absent_paths: BTreeSet<String>,
    /// Those to mark pending: all of `absent`, or none when blocked or refused.
    pub missing: HashSet<String>,
    /// Rows whose file is there, whose pending mark must go.
    pub seen_again: Vec<String>,
    /// Kept rows that are not absent; they still hold their content.
    pub standing: HashSet<String>,
    pub report: ReconcileReport,
}

/// Whether `absent` of `total` documents is too much to remove unasked.
fn over_cap(absent: usize, total: usize) -> bool {
    absent > 0 && (absent * 2 >= total || (absent > ABSENT_FLOOR && absent * 10 > total))
}

/// `incoming` are the ids this scan produced. Rows indexed since
/// `scan_started` were written by someone else and are left alone.
pub(crate) fn plan(
    rows: &[SourceRow],
    manifest: &Manifest,
    incoming: &HashSet<String>,
    scan_started: DateTime<Utc>,
    block: Option<&DeletionBlock>,
    allow_mass_delete: bool,
    held: Option<Hold>,
) -> Plan {
    let mut plan = Plan::default();
    let mut documents = HashSet::new();
    let mut absent = HashSet::new();
    let mut candidates = Vec::new();
    for row in rows {
        let newer = row.indexed_at >= scan_started;
        // A restored row stays until its file is back and rewrites it.
        let path = row.rel_path.as_deref().filter(|_| !row.restored);
        if let Some(path) = path.filter(|_| !newer) {
            documents.insert(path);
        }
        if incoming.contains(&row.id) {
            continue;
        }
        match path {
            Some(path) if manifest.present_paths.contains(path) => {
                plan.seen_again.push(row.id.clone());
                if block.is_none() {
                    plan.removable.insert(row.id.clone());
                }
            }
            Some(path) if manifest.is_skipped(path) => {
                plan.seen_again.push(row.id.clone());
                plan.standing.insert(row.id.clone());
            }
            Some(path) if !newer => {
                absent.insert(path);
                candidates.push(row.id.clone());
            }
            _ => {
                plan.standing.insert(row.id.clone());
            }
        }
    }
    let still_held = held.as_ref().is_some_and(|h| {
        let gone = h.paths.iter().filter(|p| absent.contains(p.as_str()));
        over_cap(gone.count(), h.documents)
    });
    let over = over_cap(absent.len(), documents.len());
    let refused = block.is_none() && !allow_mass_delete && (over || still_held);
    let held = match () {
        _ if allow_mass_delete => None,
        // A blocked scan says nothing about what is gone.
        _ if block.is_some() || still_held => held,
        _ if over => Some(Hold {
            documents: documents.len(),
            paths: absent.iter().map(|p| p.to_string()).collect(),
        }),
        _ => None,
    };
    plan.absent = candidates.into_iter().collect();
    plan.absent_paths = absent.iter().map(|p| p.to_string()).collect();
    if block.is_none() && !refused {
        plan.missing = plan.absent.clone();
    }
    plan.report = ReconcileReport {
        at: scan_started,
        blocked: block.map(|b| format!("{b:?}")),
        refused,
        documents: documents.len(),
        absent_documents: absent.len(),
        held,
        marked: plan.missing.len(),
        ..Default::default()
    };
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_are_ten_percent_above_a_floor_of_twenty_or_half() {
        assert!(!over_cap(0, 0));
        assert!(!over_cap(20, 100));
        assert!(over_cap(21, 100));
        assert!(!over_cap(100, 1000));
        assert!(over_cap(101, 1000));
        assert!(over_cap(1, 2));
        assert!(over_cap(5, 10));
        assert!(!over_cap(4, 10));
    }
}
