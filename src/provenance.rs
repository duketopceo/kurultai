//! Exact source provenance for knowledge atoms (Foundry-inspired; Kurultai-native).
//!
//! Provenance is stored in `knowledge_atoms.provenance_json` and stamped on writes.
//! Legacy rows migrate to `capture_kind: "legacy"`; new agent/index paths fill device,
//! agent, conversation (chat), and message ids when the transport supplies them.
//!
//! ## Trust boundary
//!
//! `x-kurultai-device` / `x-kurultai-chat` / `x-kurultai-message-id` are **hints** on
//! loopback ingest and stdio MCP. On **authenticated** paths (MCP HTTP seat, hub API
//! key), caller identity (`agent_id`, namespace) comes from the token/seat — headers
//! may only fill missing device/chat/message fields, never override `agent_id`.
//! Scope filtering (`KURULTAI_FEATURE_PROVENANCE_SCOPE`) is opt-in and off by default.

use crate::types::{AtomProvenance, KnowledgeAtom};
use crate::write_policy::{
    WriteContext, ENV_AGENT_ID, META_AGENT_ID, META_PROJECT_ID, META_WRITE_TRANSPORT,
};
use axum::http::HeaderMap;
use chrono::Utc;
use rusqlite::{params, Connection};
use std::collections::HashMap;

/// Feature flag: restrict retrieval to atoms whose provenance matches caller device+agent.
pub const FEATURE_PROVENANCE_SCOPE: &str = "provenance_scope";

/// Env fallback when no `x-kurultai-device` header is present on index paths.
pub const ENV_DEVICE_ID: &str = "KURULTAI_DEVICE_ID";

pub const HDR_DEVICE: &str = "x-kurultai-device";
pub const HDR_CHAT: &str = "x-kurultai-chat";
pub const HDR_MESSAGE: &str = "x-kurultai-message-id";

/// Optional stamps parsed from HTTP headers (broker relay, ingest, MCP HTTP).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProvenanceHints {
    pub device_id: Option<String>,
    pub conversation_id: Option<String>,
    pub message_id: Option<String>,
}

pub fn header_str(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Parse Kurultai provenance headers from an HTTP request.
pub fn hints_from_headers(headers: &HeaderMap) -> ProvenanceHints {
    ProvenanceHints {
        device_id: header_str(headers, HDR_DEVICE),
        conversation_id: header_str(headers, HDR_CHAT),
        message_id: header_str(headers, HDR_MESSAGE),
    }
}

/// Merge self-asserted header hints into a write context (gaps only).
pub fn apply_hints(ctx: &mut WriteContext, hints: &ProvenanceHints) {
    if ctx.device_id.is_none() {
        ctx.device_id = hints.device_id.clone();
    }
    if ctx.conversation_id.is_none() {
        ctx.conversation_id = hints.conversation_id.clone();
    }
    if ctx.message_id.is_none() {
        ctx.message_id = hints.message_id.clone();
    }
}

/// Stamp provenance on an atom about to be upserted. Skips when already set (re-index).
pub fn stamp_atom(atom: &mut KnowledgeAtom, ctx: &WriteContext, capture_kind: &str) {
    if !atom.provenance.is_unset() {
        return;
    }
    let mut prov = build_from_context(ctx, capture_kind);
    prov.source = Some(atom.source.clone());
    prov.source_id = Some(atom.source_id.clone());
    prov.project_id = atom.metadata.get(META_PROJECT_ID).cloned();
    atom.provenance = prov;
}

/// Connector / filesystem index path — no write context.
pub fn stamp_indexed(atom: &mut KnowledgeAtom) {
    if !atom.provenance.is_unset() {
        return;
    }
    let device_id = std::env::var(ENV_DEVICE_ID)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    atom.provenance = AtomProvenance {
        capture_kind: "indexed".into(),
        device_id,
        agent_id: std::env::var(ENV_AGENT_ID)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        conversation_id: None,
        message_id: None,
        write_transport: Some("index".into()),
        captured_at: Some(Utc::now().to_rfc3339()),
        source: Some(atom.source.clone()),
        source_id: Some(atom.source_id.clone()),
        project_id: atom.metadata.get(META_PROJECT_ID).cloned(),
    };
}

/// Snapshot lineage from an authenticated write/MCP context (proposals, writes).
pub fn provenance_from_write_context(ctx: &WriteContext) -> AtomProvenance {
    build_from_context(ctx, "agent_write")
}

fn build_from_context(ctx: &WriteContext, capture_kind: &str) -> AtomProvenance {
    AtomProvenance {
        capture_kind: capture_kind.into(),
        device_id: ctx.device_id.clone(),
        agent_id: ctx.agent_id.clone(),
        conversation_id: ctx.conversation_id.clone(),
        message_id: ctx.message_id.clone(),
        write_transport: Some(ctx.transport.as_str().to_string()),
        captured_at: Some(Utc::now().to_rfc3339()),
        source: None,
        source_id: None,
        project_id: ctx.namespace.clone(),
    }
}

/// Caller identity for source-scoped visibility (device + agent).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProvenanceScope {
    pub device_id: Option<String>,
    pub agent_id: Option<String>,
}

