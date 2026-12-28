//! Which stored rows of a folder source a full scan may remove, and which must
//! stay (#607). Pure planning; the pipeline applies it.

use crate::connectors::{DeletionBlock, Manifest};
use crate::store::SourceRow;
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

#[derive(Debug, Default)]
pub(crate) struct Plan {
    /// Rows the replacement may delete: chunks a file read in full no longer has.
    pub removable: HashSet<String>,
    /// Kept rows whose file this scan did not see.
    pub absent: HashSet<String>,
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
        let path = row
            .rel_path
            .as_deref()
            .filter(|p| !row.restored || manifest.present_paths.contains(*p));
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
