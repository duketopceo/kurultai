//! Brain facade — AgentRead / AgentWrite over the SQLite store.

use crate::activity::ActivityLog;
#[cfg(feature = "blood-core")]
use crate::blood_core::{BloodCore, BloodQlOp, BloodQlPlan};
use crate::brain::{AgentAtomView, DEFAULT_EXCERPT_CAP};
use crate::embed::Embedder;
use crate::error::{KurultaiError, Result};
use crate::governor::{
    candidates_from_hits, partition_hits, GovernedHits, GovernorHttpMeta, GovernorOp,
    GovernorOutcome, MemoryGovernor,
};
use crate::hashutil::atom_id;
use crate::mcp::interface::{AgentRead, AgentWrite};
use crate::memory::{classify_atom, GraphNode, MemoryTier, TierPolicy};
use crate::project::{normalize_project, resolve_project, PROJECT_METADATA_KEY};
use crate::quality::{apply_gate, evaluate, promote_atom, PromoteResult};
use crate::query::{expand_markdown_context_scoped, hybrid_search_outcome, stamp_degraded};
use crate::rerank::Reranker;
use crate::store::{SearchFilter, Store};
use crate::synthesize::{who_knows_from_hits, Synthesizer, WhoKnowsEntry};
use crate::types::{Answer, Citation, KnowledgeAtom, SearchResult};
use crate::write_policy::{WriteContext, WriteTransport};
use chrono::Utc;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

static REMEMBER_SEQ: AtomicU64 = AtomicU64::new(1);

fn gov_activity_detail(meta: &GovernorHttpMeta) -> String {
    match meta.outcome {
        GovernorOutcome::Applied => meta.counts.map_or(String::new(), |c| {
            format!(" gov={}a/{}s/{}u", c.active, c.shadow, c.unused)
        }),
        GovernorOutcome::FailOpen => " gov=fail_open".into(),
        _ => String::new(),
    }
}

/// `hybrid_search_outcome` clamps its fetch window to this value.
const HYBRID_MAX_FETCH: usize = 50;

/// Default connector names sequestered from unscoped hot retrieval (pond session noise).
pub const DEFAULT_NOISY_SOURCES: &[&str] = &["pond"];

/// MCP-facing brain bound to the app store + embedder.
#[derive(Clone)]
pub struct BrainService {
    store: Arc<dyn Store>,
    embedder: Arc<dyn Embedder>,
    reranker: Arc<dyn Reranker>,
    synthesizer: Arc<dyn Synthesizer>,
    activity: Arc<ActivityLog>,
    /// Sources excluded from unscoped search/ask/who_knows/recall (pin `source=` bypasses).
    noisy_sources: Arc<Vec<String>>,
    /// Hot/warm/cold classification policy (thresholds + sequester rules, #325).
    tier_policy: TierPolicy,
    /// Ephemeral web augmentation for `ask --web` (default null — never persisted).
    web_searcher: Arc<dyn crate::web::WebSearcher>,
    /// Optional Jev judge for the `ask --web` local-sufficiency gate.
    judge: Arc<dyn crate::eval::judge::Judge>,
    /// Loaded config, for the settings page. `None` for embedded test brains.
    config: Option<Arc<crate::types::Config>>,
    /// Pre-injection memory governor (default [`crate::governor::NullGovernor`]).
    governor: Arc<dyn MemoryGovernor>,
}

/// Second-hop expansion: search shared tags from primary hits, merge unique atoms (#74).
async fn multi_hop_expand(
    brain: &BrainService,
    primary: Vec<SearchResult>,
    limit: usize,
    filter: SearchFilter,
) -> Result<Vec<SearchResult>> {
    if primary.is_empty() {
        return Ok(primary);
    }
    let mut tags: Vec<String> = primary
        .iter()
        .flat_map(|r| r.atom.tags.iter().cloned())
        .filter(|t| t.len() >= 2)
        .collect();
    tags.sort();
    tags.dedup();
    if tags.is_empty() {
        // Fall back: use distinctive title tokens as hop queries
        tags = primary
            .iter()
            .flat_map(|r| {
                r.atom
                    .title
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|w| w.len() > 3)
                    .map(|w| w.to_ascii_lowercase())
            })
            .take(4)
            .collect();
        tags.sort();
        tags.dedup();
    }

    let mut by_id: HashMap<String, SearchResult> = HashMap::new();
    let primary_ids: std::collections::HashSet<String> =
        primary.iter().map(|r| r.atom.id.clone()).collect();
    for r in primary {
        by_id.insert(r.atom.id.clone(), r);
    }

    // Bounded second-hop searches — concurrent fan-out (≤4).
    let tags: Vec<String> = tags.into_iter().take(4).collect();
    // Hop queries carry the caller's hub team (#115) and provenance scope: a
    // second-hop search with the default filter would pull other callers' atoms
    // into the synthesized answer.
    let mut set = tokio::task::JoinSet::new();
    for tag in tags {
        let brain = brain.clone();
        let filter = filter.clone();
        set.spawn(async move {
            let hits = brain
                .hybrid_hits_filtered(&tag, 4, filter.clone())
                .await
                .unwrap_or_default();
            let ids: Vec<String> = hits.iter().map(|r| r.atom.id.clone()).collect();
            brain.activity.record("search_hop", &tag, ids, None);
            hits
        });
    }
    while let Some(joined) = set.join_next().await {
        let hop = match joined {
            Ok(v) => v,
            Err(_) => continue,
        };
        for mut r in hop {
            if !filter.atom_visible(&r.atom) {
                continue;
            }
            if primary_ids.contains(&r.atom.id) {
                continue;
            }
            if !r.matched_by.iter().any(|m| m == "multi_hop") {
                r.matched_by.push("multi_hop".into());
            }
            by_id.entry(r.atom.id.clone()).or_insert(r);
        }
    }

    let mut merged: Vec<SearchResult> = by_id.into_values().collect();
    merged.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    // re-rank indices
    for (i, r) in merged.iter_mut().enumerate() {
        r.rank = i + 1;
    }
    merged.truncate(limit.max(1));
    Ok(merged)
}

/// Convert a [`crate::web::WebHit`] into an ephemeral pseudo-hit for the
/// synthesizer context. `source=web`, `metadata.source_uri=url` so citations
/// carry the URL; never upserted, never touched.
fn web_hit_to_result(hit: &crate::web::WebHit) -> SearchResult {
    let atom = KnowledgeAtom {
        id: format!("web-{}", &crate::hashutil::sha256_hex(&hit.url)[..16]),
        source: "web".into(),
        source_id: hit.url.clone(),
        title: hit.title.clone(),
        summary: hit.snippet.chars().take(200).collect(),
        content: hit.snippet.clone(),
        tags: vec!["web".into()],
        source_updated_at: Utc::now(),
        indexed_at: Utc::now(),
        metadata: {
            let mut m = std::collections::HashMap::new();
            m.insert("source_uri".to_string(), hit.url.clone());
            if let Some(d) = &hit.date {
                m.insert("published".to_string(), d.clone());
            }
            m
        },
        ..Default::default()
    };
    SearchResult {
        atom,
        score: 0.0,
        rank: 0,
        matched_by: vec!["web".into()],
        degraded: Vec::new(),
    }
}

impl BrainService {
    pub fn new(
        store: Arc<dyn Store>,
        embedder: Arc<dyn Embedder>,
        reranker: Arc<dyn Reranker>,
        synthesizer: Arc<dyn Synthesizer>,
    ) -> Self {
        Self::with_activity(
            store,
            embedder,
            reranker,
            synthesizer,
            Arc::new(ActivityLog::new()),
        )
    }

    pub fn with_activity(
        store: Arc<dyn Store>,
        embedder: Arc<dyn Embedder>,
        reranker: Arc<dyn Reranker>,
        synthesizer: Arc<dyn Synthesizer>,
        activity: Arc<ActivityLog>,
    ) -> Self {
        Self {
            store,
            embedder,
            reranker,
            synthesizer,
            activity,
            noisy_sources: Arc::new(
                DEFAULT_NOISY_SOURCES
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect(),
            ),
            tier_policy: TierPolicy::default(),
            web_searcher: Arc::new(crate::web::NullWebSearcher),
            judge: Arc::new(crate::eval::judge::NullJudge),
            config: None,
            governor: Arc::new(crate::governor::NullGovernor),
        }
    }