fn is_legacy_provenance(p: &AtomProvenance) -> bool {
    p.capture_kind.is_empty() || p.capture_kind == "legacy"
}

/// When `provenance_scope` feature is off, always true.
///
/// Production rule: v19 `legacy` rows and atoms missing `device_id` / `agent_id`
/// must not vanish when the flag is enabled — legacy without `agent_id` stays
/// visible; legacy without `device_id` is not filtered by device.
pub fn atom_matches_scope(atom: &KnowledgeAtom, scope: &ProvenanceScope) -> bool {
    atom_matches_scope_with_flag(
        atom,
        scope,
        crate::features::enabled(FEATURE_PROVENANCE_SCOPE),
    )
}

/// Same as [`atom_matches_scope`] but simulates the feature flag without touching env (audit CLI).
pub fn atom_matches_scope_with_flag(
    atom: &KnowledgeAtom,
    scope: &ProvenanceScope,
    provenance_scope_on: bool,
) -> bool {
    if !provenance_scope_on {
        return true;
    }
    let p = &atom.provenance;
    let legacy = is_legacy_provenance(p);
    let agent_want = scope.agent_id.as_deref().filter(|s| !s.is_empty());
    let device_want = scope.device_id.as_deref().filter(|s| !s.is_empty());
    if agent_want.is_none() && device_want.is_none() {
        return true;
    }
    if let Some(want) = agent_want {
        match p.agent_id.as_deref() {
            Some(have) if have == want => {}
            None if legacy => {}
            _ => return false,
        }
    }
    if let Some(want) = device_want {
        if p.device_id.as_deref() == Some(want) {
            return true;
        }
        if legacy && p.device_id.is_none() {
            return true;
        }
        return false;
    }
    true
}

/// Caller scope for reads: seat grants win, then write context, then env fallback.
pub fn scope_for_caller(
    seat_scope: Option<&ProvenanceScope>,
    ctx: Option<&crate::write_policy::WriteContext>,
) -> Option<ProvenanceScope> {
    if !crate::features::enabled(FEATURE_PROVENANCE_SCOPE) {
        return None;
    }
    if let Some(seat) = seat_scope {
        if seat.device_id.is_some() || seat.agent_id.is_some() {
            return Some(seat.clone());
        }
    }
    if let Some(ctx) = ctx {
        let device_id = ctx
            .device_id
            .as_ref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let agent_id = ctx
            .agent_id
            .as_ref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if device_id.is_some() || agent_id.is_some() {
            return Some(ProvenanceScope {
                device_id,
                agent_id,
            });
        }
    }
    None
}

/// Whether a stored `provenance_json` row still needs legacy enrichment.
pub fn needs_legacy_provenance_enrichment(raw: &str) -> bool {
    if raw.is_empty() || raw == "{}" {
        return true;
    }
    let Ok(p) = serde_json::from_str::<AtomProvenance>(raw) else {
        return false;
    };
    p.capture_kind == "legacy" && p.source.is_none()
}

/// Build legacy provenance JSON from an existing atom row (idempotent).
pub fn legacy_provenance_from_parts(
    source: &str,
    source_id: &str,
    metadata: &HashMap<String, String>,
) -> AtomProvenance {
    AtomProvenance {
        capture_kind: "legacy".into(),
        device_id: None,
        agent_id: metadata.get(META_AGENT_ID).cloned(),
        conversation_id: None,
        message_id: None,
        write_transport: metadata.get(META_WRITE_TRANSPORT).cloned(),
        captured_at: None,
        source: Some(source.to_string()),
        source_id: Some(source_id.to_string()),
        project_id: metadata.get(META_PROJECT_ID).cloned(),
    }
}

