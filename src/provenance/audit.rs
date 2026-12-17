//! Read-only provenance visibility audit (dry-run before flipping scope flag).

use crate::provenance::{atom_matches_scope, ProvenanceScope, FEATURE_PROVENANCE_SCOPE};
use crate::store::{SearchFilter, Store};
use crate::types::KnowledgeAtom;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct VisibilityAuditReport {
    pub total_atoms: usize,
    pub visible_flag_off: usize,
    pub visible_flag_on: usize,
    pub hidden_when_flag_on: usize,
    pub caller_scope: ProvenanceScope,
    pub examples_hidden: Vec<HiddenAtomExample>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HiddenAtomExample {
    pub id: String,
    pub source: String,
    pub source_id: String,
    pub capture_kind: String,
    pub agent_id: Option<String>,
    pub device_id: Option<String>,
}

/// Scan up to `max_atoms` trusted+quarantine atoms; no writes.
pub async fn audit_visibility(
    store: &dyn Store,
    scope: &ProvenanceScope,
    max_atoms: usize,
    max_examples: usize,
) -> crate::error::Result<VisibilityAuditReport> {
    let limit = max_atoms.clamp(1, 500_000);
    let atoms = store
        .list_atoms(limit, SearchFilter::trusted(false))
        .await?;
    let total = atoms.len();
    let mut visible_on = 0usize;
    let mut examples_hidden = Vec::new();
    for atom in &atoms {
        if atom_visible_when_flag_on(atom, scope) {
            visible_on += 1;
        } else if examples_hidden.len() < max_examples {
            examples_hidden.push(example_from_atom(atom));
        }
    }
    Ok(VisibilityAuditReport {
        total_atoms: total,
        visible_flag_off: total,
        visible_flag_on: visible_on,
        hidden_when_flag_on: total.saturating_sub(visible_on),
        caller_scope: scope.clone(),
        examples_hidden,
    })
}

fn atom_visible_when_flag_on(atom: &KnowledgeAtom, scope: &ProvenanceScope) -> bool {
    let _guard = ScopedFeature::enable(FEATURE_PROVENANCE_SCOPE);
    atom_matches_scope(atom, scope)
}

fn example_from_atom(atom: &KnowledgeAtom) -> HiddenAtomExample {
    HiddenAtomExample {
        id: atom.id.clone(),
        source: atom.source.clone(),
        source_id: atom.source_id.clone(),
        capture_kind: if atom.provenance.capture_kind.is_empty() {
            "legacy".into()
        } else {
            atom.provenance.capture_kind.clone()
        },
        agent_id: atom.provenance.agent_id.clone(),
        device_id: atom.provenance.device_id.clone(),
    }
}

/// Temporarily enable a feature flag in-process for audit simulation.
struct ScopedFeature {
    key: String,
    previous: Option<String>,
}

impl ScopedFeature {
    fn enable(flag_id: &str) -> Self {
        let key = format!("KURULTAI_FEATURE_{}", flag_id.to_ascii_uppercase());
        let previous = std::env::var(&key).ok();
        // SAFETY: audit runs single-threaded from CLI; no concurrent env reads.
        unsafe { std::env::set_var(&key, "1") };
        Self { key, previous }
    }
}

impl Drop for ScopedFeature {
    fn drop(&mut self) {
        match &self.previous {
            Some(v) => unsafe { std::env::set_var(&self.key, v) },
            None => unsafe { std::env::remove_var(&self.key) },
        }
    }
}
