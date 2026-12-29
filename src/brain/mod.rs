//! Knowledge brain design — agent-optimized SQL, not document storage.
//!
//! # North star
//!
//! **Speed at read time, structure at write time, tokens never wasted.**
//!
//! Heavy work (embed, distill, dedupe) happens at **index time**.
//! Agents get **pre-structured excerpts** at **query time** — sub-second, minimal tokens.
//!
//! # Doctrine
//!
//! 1. **SQL agent-optimized** — SQLite + FTS5 + vectors; one row = one `KnowledgeAtom`
//! 2. **Pristine structure** — fixed schema, stable IDs, provenance (`source`, `source_id`, `source_uri`)
//! 3. **Structuring rules** — MCP never returns raw `content` by default; see [`AgentAtomView`]
//! 4. **Token budget** — `search` → excerpts; `cite` → one slice; `ask` → synthesis + cites only
//! 5. **Bleeding-edge speed** — cache hot queries, skip re-embed on content-hash match, batch index
//!
//! Neural-net / post-train export reuses the same schema ([#33]) — no second pipeline.

use crate::types::KnowledgeAtom;
use serde::{Deserialize, Serialize};

/// What agents receive from read operations — never the full atom unless explicitly requested.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentAtomView {
    pub id: String,
    pub source: String,
    pub source_id: String,
    pub title: String,
    /// Distilled summary — primary token payload for search results.
    pub summary: String,
    /// Short excerpt for grounding; capped at ingest/MCP boundary.
    pub excerpt: String,
    pub score: f64,
    pub tags: Vec<String>,
    /// Soft multi-label scores when present (#113).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub soft_labels: Vec<crate::types::SoftLabel>,
    /// Trust lane (`trusted` / `quarantine`) so agents can see quarantine when opted in.
    pub trust_lane: String,
    /// Present when the atom is quarantined (include_quarantine search).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quarantine_reason: Option<String>,
    /// Tiered visibility (`personal` / `team` / `company`) — metadata only (#178).
    pub visibility: String,
    /// Project namespace the atom was written under (#184). `"default"` when untagged.
    /// Lets a caller see which session's namespace a hit came from.
    pub project: String,
    /// Optional routing fields when present (cheap to include, high signal).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    /// Retrieval arms that failed for this search (`fts`, `vector`, `rerank`).
    /// Omitted when healthy (additive, backward-compatible).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub degraded: Vec<String>,
    /// Exact lineage when present (`legacy` marks pre-v18 / backfilled rows).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provenance: Option<crate::types::AgentProvenanceSummary>,
}

/// Default excerpt cap for MCP read responses (characters, not tokens — tune per model later).
pub const DEFAULT_EXCERPT_CAP: usize = 400;

impl AgentAtomView {
    /// Build a token-efficient view from a stored atom. Full `content` stays in SQL.
    pub fn from_atom(atom: &KnowledgeAtom, score: f64, excerpt_cap: usize) -> Self {
        let cap = excerpt_cap.max(1);
        let excerpt = if atom.summary.len() >= cap {
            atom.summary.chars().take(cap).collect()
        } else {
            let remainder = cap.saturating_sub(atom.summary.len());
            format!(
                "{}{}",
                atom.summary,
                atom.content.chars().take(remainder).collect::<String>()
            )
        };

        Self {
            id: atom.id.clone(),
            source: atom.source.clone(),
            source_id: atom.source_id.clone(),
            title: atom.title.clone(),
            summary: atom.summary.clone(),
            excerpt,
            score,
            tags: atom.tags.clone(),
            soft_labels: atom.soft_labels.clone(),
            trust_lane: atom.trust_lane.as_str().to_string(),
            quarantine_reason: atom.quarantine_reason.clone(),
            visibility: atom.visibility.as_str().to_string(),
            project: atom.project_id().to_string(),
            question: atom.question.clone(),
            resolution: atom.resolution.clone(),
            degraded: Vec::new(),
            provenance: crate::types::AgentProvenanceSummary::from_provenance(&atom.provenance),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    #[test]
    fn view_caps_excerpt() {
        let atom = KnowledgeAtom {
            id: "a".into(),
            source: "markdown".into(),
            source_id: "/x.md".into(),
            title: "T".into(),
            summary: "short".into(),
            content: "x".repeat(1000),
            question: None,
            resolution: None,
            tags: vec![],
            soft_labels: vec![],
            source_updated_at: Utc::now(),
            indexed_at: Utc::now(),
            embedding: None,
            metadata: Default::default(),
            ..Default::default()
        };
        let view = AgentAtomView::from_atom(&atom, 0.9, 50);
        assert!(view.excerpt.len() <= 50);
        assert!(!view.excerpt.contains(&"x".repeat(500)));
    }

    #[test]
    fn view_includes_compact_provenance() {
        let mut atom = KnowledgeAtom {
            id: "a".into(),
            source: "remember".into(),
            source_id: "r1".into(),
            title: "T".into(),
            summary: "s".into(),
            content: "c".into(),
            provenance: crate::types::AtomProvenance {
                capture_kind: "agent_write".into(),
                device_id: Some("dev1".into()),
                agent_id: Some("cursor".into()),
                message_id: Some("msg-1".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let view = AgentAtomView::from_atom(&atom, 1.0, 80);
        let prov = view.provenance.expect("provenance");
        assert_eq!(prov.capture_kind, "agent_write");
        assert_eq!(prov.agent_id.as_deref(), Some("cursor"));
        assert_eq!(prov.message_id.as_deref(), Some("msg-1"));
        atom.provenance = crate::types::AtomProvenance::default();
        let bare = AgentAtomView::from_atom(&atom, 1.0, 80);
        assert!(bare.provenance.is_none());
        assert_eq!(view.visibility, "personal");
    }

    #[test]
    fn view_exposes_explicit_visibility() {
        let mut atom = KnowledgeAtom {
            id: "a".into(),
            source: "markdown".into(),
            source_id: "/x.md".into(),
            title: "T".into(),
            summary: "short".into(),
            content: "body".into(),
            ..Default::default()
        };
        atom.visibility = crate::types::VisibilityScope::Team;
        let view = AgentAtomView::from_atom(&atom, 0.5, 80);
        assert_eq!(view.visibility, "team");
    }

    #[test]
    fn view_degraded_field_is_additive() {
        let atom = KnowledgeAtom::default();
        let mut v = AgentAtomView::from_atom(&atom, 1.0, 10);
        let healthy = serde_json::to_value(&v).unwrap();
        assert!(healthy.get("degraded").is_none());
        v.degraded = vec!["vector".into()];
        let json = serde_json::to_value(&v).unwrap();
        assert_eq!(json["degraded"][0], "vector");
        // Old payloads (no field) still deserialize.
        let back: AgentAtomView = serde_json::from_value(healthy).unwrap();
        assert!(back.degraded.is_empty());
    }
}
