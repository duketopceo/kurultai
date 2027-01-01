//! MemOrch-style pre-injection memory governor (partition retrieved atoms).
//!
//! Rubric and reconciliation rules adapted from `sermakarevich/memorch` (UNLICENSE).

pub mod metrics;
pub mod openrouter;
pub mod plan;
pub mod prompts;

pub use plan::{GovernorRole, RawMemoryPlan, ReconciledPlan};

use crate::brain::DEFAULT_EXCERPT_CAP;
use crate::types::SearchResult;

/// Governed retrieval surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GovernorOp {
    Recall,
    Ask,
}

impl GovernorOp {
    pub fn as_str(self) -> &'static str {
        match self {
            GovernorOp::Recall => "recall",
            GovernorOp::Ask => "ask",
        }
    }
}

/// Judge call disposition (metrics / HTTP headers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GovernorOutcome {
    Applied,
    Bypassed,
    FailOpen,
    SkippedEmpty,
    Off,
}

impl GovernorOutcome {
    pub fn header_value(self) -> &'static str {
        match self {
            GovernorOutcome::Applied => "applied",
            GovernorOutcome::Bypassed => "bypassed",
            GovernorOutcome::FailOpen => "fail-open",
            GovernorOutcome::SkippedEmpty => "off",
            GovernorOutcome::Off => "off",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct GovernorCounts {
    pub active: usize,
    pub shadow: usize,
    pub unused: usize,
}

/// Compact candidate sent to the judge.
#[derive(Debug, Clone)]
pub struct GovernorCandidate {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub excerpt: String,
    pub tags: Vec<String>,
    pub source: String,
    pub visibility: String,
    pub trust_lane: String,
    pub project: String,
}

impl GovernorCandidate {
    pub fn from_result(r: &SearchResult, excerpt_cap: usize) -> Self {
        let cap = excerpt_cap.max(1);
        let atom = &r.atom;
        let excerpt = atom
            .summary
            .chars()
            .chain(atom.content.chars())
            .take(cap)
            .collect();
        Self {
            id: atom.id.clone(),
            title: atom.title.clone(),
            summary: atom.summary.chars().take(cap).collect(),
            excerpt,
            tags: atom.tags.clone(),
            source: atom.source.clone(),
            visibility: atom.visibility.as_str().to_string(),
            trust_lane: atom.trust_lane.as_str().to_string(),
            project: atom.project_id().to_string(),
        }
    }
}

/// Result of partitioning hits for a governed op.
#[derive(Debug, Clone)]
pub struct GovernedHits {
    pub active: Vec<SearchResult>,
    pub shadow: Vec<SearchResult>,
    pub outcome: GovernorOutcome,
    pub counts: GovernorCounts,
}

impl GovernedHits {
    pub fn passthrough(hits: Vec<SearchResult>, outcome: GovernorOutcome) -> Self {
        let n = hits.len();
        Self {
            active: hits,
            shadow: Vec::new(),
            outcome,
            counts: GovernorCounts {
                active: n,
                shadow: 0,
                unused: 0,
            },
        }
    }
}

/// HTTP diagnostic for recall responses.
#[derive(Debug, Clone)]
pub struct GovernorHttpMeta {
    pub outcome: GovernorOutcome,
    pub counts: Option<GovernorCounts>,
}

impl GovernorHttpMeta {
    pub fn off() -> Self {
        Self {
            outcome: GovernorOutcome::Off,
            counts: None,
        }
    }
}

#[async_trait::async_trait]
pub trait MemoryGovernor: Send + Sync {
    fn name(&self) -> &str;

    fn is_live(&self) -> bool;

    /// Partition `candidates` for `task` (user query / question). Fail-open callers
    /// catch errors and return [`GovernorOutcome::FailOpen`].
    async fn plan(
        &self,
        op: GovernorOp,
        task: &str,
        candidates: &[GovernorCandidate],
    ) -> Result<ReconciledPlan, crate::error::KurultaiError>;
}

/// No judge — feature off or no API key.
pub struct NullGovernor;

#[async_trait::async_trait]
impl MemoryGovernor for NullGovernor {
    fn name(&self) -> &str {
        "none"
    }

    fn is_live(&self) -> bool {
        false
    }

    async fn plan(
        &self,
        _op: GovernorOp,
        _task: &str,
        candidates: &[GovernorCandidate],
    ) -> Result<ReconciledPlan, crate::error::KurultaiError> {
        let ids: Vec<String> = candidates.iter().map(|c| c.id.clone()).collect();
        Ok(RawMemoryPlan {
            active: ids.clone(),
            shadow: vec![],
            unused: vec![],
        }
        .reconcile(&ids))
    }
}

/// Apply a reconciled plan to search hits (preserves hit metadata per bucket).
pub fn partition_hits(
    hits: Vec<SearchResult>,
    plan: &ReconciledPlan,
) -> (Vec<SearchResult>, Vec<SearchResult>) {
    use std::collections::HashMap;
    let by_id: HashMap<String, SearchResult> =
        hits.into_iter().map(|r| (r.atom.id.clone(), r)).collect();
    let mut active = Vec::new();
    let mut shadow = Vec::new();
    for (id, role) in &plan.ordered {
        let Some(hit) = by_id.get(id) else {
            continue;
        };
        match role {
            GovernorRole::Active => active.push(hit.clone()),
            GovernorRole::Shadow => shadow.push(hit.clone()),
            GovernorRole::Unused => {}
        }
    }
    (active, shadow)
}

/// Build governor candidates from hits with default excerpt cap.
pub fn candidates_from_hits(
    hits: &[SearchResult],
    max: usize,
    excerpt_cap: usize,
) -> Vec<GovernorCandidate> {
    hits.iter()
        .take(max)
        .map(|r| GovernorCandidate::from_result(r, excerpt_cap))
        .collect()
}

pub const DEFAULT_MAX_CANDIDATES: usize = 12;
pub const DEFAULT_EXCERPT_CAP_GOVERNOR: usize = DEFAULT_EXCERPT_CAP;
pub const DEFAULT_TIMEOUT_MS: u64 = 2_500;
pub const DEFAULT_MODEL: &str = "mistralai/mistral-small-3.2-24b-instruct";
pub const ENV_MODEL: &str = "KURULTAI_GOVERNOR_MODEL";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::KnowledgeAtom;

    fn hit(id: &str) -> SearchResult {
        SearchResult {
            atom: KnowledgeAtom {
                id: id.into(),
                title: format!("title-{id}"),
                summary: format!("summary-{id}"),
                content: String::new(),
                source: "notes".into(),
                source_id: format!("src-{id}"),
                tags: vec!["t".into()],
                ..Default::default()
            },
            score: 1.0,
            rank: 0,
            matched_by: vec!["fts".into()],
            degraded: vec![],
        }
    }

    #[test]
    fn partition_drops_unused() {
        let hits = vec![hit("a"), hit("b"), hit("c")];
        let plan = RawMemoryPlan {
            active: vec!["a".into()],
            shadow: vec!["b".into()],
            unused: vec!["c".into()],
        }
        .reconcile(&["a".into(), "b".into(), "c".into()]);
        let (active, shadow) = partition_hits(hits, &plan);
        assert_eq!(active.len(), 1);
        assert_eq!(shadow.len(), 1);
        assert_eq!(active[0].atom.id, "a");
        assert_eq!(shadow[0].atom.id, "b");
    }
}