/// Idempotent SQLite backfill: enrich `provenance_json` for legacy / empty rows.
pub fn backfill_legacy_provenance_sqlite(conn: &Connection) -> crate::error::Result<()> {
    let mut stmt = conn
        .prepare(
            "SELECT id, source, source_id, metadata_json, provenance_json FROM knowledge_atoms",
        )
        .map_err(|e| {
            crate::error::KurultaiError::Store(format!("legacy provenance select: {e}"))
        })?;
    let rows: Vec<(String, String, String, String, String)> = stmt
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .map_err(|e| crate::error::KurultaiError::Store(format!("legacy provenance query: {e}")))?
        .filter_map(|r| r.ok())
        .collect();

    for (id, source, source_id, metadata_json, raw_prov) in rows {
        if !needs_legacy_provenance_enrichment(&raw_prov) {
            continue;
        }
        let metadata: HashMap<String, String> =
            serde_json::from_str(&metadata_json).unwrap_or_default();
        let prov = legacy_provenance_from_parts(&source, &source_id, &metadata);
        let json = serde_json::to_string(&prov).map_err(|e| {
            crate::error::KurultaiError::Store(format!("legacy provenance json: {e}"))
        })?;
        conn.execute(
            "UPDATE knowledge_atoms SET provenance_json = ?1 WHERE id = ?2",
            params![json, id],
        )
        .map_err(|e| {
            crate::error::KurultaiError::Store(format!("legacy provenance update: {e}"))
        })?;
    }
    Ok(())
}

