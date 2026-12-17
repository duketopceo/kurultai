//! Provenance scope: legacy corpus stays visible when flag is on.

use kurultai::provenance::{atom_matches_scope, ProvenanceScope, FEATURE_PROVENANCE_SCOPE};
use kurultai::testutil::EnvGuard;
use kurultai::types::{AtomProvenance, KnowledgeAtom};

#[test]
fn legacy_backfill_shape_stays_visible_for_owner_agent() {
    let _f = EnvGuard::set("KURULTAI_FEATURE_PROVENANCE_SCOPE", "1");
    let _ = FEATURE_PROVENANCE_SCOPE;
    let legacy = KnowledgeAtom {
        id: "legacy-1".into(),
        provenance: AtomProvenance {
            capture_kind: "legacy".into(),
            source: Some("markdown".into()),
            source_id: Some("notes/x.md".into()),
            agent_id: Some("cursor".into()),
            write_transport: Some("mcp".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let scope = ProvenanceScope {
        agent_id: Some("cursor".into()),
        device_id: Some("laptop-a".into()),
    };
    assert!(atom_matches_scope(&legacy, &scope));

    let other_agent = ProvenanceScope {
        agent_id: Some("hermes".into()),
        device_id: Some("laptop-a".into()),
    };
    assert!(!atom_matches_scope(&legacy, &other_agent));

    let mut legacy_open = legacy.clone();
    legacy_open.provenance.agent_id = None;
    assert!(atom_matches_scope(&legacy_open, &other_agent));
}
