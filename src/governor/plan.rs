//! Deterministic reconciliation for the memory governor partition.
//!
//! Precedence and defaults adapted from `sermakarevich/memorch` (UNLICENSE)
//! `contract.py` — `MemoryPlan.reconcile`.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Role after reconciliation (`Unused` entries are dropped from recall / ask context).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GovernorRole {
    Active,
    Shadow,
    Unused,
}

impl GovernorRole {
    fn precedence(self) -> u8 {
        match self {
            GovernorRole::Active => 1,
            GovernorRole::Shadow => 2,
            GovernorRole::Unused => 3,
        }
    }
}

/// LLM JSON shape before deterministic cleanup.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct RawMemoryPlan {
    #[serde(default)]
    pub active: Vec<String>,
    #[serde(default)]
    pub shadow: Vec<String>,
    #[serde(default)]
    pub unused: Vec<String>,
}

/// Per-id roles after reconciliation, in original candidate order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconciledPlan {
    /// `(atom_id, role)` in the order of the input candidate list.
    pub ordered: Vec<(String, GovernorRole)>,
    pub active_count: usize,
    pub shadow_count: usize,
    pub unused_count: usize,
}

impl RawMemoryPlan {
    /// Enforce `unused > shadow > active`, drop hallucinated ids, default omitted to `unused`.
    pub fn reconcile(&self, known_ids: &[String]) -> ReconciledPlan {
        let known: HashMap<&str, usize> = known_ids
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_str(), i))
            .collect();
        let mut role_by_id: HashMap<String, GovernorRole> = HashMap::new();

        let mut assign = |ids: &[String], role: GovernorRole| {
            for id in ids {
                if !known.contains_key(id.as_str()) {
                    continue;
                }
                match role_by_id.get(id) {
                    None => {
                        role_by_id.insert(id.clone(), role);
                    }
                    Some(cur) if role.precedence() > cur.precedence() => {
                        role_by_id.insert(id.clone(), role);
                    }
                    _ => {}
                }
            }
        };

        assign(&self.active, GovernorRole::Active);
        assign(&self.shadow, GovernorRole::Shadow);
        assign(&self.unused, GovernorRole::Unused);

        let mut ordered = Vec::with_capacity(known_ids.len());
        let mut active_count = 0usize;
        let mut shadow_count = 0usize;
        let mut unused_count = 0usize;

        for id in known_ids {
            let role = role_by_id
                .get(id)
                .copied()
                .unwrap_or(GovernorRole::Unused);
            match role {
                GovernorRole::Active => active_count += 1,
                GovernorRole::Shadow => shadow_count += 1,
                GovernorRole::Unused => unused_count += 1,
            }
            ordered.push((id.clone(), role));
        }

        ReconciledPlan {
            ordered,
            active_count,
            shadow_count,
            unused_count,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precedence_unused_beats_shadow_beats_active() {
        let raw = RawMemoryPlan {
            active: vec!["a".into()],
            shadow: vec!["a".into()],
            unused: vec!["a".into()],
        };
        let plan = raw.reconcile(&["a".into()]);
        assert_eq!(plan.ordered, vec![("a".into(), GovernorRole::Unused)]);
        assert_eq!(plan.unused_count, 1);
    }

    #[test]
    fn shadow_beats_active() {
        let raw = RawMemoryPlan {
            active: vec!["a".into()],
            shadow: vec!["a".into()],
            unused: vec![],
        };
        let plan = raw.reconcile(&["a".into()]);
        assert_eq!(plan.ordered[0].1, GovernorRole::Shadow);
    }

    #[test]
    fn hallucinated_ids_are_ignored() {
        let raw = RawMemoryPlan {
            active: vec!["ghost".into()],
            shadow: vec![],
            unused: vec![],
        };
        let plan = raw.reconcile(&["real".into()]);
        assert_eq!(plan.ordered, vec![("real".into(), GovernorRole::Unused)]);
        assert_eq!(plan.active_count, 0);
    }

    #[test]
    fn omitted_defaults_to_unused() {
        let raw = RawMemoryPlan::default();
        let plan = raw.reconcile(&["x".into(), "y".into()]);
        assert_eq!(plan.unused_count, 2);
        assert!(plan
            .ordered
            .iter()
            .all(|(_, r)| *r == GovernorRole::Unused));
    }

    #[test]
    fn preserves_candidate_order() {
        let raw = RawMemoryPlan {
            active: vec!["c".into(), "a".into()],
            shadow: vec!["b".into()],
            unused: vec![],
        };
        let plan = raw.reconcile(&["c".into(), "b".into(), "a".into()]);
        let ids: Vec<_> = plan.ordered.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, vec!["c", "b", "a"]);
    }

    #[test]
    fn duplicate_ids_in_one_bucket_ok() {
        let raw = RawMemoryPlan {
            active: vec!["a".into(), "a".into()],
            shadow: vec![],
            unused: vec![],
        };
        let plan = raw.reconcile(&["a".into()]);
        assert_eq!(plan.active_count, 1);
    }

    #[test]
    fn empty_candidates() {
        let plan = RawMemoryPlan::default().reconcile(&[]);
        assert!(plan.ordered.is_empty());
    }
}