    /// Ephemeral web augmentation backend for `ask --web` (never persisted).
    pub fn with_web_searcher(mut self, searcher: Arc<dyn crate::web::WebSearcher>) -> Self {
        self.web_searcher = searcher;
        self
    }

    pub fn with_config(mut self, config: Arc<crate::types::Config>) -> Self {
        self.config = Some(config);
        self
    }

    pub fn config(&self) -> Option<&crate::types::Config> {
        self.config.as_deref()
    }

    /// Optional Jev judge for the ask-web sufficiency gate.
    pub fn with_judge(mut self, judge: Arc<dyn crate::eval::judge::Judge>) -> Self {
        self.judge = judge;
        self
    }

    pub fn with_governor(mut self, governor: Arc<dyn MemoryGovernor>) -> Self {
        self.governor = governor;
        self
    }

    /// Configured tier policy (`[tiers]` + `[[tiers.rule]]`, #325).
    pub fn with_tier_policy(mut self, policy: TierPolicy) -> Self {
        self.tier_policy = policy;
        self
    }

    pub fn activity(&self) -> Arc<ActivityLog> {
        Arc::clone(&self.activity)
    }

    fn is_noisy_source(&self, source: &str) -> bool {
        self.noisy_sources.iter().any(|s| s == source)
    }

    /// Unscoped: drop noisy sources then diversify. Pinned `source=` keeps that source only.
    fn apply_retrieval_policy(
        &self,
        mut results: Vec<SearchResult>,
        limit: usize,
        source: Option<&str>,
    ) -> Vec<SearchResult> {
        if let Some(src) = source {
            results.retain(|r| r.atom.source == src);
            results.truncate(limit);
            return results;
        }
        results.retain(|r| !self.is_noisy_source(&r.atom.source));
        results = diversify_by_source(results, limit);
        results.truncate(limit);
        results
    }

    /// Push the noisy-source policy into the store predicates for unpinned reads.
    fn with_policy_exclusions(&self, filter: SearchFilter, source: Option<&str>) -> SearchFilter {
        if source.is_some() || filter.source.is_some() {
            return filter;
        }
        filter.with_excluded_sources(self.noisy_sources.iter().map(String::as_str))
    }

    /// Run hybrid retrieval with the noisy-source policy pushed down, widening
    /// only while the policy leaves the requested limit underfilled.
    async fn hybrid_hits_with_policy(
        &self,
        query: &str,
        limit: usize,
        source: Option<&str>,
        filter: SearchFilter,
    ) -> Result<(Vec<SearchResult>, Vec<String>)> {
        let limit = limit.max(1);
        let filter = self.with_policy_exclusions(filter, source);
        let initial = if source.is_some() {
            limit.saturating_mul(8).min(80)
        } else {
            limit.saturating_mul(4).min(40)
        };
        let mut fetch = initial.max(limit).min(HYBRID_MAX_FETCH);
        loop {
            let (results, degraded) = self
                .hybrid_hits_outcome(query, fetch, filter.clone())
                .await?;
            let raw_len = results.len();
            let policy = self.apply_retrieval_policy(results, limit, source);
            if policy.len() >= limit || raw_len < fetch || fetch >= HYBRID_MAX_FETCH {
                return Ok((policy, degraded));
            }
            fetch = fetch.saturating_mul(2).min(HYBRID_MAX_FETCH);
        }
    }

    async fn touch_non_noisy(&self, results: &[SearchResult]) {
        let ids: Vec<String> = results
            .iter()
            .filter(|r| !self.is_noisy_source(&r.atom.source))
            .map(|r| r.atom.id.clone())
            .collect();
        self.touch_access_many(&ids).await;
    }