/// Apply explicit remember-lineage fields; explicit args beat headers already on `ctx`.
pub fn apply_remember_lineage(
    ctx: &mut WriteContext,
    conversation_id: Option<&str>,
    message_id: Option<&str>,
) {
    if let Some(c) = conversation_id.map(str::trim).filter(|s| !s.is_empty()) {
        ctx.conversation_id = Some(c.to_string());
    }
    if let Some(m) = message_id.map(str::trim).filter(|s| !s.is_empty()) {
        ctx.message_id = Some(m.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write_policy::{WriteMode, WriteTransport};
    use std::collections::HashMap;

    #[test]
    fn stamp_atom_skips_when_provenance_already_set() {
        let mut atom = KnowledgeAtom::default();
        atom.provenance.capture_kind = "legacy".into();
        let ctx = WriteContext::solo(WriteTransport::Mcp);
        stamp_atom(&mut atom, &ctx, "agent_write");
        assert_eq!(atom.provenance.capture_kind, "legacy");
    }

    #[test]
    fn stamp_atom_fills_fields_from_context() {
        let mut atom = KnowledgeAtom::default();
        let ctx = WriteContext {
            agent_id: Some("cursor".into()),
            namespace: Some("chat-abc".into()),
            transport: WriteTransport::Mcp,
            mode: WriteMode::Solo,
            device_id: Some("device-1".into()),
            conversation_id: Some("chat-override".into()),
            message_id: Some("msg-99".into()),
            proposer: None,
            governor_bypass: false,
        };
        stamp_atom(&mut atom, &ctx, "agent_write");
        assert_eq!(atom.provenance.capture_kind, "agent_write");
        assert_eq!(atom.provenance.agent_id.as_deref(), Some("cursor"));
        assert_eq!(
            atom.provenance.conversation_id.as_deref(),
            Some("chat-override")
        );
        assert_eq!(atom.provenance.message_id.as_deref(), Some("msg-99"));
        assert_eq!(atom.provenance.device_id.as_deref(), Some("device-1"));
        assert_eq!(atom.provenance.write_transport.as_deref(), Some("mcp"));
        assert!(atom.provenance.captured_at.is_some());
    }

    #[test]
    fn hints_from_headers_parses_stamps() {
        let mut headers = HeaderMap::new();
        headers.insert(HDR_DEVICE, "d1".parse().unwrap());
        headers.insert(HDR_CHAT, "c1".parse().unwrap());
        headers.insert(HDR_MESSAGE, "m1".parse().unwrap());
        let h = hints_from_headers(&headers);
        assert_eq!(h.device_id.as_deref(), Some("d1"));
        assert_eq!(h.conversation_id.as_deref(), Some("c1"));
        assert_eq!(h.message_id.as_deref(), Some("m1"));
    }

    #[test]
    fn apply_hints_does_not_clobber_explicit_conversation() {
        let mut ctx = WriteContext {
            agent_id: None,
            namespace: Some("ns".into()),
            transport: WriteTransport::Http,
            mode: WriteMode::Solo,
            device_id: None,
            conversation_id: Some("already".into()),
            message_id: None,
            proposer: None,
            governor_bypass: false,
        };
        let hints = ProvenanceHints {
            device_id: Some("dev".into()),
            conversation_id: Some("from-header".into()),
            message_id: None,
        };
        apply_hints(&mut ctx, &hints);
        assert_eq!(ctx.device_id.as_deref(), Some("dev"));
        assert_eq!(ctx.conversation_id.as_deref(), Some("already"));
    }

    #[test]
    fn legacy_provenance_from_parts_copies_metadata() {
        let mut meta = HashMap::new();
        meta.insert(META_AGENT_ID.into(), "cursor".into());
        meta.insert(META_PROJECT_ID.into(), "proj-x".into());
        meta.insert(META_WRITE_TRANSPORT.into(), "mcp".into());
        let p = legacy_provenance_from_parts("markdown", "notes/a.md", &meta);
        assert_eq!(p.capture_kind, "legacy");
        assert_eq!(p.source.as_deref(), Some("markdown"));
        assert_eq!(p.source_id.as_deref(), Some("notes/a.md"));
        assert_eq!(p.agent_id.as_deref(), Some("cursor"));
        assert_eq!(p.project_id.as_deref(), Some("proj-x"));
    }

    #[test]
    fn atom_matches_scope_respects_device_and_agent() {
        use crate::testutil::EnvGuard;
        let _g = EnvGuard::set("KURULTAI_FEATURE_PROVENANCE_SCOPE", "1");
        let mut atom = KnowledgeAtom::default();
        atom.provenance.agent_id = Some("a1".into());
        atom.provenance.device_id = Some("d1".into());
        let scope = ProvenanceScope {
            device_id: Some("d1".into()),
            agent_id: Some("a1".into()),
        };
        assert!(atom_matches_scope(&atom, &scope));
        let other = ProvenanceScope {
            device_id: Some("d2".into()),
            agent_id: Some("a1".into()),
        };
        assert!(!atom_matches_scope(&atom, &other));
    }

    #[test]
    fn atom_matches_scope_device_only_legacy_without_device_stays_visible() {
        use crate::testutil::EnvGuard;
        let _g = EnvGuard::set("KURULTAI_FEATURE_PROVENANCE_SCOPE", "1");
        let mut atom = KnowledgeAtom::default();
        atom.provenance.capture_kind = "legacy".into();
        atom.provenance.agent_id = Some("a1".into());
        let scope = ProvenanceScope {
            device_id: Some("d1".into()),
            agent_id: None,
        };
        assert!(atom_matches_scope(&atom, &scope));
        atom.provenance.capture_kind = "agent_write".into();
        assert!(!atom_matches_scope(&atom, &scope));
        atom.provenance.device_id = Some("d1".into());
        assert!(atom_matches_scope(&atom, &scope));
    }

    #[test]
    fn needs_legacy_enrichment_parses_json() {
        assert!(needs_legacy_provenance_enrichment("{}"));
        assert!(needs_legacy_provenance_enrichment(
            r#"{"capture_kind":"legacy"}"#
        ));
        assert!(!needs_legacy_provenance_enrichment(
            r#"{"capture_kind":"legacy","source":"markdown"}"#
        ));
    }

    #[test]
    fn apply_remember_lineage_params_win() {
        let mut ctx = WriteContext {
            agent_id: None,
            namespace: None,
            transport: WriteTransport::Mcp,
            mode: WriteMode::Solo,
            device_id: None,
            conversation_id: Some("from-header".into()),
            message_id: None,
            proposer: None,
            governor_bypass: false,
        };
        apply_remember_lineage(&mut ctx, Some("from-param"), Some("msg-1"));
        assert_eq!(ctx.conversation_id.as_deref(), Some("from-param"));
        assert_eq!(ctx.message_id.as_deref(), Some("msg-1"));
    }

    #[test]
    fn legacy_without_agent_visible_to_scoped_caller() {
        use crate::testutil::EnvGuard;
        let _g = EnvGuard::set("KURULTAI_FEATURE_PROVENANCE_SCOPE", "1");
        let mut atom = KnowledgeAtom::default();
        atom.provenance.capture_kind = "legacy".into();
        let scope = ProvenanceScope {
            device_id: Some("d1".into()),
            agent_id: Some("cursor".into()),
        };
        assert!(atom_matches_scope(&atom, &scope));
    }

    #[test]
    fn legacy_with_agent_requires_match() {
        use crate::testutil::EnvGuard;
        let _g = EnvGuard::set("KURULTAI_FEATURE_PROVENANCE_SCOPE", "1");
        let mut atom = KnowledgeAtom::default();
        atom.provenance.capture_kind = "legacy".into();
        atom.provenance.agent_id = Some("hermes".into());
        let scope = ProvenanceScope {
            device_id: None,
            agent_id: Some("cursor".into()),
        };
        assert!(!atom_matches_scope(&atom, &scope));
        atom.provenance.agent_id = Some("cursor".into());
        assert!(atom_matches_scope(&atom, &scope));
    }

    #[test]
    fn stamp_indexed_sets_kind() {
        let mut atom = KnowledgeAtom {
            source: "markdown".into(),
            source_id: "/notes/foo.md".into(),
            metadata: HashMap::new(),
            ..Default::default()
        };
        stamp_indexed(&mut atom);
        assert_eq!(atom.provenance.capture_kind, "indexed");
        assert_eq!(atom.provenance.write_transport.as_deref(), Some("index"));
    }
}

#[path = "provenance/audit.rs"]
pub mod audit;
