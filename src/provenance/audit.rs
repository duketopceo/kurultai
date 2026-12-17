//! Read-only provenance visibility audit (dry-run before flipping scope flag).

use crate::provenance::{atom_matches_scope_with_flag, ProvenanceScope};
use crate::store::{SearchFilter, Store};
use crate::types::KnowledgeAtom;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct VisibilityAuditReport {
    pub total_atoms: usize,
    pub visible_flag_off: usize,
    pub visible_flag_on: usize,
    pub hidden_when_flag_on: usize,
    /// False when enabling the flag would leave this principal with no visible atoms.
    pub safe_to_enable: bool,
    pub warnings: Vec<String>,
    pub scan_truncated: bool,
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
    fn axis_empty(v: &Option<String>) -> bool {
        v.as_deref()
            .map(str::trim)
            .is_none_or(|s| s.is_empty())
    }
    if axis_empty(&scope.agent_id) && axis_empty(&scope.device_id) {
        return Err(crate::KurultaiError::Config(
            "scope-audit requires at least one of --agent-id / --device-id (or env KURULTAI_AGENT_ID / KURULTAI_DEVICE_ID); empty scope would match every atom".into(),
        ));
    }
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
    let (safe_to_enable, warnings, scan_truncated) = audit_verdict(total, visible_on, limit);
    Ok(VisibilityAuditReport {
        total_atoms: total,
        visible_flag_off: total,
        visible_flag_on: visible_on,
        hidden_when_flag_on: total.saturating_sub(visible_on),
        safe_to_enable,
        warnings,
        scan_truncated,
        caller_scope: scope.clone(),
        examples_hidden,
    })
}

fn atom_visible_when_flag_on(atom: &KnowledgeAtom, scope: &ProvenanceScope) -> bool {
    atom_matches_scope_with_flag(atom, scope, true)
}

fn audit_verdict(
    total_atoms: usize,
    visible_flag_on: usize,
    max_atoms: usize,
) -> (bool, Vec<String>, bool) {
    let mut warnings = Vec::new();
    let scan_truncated = total_atoms >= max_atoms;
    if scan_truncated {
        warnings.push(format!(
            "scan stopped at --max-atoms ({max_atoms}); counts are a lower bound on the full store"
        ));
    }
    if total_atoms == 0 {
        warnings.push("store returned zero atoms in the scanned window".into());
    } else if visible_flag_on == 0 {
        warnings.push(
            "caller would see zero atoms with KURULTAI_FEATURE_PROVENANCE_SCOPE enabled".into(),
        );
    }
    let safe_to_enable = visible_flag_on > 0;
    (safe_to_enable, warnings, scan_truncated)
}

#[cfg(test)]
mod tests {
    use super::audit_verdict;

    #[test]
    fn verdict_unsafe_when_zero_visible() {
        let (safe, warnings, _) = audit_verdict(10, 0, 500);
        assert!(!safe);
        assert!(warnings.iter().any(|w| w.contains("zero atoms")));
    }

    #[test]
    fn verdict_safe_when_some_visible() {
        let (safe, warnings, _) = audit_verdict(10, 3, 500);
        assert!(safe);
        assert!(!warnings.iter().any(|w| w.contains("zero atoms")));
    }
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