    /// Hybrid search + markdown context expand (no activity record).
    async fn hybrid_hits_filtered(
        &self,
        query: &str,
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<SearchResult>> {
        Ok(self.hybrid_hits_outcome(query, limit, filter).await?.0)
    }

    /// Hybrid search + context expand, also returning degraded arms.
    async fn hybrid_hits_outcome(
        &self,
        query: &str,
        limit: usize,
        filter: SearchFilter,
    ) -> Result<(Vec<SearchResult>, Vec<String>)> {
        let hub_filter = filter.clone();
        let outcome = hybrid_search_outcome(
            &self.store,
            &self.embedder,
            &self.reranker,
            query,
            limit,
            filter,
        )
        .await?;
        let degraded = outcome.degraded;
        let mut results =
            expand_markdown_context_scoped(&self.store, outcome.results, &hub_filter).await?;
        // Hub RBAC (#115): enforce the caller's lane in Rust as well as in the
        // store's SQL. No-op without a hub team scope. Summary merges leave the
        // scope fields unchanged, so one pass after expansion is sufficient.
        results.retain(|r| hub_filter.admits(&r.atom));
        stamp_degraded(&mut results, &degraded);
        Ok((results, degraded))
    }

    /// Search returning token-capped views (primary MCP payload).
    pub async fn search_views(&self, query: &str, limit: usize) -> Result<Vec<AgentAtomView>> {
        self.search_views_filtered(query, limit, false).await
    }

    pub async fn search_views_filtered(
        &self,
        query: &str,
        limit: usize,
        include_quarantine: bool,
    ) -> Result<Vec<AgentAtomView>> {
        self.search_views_scoped(query, limit, include_quarantine, None)
            .await
    }

    pub async fn search_views_scoped(
        &self,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        source: Option<&str>,
    ) -> Result<Vec<AgentAtomView>> {
        Ok(self
            .search_views_outcome(query, limit, include_quarantine, source)
            .await?
            .0)
    }

    /// Like [`Self::search_views_scoped`] plus the degraded arms, which an empty
    /// result list cannot carry on its own.
    pub async fn search_views_outcome(
        &self,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        source: Option<&str>,
    ) -> Result<(Vec<AgentAtomView>, Vec<String>)> {
        let (results, degraded) = self
            .search_scoped_hub_outcome(query, limit, include_quarantine, source, None)
            .await?;
        Ok((results.iter().map(view_from_result).collect(), degraded))
    }

    /// Total atoms in the store (dashboard / status).
    pub async fn atom_count(&self) -> Result<u64> {
        self.store.count().await
    }

    /// Reconcile state of each source (status).
    pub async fn reconcile_overview(
        &self,
        modes: &[(String, crate::pipeline::ReconcileMode)],
    ) -> Result<Vec<crate::pipeline::SourceReconcile>> {
        crate::pipeline::reconcile_overview(self.store.as_ref(), modes).await
    }

    pub async fn lane_counts(&self) -> Result<(u64, u64, u64)> {
        let trusted = self
            .store
            .count_by_lane(crate::types::TrustLane::Trusted)
            .await?;
        let quarantine = self
            .store
            .count_by_lane(crate::types::TrustLane::Quarantine)
            .await?;
        let merge_pending = self.store.count_merge_candidates_pending().await?;
        Ok((trusted, quarantine, merge_pending))
    }

    /// Return up to `limit` atoms ordered newest-first (dashboard default view).
    pub async fn list_atoms(&self, limit: usize) -> Result<Vec<KnowledgeAtom>> {
        self.list_atoms_filtered(limit, false, None).await
    }

    pub async fn list_atoms_filtered(
        &self,
        limit: usize,
        include_quarantine: bool,
        hub_team_id: Option<&str>,
    ) -> Result<Vec<KnowledgeAtom>> {
        let filter = SearchFilter::trusted(!include_quarantine).with_hub_team(hub_team_id);
        let mut atoms = self.store.list_atoms(limit, filter.clone()).await?;
        atoms.retain(|a| filter.admits(a));
        Ok(atoms)
    }

    pub async fn list_atoms_for_caller(
        &self,
        limit: usize,
        include_quarantine: bool,
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
    ) -> Result<Vec<KnowledgeAtom>> {
        let filter = SearchFilter::trusted(!include_quarantine)
            .with_hub_team(hub_team_id)
            .with_provenance_caller(None, caller_ctx);
        self.store.list_atoms_visible(limit, filter).await
    }

    /// Explicit promote (never called from remember).
    pub async fn promote(
        &self,
        atom_id: &str,
        actor: &str,
        reason: Option<&str>,
    ) -> Result<PromoteResult> {
        let res = promote_atom(self.store.as_ref(), atom_id, actor, reason).await?;
        self.activity
            .record("promote", atom_id, vec![atom_id.to_string()], None);
        Ok(res)
    }

    /// Which synthesizer an ask would use now (`openrouter` or `extractive`).
    pub fn synthesizer_name(&self) -> &str {
        self.synthesizer.name()
    }

    /// Hot / warm / cold for one atom under the configured [`TierPolicy`].
    pub fn memory_tier(&self, atom: &KnowledgeAtom) -> MemoryTier {
        classify_atom(atom, Utc::now(), &self.tier_policy)
    }

    pub fn store(&self) -> Arc<dyn Store> {
        Arc::clone(&self.store)
    }

    pub(crate) fn store_ref(&self) -> &dyn Store {
        self.store.as_ref()
    }

    /// Embedder handle for loopback ingest (skip-on-quarantine applied by caller).
    pub fn embedder(&self) -> Arc<dyn Embedder> {
        Arc::clone(&self.embedder)
    }

    /// Search with optional quarantine inclusion (HTTP / MCP).
    pub async fn search_filtered(
        &self,
        query: &str,
        limit: usize,
        include_quarantine: bool,
    ) -> Result<Vec<SearchResult>> {
        self.search_scoped(query, limit, include_quarantine, None)
            .await
    }

    /// Search, optionally pinned to one connector `source`.
    /// Unscoped results are diversified so pond/dayflow cannot fill every slot.
    pub async fn search_scoped(
        &self,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        source: Option<&str>,
    ) -> Result<Vec<SearchResult>> {
        self.search_scoped_hub(query, limit, include_quarantine, source, None)
            .await
    }

    pub async fn search_scoped_hub(
        &self,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        source: Option<&str>,
        hub_team_id: Option<&str>,
    ) -> Result<Vec<SearchResult>> {
        Ok(self
            .search_scoped_hub_outcome(query, limit, include_quarantine, source, hub_team_id)
            .await?
            .0)
    }

    /// Like [`Self::search_scoped_hub`] plus the degraded arms (empty when healthy).
    pub async fn search_scoped_hub_outcome(
        &self,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        source: Option<&str>,
        hub_team_id: Option<&str>,
    ) -> Result<(Vec<SearchResult>, Vec<String>)> {
        self.search_scoped_hub_ctx(query, limit, include_quarantine, source, hub_team_id, None)
            .await
    }

    /// Like [`Self::search_scoped_hub_outcome`] with the caller's provenance scope.
    pub async fn search_scoped_hub_ctx(
        &self,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        source: Option<&str>,
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
    ) -> Result<(Vec<SearchResult>, Vec<String>)> {
        let filter = SearchFilter::trusted(!include_quarantine)
            .with_hub_team(hub_team_id)
            .with_provenance_caller(None, caller_ctx);
        let src = source.map(str::trim).filter(|s| !s.is_empty());
        let (results, degraded) = self
            .hybrid_hits_with_policy(query, limit, src, filter)
            .await?;
        let ids: Vec<String> = results.iter().map(|r| r.atom.id.clone()).collect();
        self.touch_non_noisy(&results).await;
        self.activity.record("search", query, ids, None);
        Ok((results, degraded))
    }

    /// Search with an explicit filter (temporal flags from CLI, tests).
    pub async fn search_with_filter(
        &self,
        query: &str,
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<SearchResult>> {
        let (results, _) = self
            .hybrid_hits_with_policy(query, limit, None, filter)
            .await?;
        let ids: Vec<String> = results.iter().map(|r| r.atom.id.clone()).collect();
        self.touch_non_noisy(&results).await;
        self.activity.record("search", query, ids, None);
        Ok(results)
    }

    pub async fn ask_with_team(&self, question: &str, hub_team_id: Option<&str>) -> Result<Answer> {
        let filter = SearchFilter::default().with_hub_team(hub_team_id);
        self.ask_with_filter(question, filter).await
    }

    /// Ask with an explicit filter (temporal flags from CLI, tests).
    pub async fn ask_with_filter(&self, question: &str, filter: SearchFilter) -> Result<Answer> {
        let filter = self.with_policy_exclusions(filter, None);
        let primary = self
            .hybrid_hits_filtered(question, 16, filter.clone())
            .await?;
        let primary = self.apply_retrieval_policy(primary, 8, None);
        let hits = multi_hop_expand(self, primary, 8, filter.clone()).await?;
        let hits = self.apply_retrieval_policy(hits, 8, None);
        let (governed, _gov_meta) = self
            .govern_hits(GovernorOp::Ask, question, hits, None, false)
            .await;
        let kept: Vec<SearchResult> = governed
            .active
            .iter()
            .chain(governed.shadow.iter())
            .cloned()
            .collect();
        let mut answer = self
            .synthesizer
            .synthesize_governed(question, &governed.active, &governed.shadow)
            .await?;
        if answer.graph_chain.is_empty() {
            answer.graph_chain = crate::synthesize::graph_chain_from_hits(&governed.active);
        }
        answer.gaps = crate::query::analyze_gaps(question, &governed.active);
        let ids: Vec<String> = kept.iter().map(|r| r.atom.id.clone()).collect();
        let detail: Option<String> = {
            let t: String = answer.answer.chars().take(160).collect();
            if t.is_empty() {
                None
            } else {
                Some(t)
            }
        };
        self.touch_non_noisy(&kept).await;
        self.activity.record("ask", question, ids, detail);
        Ok(answer)
    }

    /// `ask` with opt-in ephemeral web augmentation (`ask --web`).
    ///
    /// Local retrieval runs first. When the local context is judged thin —
    /// Jev `noul` when a judge is configured, else a minimum-hit floor — one
    /// Perplexity `/search` call appends `source=web` pseudo-hits to the
    /// synthesizer context. Web hits are never written to the store and are
    /// excluded from `touch_access`, activity ids, `graph_chain`, and quality
    /// boosts; citations carry `source=web` + `url` via `metadata.source_uri`.
    pub async fn ask_with_web(
        &self,
        question: &str,
        hub_team_id: Option<&str>,
        min_local_hits: usize,
    ) -> Result<Answer> {
        let filter = SearchFilter::default().with_hub_team(hub_team_id);
        self.ask_with_web_filtered(question, filter, min_local_hits)
            .await
    }

    /// `ask --web` with an explicit filter (temporal flags from CLI).
    pub async fn ask_with_web_filtered(
        &self,
        question: &str,
        filter: SearchFilter,
        min_local_hits: usize,
    ) -> Result<Answer> {
        let filter = self.with_policy_exclusions(filter, None);
        let primary = self
            .hybrid_hits_filtered(question, 16, filter.clone())
            .await?;
        let primary = self.apply_retrieval_policy(primary, 8, None);
        let hits = multi_hop_expand(self, primary, 8, filter.clone()).await?;
        let hits = self.apply_retrieval_policy(hits, 8, None);
        let (governed, _) = self
            .govern_hits(GovernorOp::Ask, question, hits, None, false)
            .await;
        let local_active = governed.active.clone();

        let sufficient = self
            .local_context_sufficient(question, &local_active, min_local_hits)
            .await;
        let mut web_hits: Vec<crate::web::WebHit> = Vec::new();
        if !sufficient && self.web_searcher.is_live() {
            match self.web_searcher.search(question, 3).await {
                Ok(h) => web_hits = h,
                Err(e) => {
                    tracing::warn!("web search failed: {e:#} — answering locally");
                }
            }
        } else if !sufficient && !self.web_searcher.is_live() {
            tracing::info!("local context thin but no PERPLEXITY_API_KEY — answering locally");
        }

        let mut citable = local_active.clone();
        citable.extend(web_hits.iter().map(web_hit_to_result));
        let mut answer = self
            .synthesizer
            .synthesize_governed(question, &citable, &governed.shadow)
            .await?;
        // Provenance and gaps are local-only: web pseudo-hits never enter
        // graph_chain, and gaps describe what *the brain* lacks — web hits
        // patched over them but nothing was learned.
        answer.graph_chain = crate::synthesize::graph_chain_from_hits(&local_active);
        answer.gaps = crate::query::analyze_gaps(question, &local_active);
        let kept: Vec<SearchResult> = governed
            .active
            .iter()
            .chain(governed.shadow.iter())
            .cloned()
            .collect();
        let ids: Vec<String> = kept.iter().map(|r| r.atom.id.clone()).collect();
        let detail: Option<String> = {
            let t: String = answer.answer.chars().take(160).collect();
            if t.is_empty() {
                None
            } else {
                Some(format!("web={} {}", web_hits.len(), t))
            }
        };
        self.touch_non_noisy(&kept).await;
        self.activity.record("ask_web", question, ids, detail);
        Ok(answer)
    }

    /// Is the local context enough to answer, or should we spend a web call?
    /// Judge `noul` when live; otherwise a minimum-hit floor.
    async fn local_context_sufficient(
        &self,
        question: &str,
        hits: &[SearchResult],
        min_local_hits: usize,
    ) -> bool {
        if hits.len() < min_local_hits {
            return false;
        }
        if !self.judge.is_live() {
            return true;
        }
        let state = serde_json::json!({
            "question": question,
            "excerpts": hits.iter().take(4).map(|r| {
                serde_json::json!({
                    "title": r.atom.title,
                    "excerpt": r.atom.content.chars().take(300).collect::<String>(),
                })
            }).collect::<Vec<_>>(),
        });
        let questions = vec![(
            "sufficient".to_string(),
            crate::eval::judge::Question::Noul {
                instructions:
                    "Do the excerpts contain enough information to answer the question directly?"
                        .into(),
                on_true: "Sufficient — answer locally".into(),
                on_false: "Insufficient — needs outside context".into(),
            },
        )];
        match self.judge.decide(&state, &questions).await {
            Ok(answers) => answers
                .noul
                .get("sufficient")
                .and_then(serde_json::Value::as_f64)
                .map(|p| p >= 0.5)
                .unwrap_or(true),
            Err(e) => {
                tracing::warn!("sufficiency judge failed: {e:#} — answering locally");
                true
            }
        }
    }

    /// Hub lane plus the caller's provenance scope, for reads outside search.
    pub(crate) fn caller_read_filter(
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
    ) -> SearchFilter {
        SearchFilter::default()
            .with_hub_team(hub_team_id)
            .with_provenance_caller(None, caller_ctx)
    }

    /// Whether a restricted caller may not see atom `id`. A missing atom is
    /// hidden too, so the two look the same. Unrestricted callers get `false`.
    pub(crate) async fn hidden_from(&self, id: &str, filter: &SearchFilter) -> Result<bool> {
        if filter.hub_team_scope().is_none() && filter.provenance_scope.is_none() {
            return Ok(false);
        }
        let atom = self.store.get(id.trim()).await?;
        Ok(!atom.is_some_and(|a| filter.atom_visible(&a)))
    }

    pub async fn ask_for_caller(
        &self,
        question: &str,
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
        web: bool,
    ) -> Result<Answer> {
        let filter = Self::caller_read_filter(hub_team_id, caller_ctx);
        if web {
            self.ask_with_web_filtered(question, filter, 2).await
        } else {
            self.ask_with_filter(question, filter).await
        }
    }

    pub async fn who_knows_for_caller(
        &self,
        topic: &str,
        limit: usize,
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
    ) -> Result<Vec<WhoKnowsEntry>> {
        let filter = Self::caller_read_filter(hub_team_id, caller_ctx);
        let limit = limit.max(1);
        let (hits, _) = self
            .hybrid_hits_with_policy(topic, limit, None, filter)
            .await?;
        let ids: Vec<String> = hits.iter().map(|r| r.atom.id.clone()).collect();
        self.touch_non_noisy(&hits).await;
        self.activity.record("who_knows", topic, ids, None);
        Ok(who_knows_from_hits(&hits))
    }

    /// Cite by source key; returns `None` when out of scope for the caller.
    pub async fn cite_for_caller(
        &self,
        source: &str,
        source_id: &str,
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
    ) -> Result<Option<Citation>> {
        let filter = Self::caller_read_filter(hub_team_id, caller_ctx);
        let Some(atom) = self
            .store
            .get_by_source_id_scoped(source, source_id, &filter)
            .await?
        else {
            self.activity.record(
                "cite",
                &format!("{source}/{source_id}"),
                vec![],
                Some("miss".into()),
            );
            return Ok(None);
        };
        if !filter.atom_visible(&atom) {
            self.activity.record(
                "cite",
                &format!("{source}/{source_id}"),
                vec![],
                Some("out_of_scope".into()),
            );
            return Ok(None);
        }
        let id = atom.id.clone();
        let _ = self.store.touch_access(&id).await;
        self.activity
            .record("cite", &format!("{source}/{source_id}"), vec![id], None);
        Ok(Some(citation_from_atom(&atom, 1.0, true)))
    }

    pub async fn who_knows_with_team(
        &self,
        topic: &str,
        limit: usize,
        hub_team_id: Option<&str>,
    ) -> Result<Vec<WhoKnowsEntry>> {
        let filter = SearchFilter::default().with_hub_team(hub_team_id);
        let limit = limit.max(1);
        let (hits, _) = self
            .hybrid_hits_with_policy(topic, limit, None, filter)
            .await?;
        let ids: Vec<String> = hits.iter().map(|r| r.atom.id.clone()).collect();
        self.touch_non_noisy(&hits).await;
        self.activity.record("who_knows", topic, ids, None);
        Ok(who_knows_from_hits(&hits))
    }

    /// Agent-optimized recall: project-scoped search returning token-capped views.
    ///
    /// The `project_id` predicate is pushed into SQL (see [`SearchFilter::with_project`])
    /// so scoping happens before any candidate truncation. Filtering after truncation —
    /// the previous prototype behaviour — returned `[]` whenever other sessions'
    /// atoms filled the candidate window, which is exactly the shared-box case.
    ///
    /// This is namespacing, not isolation: any local process running as the same
    /// unix user can pass any project string.
    pub async fn recall_for_agent(
        &self,
        project: &str,
        query: &str,
        limit: usize,
        include_quarantine: bool,
    ) -> Result<Vec<AgentAtomView>> {
        Ok(self
            .recall_for_agent_outcome(project, query, limit, include_quarantine, None)
            .await?
            .0)
    }

    /// Like [`Self::recall_for_agent`] limited to a hub caller's lane (#115),
    /// plus the degraded arms (empty when healthy).
    pub async fn recall_for_agent_outcome(
        &self,
        project: &str,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        hub_team_id: Option<&str>,
    ) -> Result<(Vec<AgentAtomView>, Vec<String>)> {
        let (views, degraded, _) = self
            .recall_for_agent_ctx(
                project,
                query,
                limit,
                include_quarantine,
                hub_team_id,
                None,
                false,
            )
            .await?;
        Ok((views, degraded))
    }

    /// Like [`Self::recall_for_agent_outcome`] with the caller's provenance scope.
    #[allow(clippy::too_many_arguments)]
    pub async fn recall_for_agent_ctx(
        &self,
        project: &str,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
        bypass_governor: bool,
    ) -> Result<(Vec<AgentAtomView>, Vec<String>, GovernorHttpMeta)> {
        let project = normalize_project(project);
        let filter = SearchFilter::trusted(!include_quarantine)
            .with_project(Some(&project))
            .with_hub_team(hub_team_id)
            .with_provenance_caller(None, caller_ctx);
        let limit = limit.max(1);
        let (mut results, mut degraded) = self
            .hybrid_hits_with_policy(query, limit, None, filter)
            .await?;
        // Belt and braces: SQL already scoped, this catches any store impl that ignores it.
        results.retain(|r| r.atom.project_id() == project);
        let (governed, gov_meta) = self
            .govern_recall_hits(query, results, &mut degraded, caller_ctx, bypass_governor)
            .await;
        let results = governed.active;
        let ids: Vec<String> = results.iter().map(|r| r.atom.id.clone()).collect();
        let detail = gov_activity_detail(&gov_meta);
        self.touch_non_noisy(&results).await;
        self.activity.record(
            "recall",
            query,
            ids,
            Some(format!("project={project}{detail}")),
        );
        Ok((
            results.iter().map(view_from_result).collect(),
            degraded,
            gov_meta,
        ))
    }

    async fn govern_recall_hits(
        &self,
        task: &str,
        hits: Vec<SearchResult>,
        degraded: &mut Vec<String>,
        caller_ctx: Option<&WriteContext>,
        bypass_arg: bool,
    ) -> (GovernedHits, GovernorHttpMeta) {
        let (governed, meta) = self
            .govern_hits(GovernorOp::Recall, task, hits, caller_ctx, bypass_arg)
            .await;
        if meta.outcome == GovernorOutcome::FailOpen {
            degraded.push("governor".into());
        }
        // Recall surfaces return active atoms only (shadow stays internal to ask).
        let active_only = GovernedHits {
            active: governed.active,
            shadow: Vec::new(),
            outcome: governed.outcome,
            counts: governed.counts,
        };
        (active_only, meta)
    }

    async fn govern_hits(
        &self,
        op: GovernorOp,
        task: &str,
        hits: Vec<SearchResult>,
        caller_ctx: Option<&WriteContext>,
        bypass_arg: bool,
    ) -> (GovernedHits, GovernorHttpMeta) {
        let cfg = self
            .config
            .as_deref()
            .map(|c| c.governor.clone())
            .unwrap_or_default();
        let op_enabled = match op {
            GovernorOp::Recall => cfg.govern_recall,
            GovernorOp::Ask => cfg.govern_ask,
        };
        if !crate::features::enabled("memory_governor") || !op_enabled {
            return (
                GovernedHits::passthrough(hits, GovernorOutcome::Off),
                GovernorHttpMeta::off(),
            );
        }
        let bypass = bypass_arg || caller_ctx.map(|c| c.governor_bypass).unwrap_or(false);
        if bypass {
            return (
                GovernedHits::passthrough(hits, GovernorOutcome::Bypassed),
                GovernorHttpMeta {
                    outcome: GovernorOutcome::Bypassed,
                    counts: None,
                },
            );
        }
        if hits.is_empty() {
            return (
                GovernedHits::passthrough(hits, GovernorOutcome::SkippedEmpty),
                GovernorHttpMeta {
                    outcome: GovernorOutcome::SkippedEmpty,
                    counts: Some(Default::default()),
                },
            );
        }
        if !self.governor.is_live() {
            return (
                GovernedHits::passthrough(hits, GovernorOutcome::Off),
                GovernorHttpMeta::off(),
            );
        }

        let max = cfg
            .max_candidates
            .unwrap_or(crate::governor::DEFAULT_MAX_CANDIDATES);
        let candidates =
            candidates_from_hits(&hits, max, crate::governor::DEFAULT_EXCERPT_CAP_GOVERNOR);
        let started = std::time::Instant::now();
        let (plan, outcome) = match self.governor.plan(op, task, &candidates).await {
            Ok(p) => (p, GovernorOutcome::Applied),
            Err(e) => {
                tracing::warn!(
                    op = op.as_str(),
                    governor = self.governor.name(),
                    error = %e,
                    "memory governor fail-open"
                );
                let ids: Vec<String> = candidates.iter().map(|c| c.id.clone()).collect();
                let p = crate::governor::RawMemoryPlan {
                    active: ids.clone(),
                    shadow: vec![],
                    unused: vec![],
                }
                .reconcile(&ids);
                (p, GovernorOutcome::FailOpen)
            }
        };
        let counts = crate::governor::GovernorCounts {
            active: plan.active_count,
            shadow: plan.shadow_count,
            unused: plan.unused_count,
        };
        crate::governor::metrics::record_call(
            op,
            outcome,
            started.elapsed().as_millis() as u64,
            counts,
        );
        let (active, shadow) = partition_hits(hits, &plan);
        let meta = GovernorHttpMeta {
            outcome,
            counts: Some(counts),
        };
        (
            GovernedHits {
                active,
                shadow,
                outcome,
                counts,
            },
            meta,
        )
    }

    /// The configured memory-tier policy.
    pub fn tier_policy(&self) -> TierPolicy {
        self.tier_policy.clone()
    }

    /// Hot / warm / cold counts under the configured [`TierPolicy`].
    pub async fn tier_counts(&self) -> Result<(u64, u64, u64)> {
        self.store.count_by_tier(self.tier_policy.clone()).await
    }

    /// Graph stubs for the Brain UI (foveated whole-brain load).
    pub async fn list_graph_nodes(
        &self,
        tier: Option<MemoryTier>,
        limit: usize,
        include_quarantine: bool,
        source: Option<&str>,
        exclude_source: Option<&str>,
    ) -> Result<Vec<GraphNode>> {
        self.list_graph_nodes_for_caller(
            tier,
            limit,
            include_quarantine,
            source,
            exclude_source,
            None,
        )
        .await
    }

    pub async fn list_graph_nodes_for_caller(
        &self,
        tier: Option<MemoryTier>,
        limit: usize,
        include_quarantine: bool,
        source: Option<&str>,
        exclude_source: Option<&str>,
        caller_ctx: Option<&WriteContext>,
    ) -> Result<Vec<GraphNode>> {
        self.store
            .list_graph_nodes(
                tier,
                limit,
                SearchFilter::trusted(!include_quarantine)
                    .with_source(source)
                    .with_exclude_source(exclude_source)
                    .with_provenance_caller(None, caller_ctx),
                self.tier_policy.clone(),
            )
            .await
    }

    /// One citation, limited to a hub caller's lane (#115). An atom outside the
    /// lane is reported as a miss, indistinguishable from a missing atom.
    pub async fn cite_scoped(
        &self,
        source: &str,
        source_id: &str,
        hub_team_id: Option<&str>,
    ) -> Result<Option<Citation>> {
        let filter = SearchFilter::default().with_hub_team(hub_team_id);
        let found = self
            .store
            .get_by_source_id_scoped(source, source_id, &filter)
            .await?;
        let Some(atom) = found else {
            self.activity.record(
                "cite",
                &format!("{source}/{source_id}"),
                vec![],
                Some("miss".into()),
            );
            return Ok(None);
        };
        let id = atom.id.clone();
        let _ = self.store.touch_access(&id).await;
        self.activity
            .record("cite", &format!("{source}/{source_id}"), vec![id], None);
        Ok(Some(citation_from_atom(&atom, 1.0, true)))
    }

    /// Bump access timestamp (UI focus / explicit touch).
    pub async fn touch_access(&self, id: &str) -> Result<Option<KnowledgeAtom>> {
        self.touch_access_for_caller(id, None).await
    }

    pub async fn touch_access_for_caller(
        &self,
        id: &str,
        caller_ctx: Option<&WriteContext>,
    ) -> Result<Option<KnowledgeAtom>> {
        let filter = SearchFilter::default().with_provenance_caller(None, caller_ctx);
        let Some(atom) = self.store.get(id).await? else {
            return Ok(None);
        };
        if !filter.atom_visible(&atom) {
            return Ok(None);
        }
        self.store.touch_access(id).await?;
        self.store.get(id).await
    }

    async fn touch_access_many(&self, ids: &[String]) {
        for id in ids {
            let _ = self.store.touch_access(id).await;
        }
    }
}

fn view_from_result(r: &SearchResult) -> AgentAtomView {
    let mut view = AgentAtomView::from_atom(&r.atom, r.score, DEFAULT_EXCERPT_CAP);
    view.degraded = r.degraded.clone();
    view
}

/// Cap how many hits any one connector can take in an unscoped search.
const MAX_HITS_PER_SOURCE: usize = 3;

pub(crate) fn diversify_by_source(results: Vec<SearchResult>, limit: usize) -> Vec<SearchResult> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut kept = Vec::new();
    let mut overflow = Vec::new();
    for r in results {
        let n = counts.get(&r.atom.source).copied().unwrap_or(0);
        if n < MAX_HITS_PER_SOURCE {
            counts.insert(r.atom.source.clone(), n + 1);
            kept.push(r);
            if kept.len() >= limit {
                return kept;
            }
        } else {
            overflow.push(r);
        }
    }
    for r in overflow {
        if kept.len() >= limit {
            break;
        }
        kept.push(r);
    }
    kept
}

fn citation_from_atom(atom: &KnowledgeAtom, score: f64, include_url: bool) -> Citation {
    let view = AgentAtomView::from_atom(atom, score, DEFAULT_EXCERPT_CAP);
    let mut c = Citation::from_atom(atom, view.excerpt);
    if !include_url {
        c.url = None;
    }
    c
}

#[cfg(feature = "blood-core")]
impl BrainService {
    /// Validate one host-built read plan through Blood, exact-match only.
    ///
    /// Any transport error, rejection, or plan mismatch logs and returns `None`
    /// so the caller executes the existing Rust path with original arguments.
    async fn plan_blood_read(&self, expected: BloodQlPlan) -> Option<BloodQlPlan> {
        if !crate::blood_core::runtime_enabled() {
            return None;
        }
        let core = match BloodCore::from_env() {
            Ok(core) => core,
            Err(error) => {
                tracing::warn!(%error, "Blood read plan unavailable; using Rust read path");
                return None;
            }
        };
        match crate::blood_core::plan_read_exact(&core, &expected).await {
            Ok(plan) => Some(plan),
            Err(error) => {
                tracing::warn!(
                    %error,
                    op = ?expected.op,
                    "Blood read plan not applied; using Rust read path"
                );
                None
            }
        }
    }

