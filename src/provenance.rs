//! Exact source provenance for knowledge atoms (Foundry-inspired; Kurultai-native).
//!
//! Provenance is stored in `knowledge_atoms.provenance_json` and stamped on writes.
//! Legacy rows migrate to `capture_kind: "legacy"`; new agent/index paths fill device,
//! agent, conversation (chat), and message ids when the transport supplies them.

use crate::types::{AtomProvenance, KnowledgeAtom};
use crate::write_policy::{WriteContext, ENV_AGENT_ID};
use axum::http::HeaderMap;
use chrono::Utc;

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

/// Merge header hints into a write context (conversation defaults to existing namespace).
pub fn apply_hints(ctx: &mut WriteContext, hints: &ProvenanceHints) {
    if ctx.device_id.is_none() {
        ctx.device_id = hints.device_id.clone();
    }
    if ctx.conversation_id.is_none() {
        ctx.conversation_id = hints
            .conversation_id
            .clone()
            .or_else(|| ctx.namespace.clone());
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
    atom.provenance = build_from_context(ctx, capture_kind);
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
    };
}

fn build_from_context(ctx: &WriteContext, capture_kind: &str) -> AtomProvenance {
    AtomProvenance {
        capture_kind: capture_kind.into(),
        device_id: ctx.device_id.clone(),
        agent_id: ctx.agent_id.clone(),
        conversation_id: ctx
            .conversation_id
            .clone()
            .or_else(|| ctx.namespace.clone()),
        message_id: ctx.message_id.clone(),
        write_transport: Some(ctx.transport.as_str().to_string()),
        captured_at: Some(Utc::now().to_rfc3339()),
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