    /// CLI search read path with optional BloodQL plan validation.
    pub async fn search_views_via_blood(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<AgentAtomView>> {
        self.search_views_scoped_via_blood(query, limit, false, None)
            .await
    }

    /// Search views with optional BloodQL plan validation.
    pub async fn search_views_scoped_via_blood(
        &self,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        source: Option<&str>,
    ) -> Result<Vec<AgentAtomView>> {
        Ok(self
            .search_views_hub_ctx_via_blood(query, limit, include_quarantine, source, None, None)
            .await?
            .0)
    }

    /// Search views with caller lane/provenance scope and BloodQL validation.
    pub async fn search_views_hub_ctx_via_blood(
        &self,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        source: Option<&str>,
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
    ) -> Result<(Vec<AgentAtomView>, Vec<String>)> {
        let (results, degraded) = self
            .search_scoped_hub_ctx_via_blood(
                query,
                limit,
                include_quarantine,
                source,
                hub_team_id,
                caller_ctx,
            )
            .await?;
        Ok((results.iter().map(view_from_result).collect(), degraded))
    }

    /// HTTP/MCP/CLI scoped search read path returning raw store hits.
    pub async fn search_scoped_via_blood(
        &self,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        source: Option<&str>,
    ) -> Result<Vec<SearchResult>> {
        Ok(self
            .search_scoped_hub_ctx_via_blood(query, limit, include_quarantine, source, None, None)
            .await?
            .0)
    }

    /// Scoped search with caller lane/provenance scope and BloodQL validation.
    pub async fn search_scoped_hub_ctx_via_blood(
        &self,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        source: Option<&str>,
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
    ) -> Result<(Vec<SearchResult>, Vec<String>)> {
        if let Ok(plan_limit) = u64::try_from(limit) {
            let expected = BloodQlPlan {
                op: BloodQlOp::Search,
                query: query.to_string(),
                project: None,
                limit: plan_limit,
                trusted_only: !include_quarantine,
                tags: Vec::new(),
            };
            if let Some(plan) = self.plan_blood_read(expected).await {
                return self
                    .search_scoped_hub_ctx(
                        &plan.query,
                        plan.limit as usize,
                        !plan.trusted_only,
                        source,
                        hub_team_id,
                        caller_ctx,
                    )
                    .await;
            }
        }
        self.search_scoped_hub_ctx(
            query,
            limit,
            include_quarantine,
            source,
            hub_team_id,
            caller_ctx,
        )
        .await
    }

    /// MCP recall read path with optional BloodQL plan validation.
    pub async fn recall_for_agent_via_blood(
        &self,
        project: &str,
        query: &str,
        limit: usize,
        include_quarantine: bool,
    ) -> Result<Vec<AgentAtomView>> {
        Ok(self
            .recall_for_agent_ctx_via_blood(
                project,
                query,
                limit,
                include_quarantine,
                None,
                None,
                false,
            )
            .await?
            .0)
    }

    /// Recall with caller lane/provenance scope and BloodQL validation.
    #[allow(clippy::too_many_arguments)]
    pub async fn recall_for_agent_ctx_via_blood(
        &self,
        project: &str,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
        bypass_governor: bool,
    ) -> Result<(Vec<AgentAtomView>, Vec<String>, GovernorHttpMeta)> {
        let normalized_project = normalize_project(project);
        let effective_limit = limit.max(1);
        if let Ok(plan_limit) = u64::try_from(effective_limit) {
            let expected = BloodQlPlan {
                op: BloodQlOp::Recall,
                query: query.to_string(),
                project: Some(normalized_project.clone()),
                limit: plan_limit,
                trusted_only: !include_quarantine,
                tags: Vec::new(),
            };
            if let Some(plan) = self.plan_blood_read(expected).await {
                let planned_project = plan.project.as_deref().unwrap_or(&normalized_project);
                return self
                    .recall_for_agent_ctx(
                        planned_project,
                        &plan.query,
                        plan.limit as usize,
                        !plan.trusted_only,
                        hub_team_id,
                        caller_ctx,
                        bypass_governor,
                    )
                    .await;
            }
        }
        self.recall_for_agent_ctx(
            project,
            query,
            limit,
            include_quarantine,
            hub_team_id,
            caller_ctx,
            bypass_governor,
        )
        .await
    }

    /// MCP cite read path with optional BloodQL plan validation.
    pub async fn cite_via_blood(&self, source: &str, source_id: &str) -> Result<Option<Citation>> {
        self.cite_for_caller_via_blood(source, source_id, None, None)
            .await
    }

    /// Cite with caller lane/provenance scope and BloodQL validation.
    pub async fn cite_for_caller_via_blood(
        &self,
        source: &str,
        source_id: &str,
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
    ) -> Result<Option<Citation>> {
        let expected = BloodQlPlan {
            op: BloodQlOp::Cite,
            query: format!("{source}/{source_id}"),
            project: None,
            limit: 1,
            trusted_only: true,
            tags: Vec::new(),
        };
        if let Some(plan) = self.plan_blood_read(expected).await {
            if let Some((planned_source, planned_source_id)) = plan.query.split_once('/') {
                if planned_source == source && planned_source_id == source_id {
                    return self
                        .cite_for_caller(planned_source, planned_source_id, hub_team_id, caller_ctx)
                        .await;
                }
            }
            tracing::warn!(
                "Blood cite plan did not map back to source/source_id; using Rust cite path"
            );
        }
        self.cite_for_caller(source, source_id, hub_team_id, caller_ctx)
            .await
    }

    /// MCP/CLI who_knows read path with optional BloodQL plan validation.
    pub async fn who_knows_via_blood(
        &self,
        topic: &str,
        limit: usize,
    ) -> Result<Vec<WhoKnowsEntry>> {
        self.who_knows_for_caller_via_blood(topic, limit, None, None)
            .await
    }

    /// Who-knows with caller lane/provenance scope and BloodQL validation.
    pub async fn who_knows_for_caller_via_blood(
        &self,
        topic: &str,
        limit: usize,
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
    ) -> Result<Vec<WhoKnowsEntry>> {
        let effective_limit = limit.max(1);
        if let Ok(plan_limit) = u64::try_from(effective_limit) {
            let expected = BloodQlPlan {
                op: BloodQlOp::WhoKnows,
                query: topic.to_string(),
                project: None,
                limit: plan_limit,
                trusted_only: true,
                tags: Vec::new(),
            };
            if let Some(plan) = self.plan_blood_read(expected).await {
                return self
                    .who_knows_for_caller(&plan.query, plan.limit as usize, hub_team_id, caller_ctx)
                    .await;
            }
        }
        self.who_knows_for_caller(topic, limit, hub_team_id, caller_ctx)
            .await
    }
}

#[cfg(not(feature = "blood-core"))]
impl BrainService {
    /// Feature-off builds stay on the original Rust read paths verbatim.
    pub async fn search_views_via_blood(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<AgentAtomView>> {
        self.search_views_scoped(query, limit, false, None).await
    }

    pub async fn search_views_scoped_via_blood(
        &self,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        source: Option<&str>,
    ) -> Result<Vec<AgentAtomView>> {
        self.search_views_scoped(query, limit, include_quarantine, source)
            .await
    }

    pub async fn search_views_hub_ctx_via_blood(
        &self,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        source: Option<&str>,
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
    ) -> Result<(Vec<AgentAtomView>, Vec<String>)> {
        let (results, degraded) = self
            .search_scoped_hub_ctx(
                query,
                limit,
                include_quarantine,
                source,
                hub_team_id,
                caller_ctx,
            )
            .await?;
        Ok((results.iter().map(view_from_result).collect(), degraded))
    }

    pub async fn search_scoped_via_blood(
        &self,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        source: Option<&str>,
    ) -> Result<Vec<SearchResult>> {
        self.search_scoped(query, limit, include_quarantine, source)
            .await
    }

    pub async fn search_scoped_hub_ctx_via_blood(
        &self,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        source: Option<&str>,
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
    ) -> Result<(Vec<SearchResult>, Vec<String>)> {
        self.search_scoped_hub_ctx(
            query,
            limit,
            include_quarantine,
            source,
            hub_team_id,
            caller_ctx,
        )
        .await
    }

    pub async fn recall_for_agent_via_blood(
        &self,
        project: &str,
        query: &str,
        limit: usize,
        include_quarantine: bool,
    ) -> Result<Vec<AgentAtomView>> {
        self.recall_for_agent(project, query, limit, include_quarantine)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn recall_for_agent_ctx_via_blood(
        &self,
        project: &str,
        query: &str,
        limit: usize,
        include_quarantine: bool,
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
        bypass_governor: bool,
    ) -> Result<(Vec<AgentAtomView>, Vec<String>, GovernorHttpMeta)> {
        self.recall_for_agent_ctx(
            project,
            query,
            limit,
            include_quarantine,
            hub_team_id,
            caller_ctx,
            bypass_governor,
        )
        .await
    }

    pub async fn cite_via_blood(&self, source: &str, source_id: &str) -> Result<Option<Citation>> {
        self.cite_scoped(source, source_id, None).await
    }

    pub async fn cite_for_caller_via_blood(
        &self,
        source: &str,
        source_id: &str,
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
    ) -> Result<Option<Citation>> {
        self.cite_for_caller(source, source_id, hub_team_id, caller_ctx)
            .await
    }

    pub async fn who_knows_via_blood(
        &self,
        topic: &str,
        limit: usize,
    ) -> Result<Vec<WhoKnowsEntry>> {
        self.who_knows_with_team(topic, limit, None).await
    }

    pub async fn who_knows_for_caller_via_blood(
        &self,
        topic: &str,
        limit: usize,
        hub_team_id: Option<&str>,
        caller_ctx: Option<&WriteContext>,
    ) -> Result<Vec<WhoKnowsEntry>> {
        self.who_knows_for_caller(topic, limit, hub_team_id, caller_ctx)
            .await
    }
}

#[async_trait::async_trait]
impl AgentRead for BrainService {
    async fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchResult>> {
        self.search_filtered(query, limit, false).await
    }

    async fn cite(&self, source: &str, source_id: &str) -> Result<Option<Citation>> {
        self.cite_scoped(source, source_id, None).await
    }

    async fn ask(&self, question: &str) -> Result<Answer> {
        self.ask_with_team(question, None).await
    }

    async fn who_knows(&self, topic: &str, limit: usize) -> Result<Vec<WhoKnowsEntry>> {
        self.who_knows_with_team(topic, limit, None).await
    }
}

#[async_trait::async_trait]
impl AgentWrite for BrainService {
    /// Legacy entry point. Resolves the write context from the environment so the
    /// closed-write policy applies to callers that predate [`WriteContext`].
    async fn remember(
        &self,
        title: &str,
        summary: &str,
        tags: &[String],
        metadata: &[(&str, &str)],
    ) -> Result<String> {
        self.remember_with(
            title,
            summary,
            tags,
            metadata,
            &WriteContext::from_env(WriteTransport::Mcp),
        )
        .await
    }
}

impl BrainService {
    /// Store an agent-authored atom, stamped with the caller's provenance.
    ///
    /// Under [`crate::write_policy::WriteMode::SharedClosed`] the resulting atom is
    /// forced into quarantine **regardless of the quality gate outcome**: on a shared
    /// store no agent-reachable path may write to the globally-searchable lane.
    /// Only `kurultai promote`, run by the operator, moves it out.
    pub async fn remember_with(
        &self,
        title: &str,
        summary: &str,
        tags: &[String],
        metadata: &[(&str, &str)],
        ctx: &WriteContext,
    ) -> Result<String> {
        if title.trim().is_empty() || summary.trim().is_empty() {
            return Err(KurultaiError::config(
                "remember requires non-empty title and summary",
            ));
        }

        // Clamp write payload — agents must distill, not dump chat.
        let title: String = title.chars().take(200).collect();
        let summary: String = summary.chars().take(4_000).collect();

        let mut meta = HashMap::new();
        for (k, v) in metadata {
            meta.insert((*k).to_string(), (*v).to_string());
        }
        // Always stamp a namespace so agent writes are recallable by project.
        // Caller-supplied project_id wins; otherwise KURULTAI_PROJECT, else "default".
        let project = resolve_project(meta.get(PROJECT_METADATA_KEY).map(String::as_str));
        meta.insert(PROJECT_METADATA_KEY.to_string(), project.clone());
        // Stamp last: caller-supplied agent_id / project_id must not forge provenance.
        ctx.stamp(&mut meta);

        let source = "agent";
        let source_id = format!(
            "remember/{}_{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(0),
            REMEMBER_SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let content = summary.clone();
        let id = atom_id(source, &source_id, &content);

        let mut atom = KnowledgeAtom {
            id: id.clone(),
            source: source.into(),
            source_id,
            title: title.clone(),
            summary: summary.chars().take(280).collect(),
            content,
            question: None,
            resolution: None,
            tags: tags.to_vec(),
            soft_labels: vec![],
            source_updated_at: Utc::now(),
            indexed_at: Utc::now(),
            embedding: None,
            metadata: meta,
            ..Default::default()
        };
        crate::provenance::stamp_atom(&mut atom, ctx, "agent_write");

        let outcome = evaluate(self.store.as_ref(), &atom).await?;
        apply_gate(&mut atom, outcome);

        // Containment: agent-reachable writes never land in the trusted lane on a
        // shared store, even when the quality gate would have passed them.
        if ctx.contains_writes() && atom.trust_lane == crate::types::TrustLane::Trusted {
            apply_gate(
                &mut atom,
                crate::quality::GateOutcome::Quarantine {
                    reason: crate::write_policy::CONTAINED_REASON.to_string(),
                },
            );
        }

        // KTD7: skip embed on quarantine (don't pay / pollute atoms_vec).
        if atom.trust_lane == crate::types::TrustLane::Trusted && self.embedder.is_live() {
            let text = crate::embed::embed_input(&atom);
            if let Ok(emb) = self.embedder.embed(&text).await {
                atom.embedding = Some(emb);
                atom.embed_model = Some(crate::embed::embed_model_id(self.embedder.as_ref()));
            }
        } else {
            atom.embedding = None;
        }

        let lane = atom.trust_lane.as_str().to_string();
        let q_reason = atom.quarantine_reason.clone();
        self.store.upsert(&atom).await?;
        let detail = match q_reason {
            Some(r) => Some(format!("{lane}:{r}")),
            None => Some(lane),
        };
        self.activity
            .record("remember", &title, vec![id.clone()], detail);
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::markdown::MarkdownConnector;
    use crate::connectors::Connector;
    use crate::embed::NullEmbedder;
    use crate::pipeline::IndexPipeline;
    use crate::rerank::NullReranker;
    use crate::store::SqliteVecStore;
    use crate::synthesize::ExtractiveSynthesizer;
    use crate::types::{SourceConfig, SourceKind};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    async fn brain_with_fixture() -> BrainService {
        static N: AtomicU64 = AtomicU64::new(0);
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault");
        let db_dir = std::env::temp_dir().join(format!(
            "kurultai-mcp-{}-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&db_dir).unwrap();
        let store = Arc::new(SqliteVecStore::open(db_dir.join("store.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let pipeline =
            IndexPipeline::new(Arc::clone(&store) as Arc<dyn Store>, Arc::clone(&embedder));

        let mut connector = MarkdownConnector::new();
        let mut extra = HashMap::new();
        extra.insert("root_path".into(), fixture.to_string_lossy().into_owned());
        connector
            .init(&SourceConfig {
                name: "notes".into(),
                kind: SourceKind::Markdown,
                enabled: true,
                poll_interval_secs: 60,
                extra,
            })
            .await
            .unwrap();
        pipeline
            .index_connector("notes", &connector, true)
            .await
            .unwrap();

        BrainService::new(
            store,
            embedder,
            Arc::new(NullReranker::new()),
            Arc::new(ExtractiveSynthesizer::new()),
        )
    }

    #[tokio::test]
    async fn search_returns_capped_views() {
        let brain = brain_with_fixture().await;
        let views = brain
            .search_views("KNOWN_PHRASE_KURULTAI_42", 5)
            .await
            .unwrap();
        assert!(!views.is_empty());
        assert!(views[0].excerpt.chars().count() <= DEFAULT_EXCERPT_CAP);
        // Full vault content must not appear as unbounded dump
        assert!(!views[0].excerpt.contains(&"x".repeat(500)));
    }

    #[tokio::test]
    async fn blank_query_returns_empty() {
        let brain = brain_with_fixture().await;
        let hits = brain.search("   ", 5).await.unwrap();
        assert!(hits.is_empty());
    }

    #[tokio::test]
    async fn fts_only_marks_matched_by_fts() {
        let brain = brain_with_fixture().await;
        let hits = brain.search("KNOWN_PHRASE_KURULTAI_42", 5).await.unwrap();
        assert!(!hits.is_empty());
        assert!(hits[0].matched_by.iter().any(|m| m == "fts"));
        assert!(!hits[0].matched_by.iter().any(|m| m == "vector"));
    }

    #[tokio::test]
    async fn ask_extractive_from_fixture() {
        let brain = brain_with_fixture().await;
        let answer = brain.ask("KNOWN_PHRASE_KURULTAI_42").await.unwrap();
        assert!(answer.confidence > 0.0);
        assert!(!answer.citations.is_empty());
        assert!(
            answer.answer.contains("KNOWN_PHRASE_KURULTAI_42")
                || answer
                    .citations
                    .iter()
                    .any(|c| c.excerpt.contains("KNOWN_PHRASE_KURULTAI_42"))
        );
    }

    #[tokio::test]
    async fn who_knows_returns_markdown_source() {
        let brain = brain_with_fixture().await;
        let entries = brain
            .who_knows("KNOWN_PHRASE_KURULTAI_42", 10)
            .await
            .unwrap();
        assert!(!entries.is_empty());
        assert!(entries.iter().any(|e| e.source == "notes"));
    }

    #[tokio::test]
    async fn remember_creates_agent_atom() {
        let brain = brain_with_fixture().await;
        let id = brain
            .remember(
                "Decision",
                "Use FTS-first boot without API keys so local search works offline for operators and agents.",
                &["architecture".into()],
                &[("via", "test")],
            )
            .await
            .unwrap();
        assert!(!id.is_empty());
        let hits = brain.search("FTS-first boot", 5).await.unwrap();
        let hit = hits
            .iter()
            .find(|h| h.atom.source == "agent" && h.atom.id == id)
            .expect("remembered atom searchable");
        assert_eq!(hit.atom.title, "Decision");
        assert!(hit.atom.tags.iter().any(|t| t == "architecture"));
        assert_eq!(
            hit.atom.metadata.get("via").map(String::as_str),
            Some("test")
        );
        assert!(hit.atom.source_id.starts_with("remember/"));

        let err = brain.remember(" ", "ok", &[], &[]).await.unwrap_err();
        assert!(err.to_string().contains("non-empty"));
    }

    #[test]
    fn diversify_caps_one_source_then_fills() {
        fn hit(id: &str, source: &str) -> SearchResult {
            SearchResult {
                atom: KnowledgeAtom {
                    id: id.into(),
                    source: source.into(),
                    ..Default::default()
                },
                score: 1.0,
                rank: 0,
                matched_by: vec!["fts".into()],
                degraded: Vec::new(),
            }
        }
        let pond: Vec<_> = (0..8).map(|i| hit(&format!("p{i}"), "pond")).collect();
        let notes = hit("n1", "notes");
        let mut input = pond;
        input.insert(3, notes);
        let out = super::diversify_by_source(input, 5);
        let pond_n = out.iter().filter(|r| r.atom.source == "pond").count();
        let notes_n = out.iter().filter(|r| r.atom.source == "notes").count();
        assert_eq!(notes_n, 1);
        assert_eq!(out.len(), 5);
        assert!(pond_n <= 4);
    }

    #[tokio::test]
    async fn unscoped_search_excludes_default_noisy_pond() {
        let brain = brain_with_fixture().await;
        let mut pond = crate::types::KnowledgeAtom {
            id: "pond-noise".into(),
            source: "pond".into(),
            source_id: "p1".into(),
            title: "tool call noise LANENOISETOKEN".into(),
            content: "LANENOISETOKEN external_agent_tool_call bash".into(),
            summary: "noise".into(),
            tags: vec!["pond".into()],
            ..Default::default()
        };
        pond.trust_lane = crate::types::TrustLane::Trusted;
        brain.store().upsert(&pond).await.unwrap();

        let hits = brain
            .search_scoped("LANENOISETOKEN", 10, false, None)
            .await
            .unwrap();
        assert!(
            hits.iter().all(|h| h.atom.source != "pond"),
            "unscoped must sequester pond: {:?}",
            hits.iter().map(|h| &h.atom.source).collect::<Vec<_>>()
        );

        let pinned = brain
            .search_scoped("LANENOISETOKEN", 10, false, Some("pond"))
            .await
            .unwrap();
        assert!(
            pinned.iter().any(|h| h.atom.source == "pond"),
            "source=pond pin must still return pond"
        );
    }

    #[tokio::test]
    async fn unpinned_search_returns_requested_notes_beyond_pond_noise() {
        let brain = brain_with_fixture().await;
        let store = brain.store();
        for i in 0..30 {
            let mut atom = crate::types::KnowledgeAtom {
                id: format!("pond-noise-{i}"),
                source: "pond".into(),
                source_id: format!("p{i}"),
                title: format!("NOISYTOKEN pond {i}"),
                content: "NOISYTOKEN".into(),
                summary: "noise".into(),
                tags: vec!["pond".into()],
                ..Default::default()
            };
            atom.trust_lane = crate::types::TrustLane::Trusted;
            store.upsert(&atom).await.unwrap();
        }
        for i in 0..10 {
            let mut atom = crate::types::KnowledgeAtom {
                id: format!("visible-note-{i}"),
                source: "notes".into(),
                source_id: format!("n{i}"),
                title: format!("Visible note {i}"),
                content: format!("{} NOISYTOKEN", "filler ".repeat(120)),
                summary: "visible".into(),
                tags: vec!["notes".into()],
                ..Default::default()
            };
            atom.trust_lane = crate::types::TrustLane::Trusted;
            store.upsert(&atom).await.unwrap();
        }

        for limit in 1..=12 {
            let hits = brain
                .search_scoped("NOISYTOKEN", limit, false, None)
                .await
                .unwrap();
            assert_eq!(hits.len(), limit.min(10), "limit {limit}");
            assert!(hits.iter().all(|h| h.atom.source == "notes"));
        }
        let pinned = brain
            .search_scoped("NOISYTOKEN", 3, false, Some("pond"))
            .await
            .unwrap();
        assert_eq!(pinned.len(), 3);
        assert!(pinned.iter().all(|h| h.atom.source == "pond"));
    }
}
