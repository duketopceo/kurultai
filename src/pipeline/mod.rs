mod reconcile;
pub use reconcile::{
    clear as clear_reconcile, overview as reconcile_overview, Hold, LastReport, Preview,
    ReconcileMode, ReconcileReport, ReconcileSettings, SourceReconcile,
};

use crate::connectors::{
    ConnectorRegistry, DeletionBlock, Listing, Manifest, RootIdentity, Scan, StructuredBatch,
    StructuredEdge, StructuredObject, StructuredSync,
};
use crate::embed::{embed_input, embed_model_id, Embedder, MultiVectorEmbedder};
use crate::error::{KurultaiError, Result};
use crate::hashutil::sha256_hex;
use crate::ontology::classify::{candidates, propose_classes, Candidate, ClassPicker};
use crate::ontology::document::{atom_entity_id, chunk_order};
use crate::quality::gate::{evaluate_replacing, Replaced};
use crate::quality::{apply_gate, evaluate};
use crate::store::{Replacement, Retention, Store, ARCHIVE_KEEP_DAYS};
use crate::types::{
    CorpusTier, KnowledgeAtom, OntologyConfig, OntologyEntity, OntologyLink, OntologyLinkType,
    SourceConfig, VisibilityScope,
};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

/// Stats from a single index run.
#[derive(Debug, Clone, Default)]
pub struct IndexStats {
    pub source: String,
    pub atoms_fetched: usize,
    pub atoms_indexed: usize,
    pub duration_ms: u128,
    pub full_sync: bool,
    /// Set when reconcile is on for a folder source.
    pub reconcile: Option<ReconcileReport>,
}

/// Outcome of a run over every source: what indexed and what failed.
#[derive(Debug, Default)]
pub struct IndexReport {
    pub stats: Vec<IndexStats>,
    pub failures: Vec<KurultaiError>,
}

impl IndexReport {
    /// The stats if every source succeeded, otherwise an error naming all
    /// that failed.
    pub fn into_result(mut self) -> Result<Vec<IndexStats>> {
        match self.failures.len() {
            0 => Ok(self.stats),
            1 => Err(self.failures.remove(0)),
            n => {
                let all: Vec<String> = self.failures.iter().map(ToString::to_string).collect();
                Err(KurultaiError::Pipeline(format!(
                    "{n} sources failed: {}",
                    all.join("; ")
                )))
            }
        }
    }
}

/// Orchestrates connector → embed → store flow.
pub struct IndexPipeline {
    store: Arc<dyn Store>,
    embedder: Arc<dyn Embedder>,
    /// Optional late-interaction embedder; when live, trusted atoms also get
    /// per-token multi-vectors in `atoms_multivec` for the rerank lane.
    late_embedder: Arc<dyn MultiVectorEmbedder>,
    /// Resolved source configs keyed by connector name, used to apply
    /// `default_corpus_tier` / `default_visibility_labels` / `default_visibility_scope` at ingest time.
    sources: HashMap<String, SourceConfig>,
    /// Classification into ontology classes; off unless configured.
    ontology: Option<OntologyConfig>,
    class_picker: Option<Arc<dyn ClassPicker>>,
    /// Deleted-file reconcile per source; off where absent.
    reconcile: HashMap<String, ReconcileSettings>,
}

impl IndexPipeline {
    pub fn new(store: Arc<dyn Store>, embedder: Arc<dyn Embedder>) -> Self {
        Self {
            store,
            embedder,
            late_embedder: Arc::new(crate::embed::NullMultiVectorEmbedder::new()),
            sources: HashMap::new(),
            ontology: None,
            class_picker: None,
            reconcile: HashMap::new(),
        }
    }

    /// Propose ontology classes for indexed documents. `picker` is consulted
    /// only when `config.llm` is set.
    pub fn with_classification(
        &mut self,
        config: OntologyConfig,
        picker: Option<Arc<dyn ClassPicker>>,
    ) -> &mut Self {
        self.ontology = Some(config);
        self.class_picker = picker;
        self
    }

    /// Set how a full index treats files of `source` that are gone. Off unless
    /// set.
    pub fn with_reconcile(&mut self, source: &str, settings: ReconcileSettings) -> &mut Self {
        self.reconcile.insert(source.to_string(), settings);
        self
    }

    /// Give each source the mode its config names, or the default for its kind
    /// and store.
    pub fn configure_reconcile(
        &mut self,
        configs: &[SourceConfig],
        shared_store: bool,
    ) -> Result<()> {
        for config in configs {
            let mode = ReconcileMode::for_source(config, shared_store)?;
            self.with_reconcile(
                &config.name,
                ReconcileSettings {
                    mode,
                    ..Default::default()
                },
            );
        }
        Ok(())
    }

    pub fn reconcile_mode(&self, source: &str) -> ReconcileMode {
        self.reconcile
            .get(source)
            .map(|s| s.mode)
            .unwrap_or_default()
    }

    /// The mode of each registered connector, by name.
    pub fn reconcile_modes(&self, registry: &ConnectorRegistry) -> Vec<(String, ReconcileMode)> {
        let mut names = registry.names();
        names.sort_unstable();
        names
            .into_iter()
            .map(|name| (name.to_string(), self.reconcile_mode(name)))
            .collect()
    }

    /// Skip the mass-removal caps of `source` for this pipeline.
    pub fn allow_mass_delete(&mut self, source: &str) {
        self.reconcile
            .entry(source.to_string())
            .or_default()
            .allow_mass_delete = true;
    }

    /// Warn about sources whose mode is not apply but that still hold rows
    /// apply mode kept.
    pub async fn warn_retained(&self) {
        for (source, settings) in &self.reconcile {
            if settings.mode == ReconcileMode::Apply {
                continue;
            }
            let held = async {
                let (pending, _) = self.store.reconcile_counts(source).await?;
                let kept = reconcile::kept_paths(self.store.as_ref(), source).await?;
                Result::Ok((pending, kept.len()))
            };
            match held.await {
                Ok((0, 0)) => {}
                Ok((pending, kept)) => tracing::warn!(
                    source = %source,
                    pending,
                    kept_documents = kept,
                    mode = settings.mode.as_str(),
                    "rows held by apply mode are kept; set reconcile = \"apply\" or run \
                     `kurultai reconcile clear {source}`"
                ),
                Err(e) => tracing::warn!(source = %source, error = %e, "reconcile check failed"),
            }
        }
    }

    /// What a full index of each source that lists everything would do.
    /// Writes nothing: no atoms, marks, root baseline or report.
    pub async fn preview(&self, registry: &ConnectorRegistry) -> Vec<(String, Result<Preview>)> {
        let mut names = registry.names();
        names.sort_unstable();
        let mut out = Vec::new();
        for name in names {
            let Some(connector) = registry.get(name) else {
                continue;
            };
            if connector.listing() != Listing::Complete {
                continue;
            }
            out.push((name.to_string(), self.preview_source(name, connector).await));
        }
        out
    }

    async fn preview_source(
        &self,
        source_name: &str,
        connector: &dyn crate::connectors::Connector,
    ) -> Result<Preview> {
        let scan_started = chrono::Utc::now();
        let Scan {
            atoms, manifest, ..
        } = connector
            .scan()
            .await
            .map_err(|e| KurultaiError::connector(source_name, format!("full_sync failed: {e}")))?;
        let settings = self.reconcile.get(source_name).copied().unwrap_or_default();
        let scan_time = settings.now.unwrap_or(scan_started);
        let incoming: HashSet<String> = atoms.iter().map(|a| a.id.clone()).collect();
        let rows = self.store.source_rows(source_name).await?;
        let block = match &manifest {
            Some(manifest) => self.baseline_block(source_name, manifest).await,
            None => Some(DeletionBlock::Incomplete),
        };
        let held = self.reconcile_hold(source_name).await?;
        let none = Manifest::default();
        let plan = reconcile::plan(
            &rows,
            manifest.as_ref().unwrap_or(&none),
            &incoming,
            scan_started,
            block.as_ref(),
            settings.allow_mass_delete,
            held,
        );
        let mut report = plan.report.clone();
        report.mode = settings.mode;
        report.at = scan_time;

        let refused_empty = atoms.is_empty() && !rows.is_empty();
        let mut kept = 0;
        let would_remove = if refused_empty {
            0
        } else if settings.mode == ReconcileMode::Apply {
            plan.removable.len()
        } else {
            let (held_paths, pending) = self.held_rows(source_name).await?;
            let retained =
                reconcile::retained(&rows, manifest.as_ref(), &incoming, &pending, &held_paths);
            kept = retained.len();
            rows.iter()
                .filter(|r| {
                    !incoming.contains(&r.id)
                        && !retained.contains(&r.id)
                        && !r.restored
                        && r.indexed_at < scan_started
                })
                .count()
        };
        let missing: Vec<String> = plan.missing.iter().cloned().collect();
        let would_purge = if refused_empty {
            0
        } else {
            self.store.pending_would_purge(&missing, scan_time).await?
        };
        Ok(Preview {
            report,
            would_remove,
            would_purge,
            kept,
            refused_empty,
        })
    }

    /// Stop holding the kept paths of `source_name` whose file is `back`.
    async fn unhold_paths(&self, source_name: &str, back: impl Fn(&str) -> bool) -> Result<()> {
        let mut kept = reconcile::kept_paths(self.store.as_ref(), source_name).await?;
        let held = kept.len();
        kept.retain(|path| !back(path));
        if kept.len() == held {
            return Ok(());
        }
        let json = serde_json::to_string(&kept)
            .map_err(|e| KurultaiError::Store(format!("encode reconcile kept: {e}")))?;
        self.store.record_reconcile_kept(source_name, &json).await
    }

    /// Archive a restored atom again, and trust the next copy of its text if no
    /// other atom holds it. False when no atom with this id is still restored.
    pub async fn drop_restored(&self, id: &str) -> Result<bool> {
        let Some(atom) = self.store.get(id).await? else {
            return Ok(false);
        };
        if !self.store.drop_restored(id, chrono::Utc::now()).await? {
            return Ok(false);
        }
        self.release_duplicate(&sha256_hex(&atom.content)).await?;
        Ok(true)
    }

    /// The kept paths of `source_name`, and its pending atom ids.
    async fn held_rows(&self, source_name: &str) -> Result<(BTreeSet<String>, HashSet<String>)> {
        let kept = reconcile::kept_paths(self.store.as_ref(), source_name).await?;
        let pending = self.store.pending_removal_ids_for(source_name).await?;
        Ok((kept, pending))
    }

    /// Attach a late-interaction embedder (multi-vector rerank lane).
    pub fn with_late_embedder(&mut self, e: Arc<dyn MultiVectorEmbedder>) -> &mut Self {
        self.late_embedder = e;
        self
    }

    /// Shared store handle (daemon sweep hooks, tests).
    pub fn store(&self) -> Arc<dyn Store> {
        Arc::clone(&self.store)
    }

    /// Register source configs so [`IndexPipeline::index_connector`] can apply
    /// per-source `default_corpus_tier` / `default_visibility_labels` / `default_visibility_scope` defaults.
    pub fn register_sources(&mut self, configs: &[SourceConfig]) {
        for cfg in configs {
            self.sources.insert(cfg.name.clone(), cfg.clone());
        }
    }

    /// Index all registered connectors, failing if any source failed.
    pub async fn index_all(
        &self,
        registry: &ConnectorRegistry,
        full: bool,
    ) -> Result<Vec<IndexStats>> {
        self.index_each(registry, full).await.into_result()
    }

    /// Index all registered connectors. One failing source does not stop the
    /// others.
    pub async fn index_each(&self, registry: &ConnectorRegistry, full: bool) -> IndexReport {
        let _span = tracing::info_span!("ingest_index_all", full, connectors = registry.len());
        let mut report = IndexReport::default();

        let mut documents = Vec::new();
        let mut any_changed = false;
        let mut changed_ids: HashSet<String> = HashSet::new();
        for (name, connector) in registry.iter() {
            match self
                .index_source(name, connector, full, &mut documents)
                .await
            {
                Ok((stats, changed, written)) => {
                    any_changed |= changed;
                    changed_ids.extend(written);
                    report.stats.push(stats);
                }
                Err(e) => {
                    tracing::warn!(source = %name, error = %e, "source index failed");
                    report.failures.push(e);
                }
            }
        }
        // One pass for the whole run: the cap and class ordering span sources.
        self.classify(documents, any_changed).await;

        // Near-dupe off the write hot path — fire-and-forget after the batch.
        if any_changed {
            let store = Arc::clone(&self.store);
            let embedder = Arc::clone(&self.embedder);
            let focus = if full { None } else { Some(changed_ids) };
            tokio::spawn(async move {
                match crate::quality::near_dupe::run_near_dupe_pass(
                    store.as_ref(),
                    &embedder,
                    focus.as_ref(),
                )
                .await
                {
                    Ok((merges, pending)) if merges > 0 || pending > 0 => {
                        tracing::info!(merges, pending, "near-dupe pass complete");
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!(error = %e, "near-dupe pass failed"),
                }
            });
        }

        report
    }

    /// Index a single connector by name.
    pub async fn index_connector(
        &self,
        source_name: &str,
        connector: &dyn crate::connectors::Connector,
        full: bool,
    ) -> Result<IndexStats> {
        let mut documents = Vec::new();
        let (stats, changed, _) = self
            .index_source(source_name, connector, full, &mut documents)
            .await?;
        self.classify(documents, changed).await;
        Ok(stats)
    }

    /// Queue class proposals. A failure never fails the index run. An
    /// unchanged run skips this; a changed one still expires proposals for
    /// documents that are gone even when nothing new is left to classify.
    async fn classify(&self, documents: Vec<Candidate>, changed: bool) {
        let Some(config) = &self.ontology else {
            return;
        };
        if documents.is_empty() && !changed {
            return;
        }
        match propose_classes(
            self.store.as_ref(),
            config,
            self.class_picker.as_deref(),
            documents,
        )
        .await
        {
            Ok(0) => {}
            Ok(n) => tracing::info!(proposals = n, "auto-classify queued proposals"),
            Err(e) => tracing::warn!(error = %e, "auto-classify failed"),
        }
    }

    /// One instance per document: drop per-chunk extractor instances and point
    /// each document instance at its current first chunk.
    async fn maintain_instances<'a>(
        &self,
        atoms: &[&'a KnowledgeAtom],
        incremental: bool,
    ) -> (HashMap<String, &'a KnowledgeAtom>, bool) {
        let mut anchors: HashMap<String, &KnowledgeAtom> = HashMap::new();
        for &atom in atoms {
            let anchor = anchors.entry(atom_entity_id(atom)).or_insert(atom);
            if chunk_order(atom) < chunk_order(anchor) {
                *anchor = atom;
            }
        }
        let store = self.store.as_ref();
        let mut eligible: Vec<&KnowledgeAtom> = anchors
            .values()
            .copied()
            // An unchanged earlier chunk remains the document anchor.
            .filter(|anchor| !(incremental && chunk_order(anchor).0 > 0))
            .collect();
        eligible.sort_by_cached_key(|anchor| atom_entity_id(anchor));
        let upkeep = async {
            crate::ontology::drop_chunk_instances(store, atoms).await?;
            crate::ontology::repoint_instances(store, &eligible).await?;
            Result::Ok(())
        };
        let ok = match upkeep.await {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(error = %e, "ontology instance upkeep failed");
                false
            }
        };
        (anchors, ok)
    }

    /// Bi-temporal-lite (U4): frontmatter `supersedes:` marks the older atoms
    /// invalid from now; exclusion is enforced at query time.
    async fn apply_supersedes(&self, source_name: &str, atoms: &[&KnowledgeAtom]) -> bool {
        let mut superseded_total = 0u64;
        let mut ok = true;
        for atom in atoms {
            match crate::ontology::resolve_supersede_targets(self.store.as_ref(), atom, source_name)
                .await
            {
                Ok(ids) if !ids.is_empty() => {
                    match self
                        .store
                        .mark_superseded(&ids, &atom.id, chrono::Utc::now())
                        .await
                    {
                        Ok(n) => superseded_total += n,
                        Err(e) => {
                            tracing::warn!(atom = %atom.id, error = %e, "mark_superseded failed");
                            ok = false;
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(atom = %atom.id, error = %e, "supersede resolution failed");
                    ok = false;
                }
                _ => {}
            }
        }
        if superseded_total > 0 {
            tracing::info!(
                source = %source_name,
                marked = superseded_total,
                "applied supersede marks"
            );
        }
        ok
    }

    /// Why `manifest` must not be used to remove anything, if it must not. The
    /// first complete, non-empty scan of a source records its root identity;
    /// later scans never replace it.
    pub async fn deletion_block(
        &self,
        source_name: &str,
        manifest: &Manifest,
    ) -> Option<DeletionBlock> {
        let block = self.baseline_block(source_name, manifest).await;
        if block != Some(DeletionBlock::NoBaseline) {
            return block;
        }
        let recorded = match serde_json::to_string(&manifest.root) {
            Ok(value) => self.store.record_scan_root(source_name, &value).await,
            Err(e) => Err(KurultaiError::Store(format!("encode scan root: {e}"))),
        };
        if let Err(e) = recorded {
            tracing::warn!(source = %source_name, error = %e, "scan root not recorded");
            return Some(DeletionBlock::BaselineUnavailable);
        }
        block
    }

    /// [`Self::deletion_block`] without recording a first baseline.
    async fn baseline_block(
        &self,
        source_name: &str,
        manifest: &Manifest,
    ) -> Option<DeletionBlock> {
        let baseline = match self.store.scan_root(source_name).await {
            Ok(stored) => match stored.map(|s| serde_json::from_str::<RootIdentity>(&s)) {
                None => None,
                Some(Ok(identity)) => Some(identity),
                Some(Err(e)) => {
                    tracing::warn!(source = %source_name, error = %e, "stored scan root unreadable");
                    return Some(DeletionBlock::BaselineUnavailable);
                }
            },
            Err(e) => {
                tracing::warn!(source = %source_name, error = %e, "scan root lookup failed");
                return Some(DeletionBlock::BaselineUnavailable);
            }
        };
        manifest.deletion_block(baseline.as_ref())
    }

    /// The refusal recorded by the last reconcile, if one still stands.
    async fn reconcile_hold(&self, source_name: &str) -> Result<Option<Hold>> {
        #[derive(serde::Deserialize)]
        struct Recorded {
            held: Option<Hold>,
        }
        let Some(json) = self.store.reconcile_status(source_name).await? else {
            return Ok(None);
        };
        let recorded: Recorded = serde_json::from_str(&json)
            .map_err(|e| KurultaiError::Store(format!("reconcile status: {e}")))?;
        Ok(recorded.held)
    }

    /// Act on a reconcile plan and record the outcome. A failure stops further
    /// removal and is reported, without failing the index.
    async fn reconcile_source(
        &self,
        source_name: &str,
        plan: reconcile::Plan,
        mode: ReconcileMode,
        scan_time: chrono::DateTime<chrono::Utc>,
    ) -> ReconcileReport {
        let mut report = plan.report.clone();
        report.mode = mode;
        report.at = scan_time;
        if report.refused {
            tracing::warn!(
                source = %source_name,
                absent = report.absent_documents,
                documents = report.documents,
                "reconcile refused: too many documents are absent; nothing is marked or purged"
            );
        }
        if mode == ReconcileMode::Apply {
            report.marked = 0;
            if let Err(e) = self.apply_reconcile(&plan, scan_time, &mut report).await {
                tracing::warn!(source = %source_name, error = %e, "reconcile failed");
                report.error = Some(e.to_string());
            }
        }
        tracing::info!(
            source = %source_name,
            mode = ?mode,
            blocked = ?report.blocked,
            refused = report.refused,
            documents = report.documents,
            absent = report.absent_documents,
            marked = report.marked,
            purged = report.purged,
            "reconcile"
        );
        let recorded = match serde_json::to_string(&report) {
            Ok(json) => self.store.record_reconcile_status(source_name, &json).await,
            Err(e) => Err(KurultaiError::Store(format!(
                "encode reconcile status: {e}"
            ))),
        };
        if let Err(e) = recorded {
            tracing::warn!(source = %source_name, error = %e, "reconcile status not recorded");
        }
        report
    }

    async fn apply_reconcile(
        &self,
        plan: &reconcile::Plan,
        scan_time: chrono::DateTime<chrono::Utc>,
        report: &mut ReconcileReport,
    ) -> Result<()> {
        self.store.clear_pending_removal(&plan.seen_again).await?;
        self.store.restore_demoted(&plan.seen_again).await?;
        let mut missing: Vec<String> = plan.missing.iter().cloned().collect();
        missing.sort();
        report.marked = self.store.mark_pending_removal(&missing, scan_time).await? as usize;
        // Refused and blocked rows too: left trusted, the sweep could fold the
        // copy on disk into one whose file is gone.
        self.store.demote_duplicates(&plan.absent).await?;
        let due = self.store.pending_due(&missing, scan_time).await?;
        // First, so no content is left without a trusted copy.
        for removal in &due {
            self.release_duplicate(&removal.content_hash).await?;
        }
        let ids: Vec<String> = due.into_iter().map(|d| d.id).collect();
        report.purged = self.store.archive_pending(&ids, scan_time).await?.len();
        Ok(())
    }

    /// Trust the next keeper of `hash` if no live atom holds it.
    async fn release_duplicate(&self, hash: &str) -> Result<()> {
        if self
            .store
            .find_trusted_by_content_hash(hash)
            .await?
            .is_some()
        {
            return Ok(());
        }
        for id in self.store.duplicate_quarantined(hash).await? {
            let Some(mut atom) = self.store.get(&id).await? else {
                continue;
            };
            let held_back = self
                .sources
                .get(&atom.source)
                .and_then(|c| c.default_trust_lane())
                == Some(crate::types::TrustLane::Quarantine);
            if held_back {
                continue;
            }
            let outcome = evaluate(self.store.as_ref(), &atom).await?;
            if outcome != crate::quality::GateOutcome::Trusted {
                continue;
            }
            apply_gate(&mut atom, outcome);
            if self.embedder.is_live() {
                // Without a vector it is still found by text; the next index
                // of its source embeds it.
                match self.embedder.embed_batch(&[&embed_input(&atom)]).await {
                    Ok(mut vectors) => {
                        atom.embedding = vectors.pop();
                        atom.embed_model = Some(embed_model_id(self.embedder.as_ref()));
                    }
                    Err(e) => tracing::warn!(atom = %id, error = %e, "release embed failed"),
                }
            }
            self.store.upsert(&atom).await?;
            self.store
                .insert_quality_audit(
                    "release_duplicate",
                    &id,
                    "reconcile",
                    &serde_json::json!({ "content_hash": hash }),
                )
                .await?;
            return Ok(());
        }
        Ok(())
    }

    /// What the incremental cursor was built for. Embedder or ontology changes
    /// invalidate the cursor so the next poll rewrites vectors and classes.
    fn processor_scope(&self) -> String {
        let dense = if self.embedder.is_live() {
            embed_model_id(self.embedder.as_ref())
        } else {
            "none".into()
        };
        let late = if self.late_embedder.is_live() {
            format!(
                "{}@{}",
                self.late_embedder.name(),
                self.late_embedder.token_dim()
            )
        } else {
            "none".into()
        };
        let ontology = self
            .ontology
            .as_ref()
            .and_then(|config| serde_json::to_string(config).ok())
            .unwrap_or_else(|| "none".into());
        format!("v1|{dense}|{late}|{ontology}")
    }

    async fn record_cursor(
        &self,
        source_name: &str,
        stored: Option<&str>,
        cursor: Option<&str>,
        processor_scope: &str,
    ) {
        let Some(cursor) = cursor else {
            return;
        };
        let scope_changed = match self.store.scan_processor_scope(source_name).await {
            Ok(stored) => stored.as_deref() != Some(processor_scope),
            Err(_) => false,
        };
        if stored == Some(cursor) && !scope_changed {
            return;
        }
        if let Err(e) = self.store.record_scan_cursor(source_name, cursor).await {
            tracing::debug!(
                source = %source_name,
                error = %e,
                "scan cursor not recorded; next poll scans all files"
            );
            return;
        }
        if scope_changed {
            if let Err(e) = self
                .store
                .record_scan_processor_scope(source_name, processor_scope)
                .await
            {
                tracing::debug!(
                    source = %source_name,
                    error = %e,
                    "processor scope not recorded; next poll scans all files"
                );
            }
        }
    }

    async fn validate_structured(
        &self,
        source_name: &str,
        objects: &[StructuredObject],
        edges: &[StructuredEdge],
    ) -> Result<HashMap<String, String>> {
        if !self.store.has_ontology_tables() {
            return Err(KurultaiError::connector(
                source_name,
                "structured objects and edges require an ontology-capable store",
            ));
        }

        let mut namespaced: HashMap<String, String> = HashMap::new();
        for object in objects {
            if object.id.trim().is_empty() {
                return Err(KurultaiError::connector(
                    source_name,
                    "structured object id required",
                ));
            }
            if object.kind.trim().is_empty() {
                return Err(KurultaiError::connector(
                    source_name,
                    format!("structured object {}: kind required", object.id),
                ));
            }
            if object.name.trim().is_empty() {
                return Err(KurultaiError::connector(
                    source_name,
                    format!("structured object {}: name required", object.id),
                ));
            }
            if !object.attributes.is_object() {
                return Err(KurultaiError::connector(
                    source_name,
                    format!(
                        "structured object {}: attributes must be an object",
                        object.id
                    ),
                ));
            }
            if namespaced
                .insert(
                    object.id.clone(),
                    structured_object_id(source_name, &object.id),
                )
                .is_some()
            {
                return Err(KurultaiError::connector(
                    source_name,
                    format!("duplicate structured object id: {}", object.id),
                ));
            }
        }

        let mut seen_edges = HashSet::new();
        let mut missing_endpoints = HashSet::new();
        for edge in edges {
            if edge.from_id.trim().is_empty()
                || edge.to_id.trim().is_empty()
                || edge.rel.trim().is_empty()
            {
                return Err(KurultaiError::connector(
                    source_name,
                    "structured edge requires from_id, to_id and rel",
                ));
            }
            if !(0.0..=1.0).contains(&edge.confidence) || !edge.confidence.is_finite() {
                return Err(KurultaiError::connector(
                    source_name,
                    format!(
                        "structured edge {} -> {}: confidence must be between 0 and 1",
                        edge.from_id, edge.to_id
                    ),
                ));
            }
            if OntologyLinkType::parse(edge.rel.trim()).is_none() {
                return Err(KurultaiError::connector(
                    source_name,
                    format!(
                        "structured edge {} -> {}: unknown relation {}",
                        edge.from_id, edge.to_id, edge.rel
                    ),
                ));
            }
            if !seen_edges.insert((edge.from_id.as_str(), edge.to_id.as_str(), edge.rel.trim())) {
                return Err(KurultaiError::connector(
                    source_name,
                    format!(
                        "duplicate structured edge {} -> {} ({})",
                        edge.from_id, edge.to_id, edge.rel
                    ),
                ));
            }
            if !namespaced.contains_key(&edge.from_id) {
                missing_endpoints.insert(edge.from_id.as_str());
            }
            if !namespaced.contains_key(&edge.to_id) {
                missing_endpoints.insert(edge.to_id.as_str());
            }
        }
        for endpoint in missing_endpoints {
            let entity_id = structured_object_id(source_name, endpoint);
            if self.store.get_ontology_entity(&entity_id).await?.is_none() {
                return Err(KurultaiError::connector(
                    source_name,
                    format!("structured edge references unknown object: {endpoint}"),
                ));
            }
        }
        Ok(namespaced)
    }

    async fn write_structured(
        &self,
        source_name: &str,
        objects: &[StructuredObject],
        edges: &[StructuredEdge],
        namespaced: &HashMap<String, String>,
    ) -> Result<(usize, usize)> {
        for object in objects {
            let entity = OntologyEntity {
                id: namespaced[&object.id].clone(),
                kind: object.kind.clone(),
                name: object.name.clone(),
                atom_id: None,
                attributes: object.attributes.clone(),
            };
            self.store
                .upsert_ontology_entity(&entity)
                .await
                .map_err(|e| {
                    KurultaiError::connector(
                        source_name,
                        format!("structured object {} upsert failed: {e}", object.id),
                    )
                })?;
        }
        for edge in edges {
            let rel = OntologyLinkType::parse(edge.rel.trim()).ok_or_else(|| {
                KurultaiError::connector(
                    source_name,
                    format!("unknown structured relation: {}", edge.rel),
                )
            })?;
            let from_id = namespaced
                .get(&edge.from_id)
                .cloned()
                .unwrap_or_else(|| structured_object_id(source_name, &edge.from_id));
            let to_id = namespaced
                .get(&edge.to_id)
                .cloned()
                .unwrap_or_else(|| structured_object_id(source_name, &edge.to_id));
            let link = OntologyLink {
                id: format!("link:{from_id}:{}:{to_id}", rel.as_str()),
                from_id,
                to_id,
                rel,
                confidence: edge.confidence,
                status: "approved".into(),
                actor: format!("source:{source_name}"),
            };
            self.store.upsert_ontology_link(&link).await.map_err(|e| {
                KurultaiError::connector(
                    source_name,
                    format!(
                        "structured edge {} -> {} upsert failed: {e}",
                        edge.from_id, edge.to_id
                    ),
                )
            })?;
        }
        Ok((objects.len(), edges.len()))
    }

    async fn index_source(
        &self,
        source_name: &str,
        connector: &dyn crate::connectors::Connector,
        full: bool,
        documents: &mut Vec<Candidate>,
    ) -> Result<(IndexStats, bool, HashSet<String>)> {
        let started = Instant::now();
        tracing::info!(source = %source_name, full, "index started");

        let scan_started = chrono::Utc::now();
        let processor_scope = self.processor_scope();
        let mut stored_cursor = None;
        if !full {
            let scope_matches = match self.store.scan_processor_scope(source_name).await {
                Ok(stored) => stored.as_deref() == Some(processor_scope.as_str()),
                Err(e) => {
                    tracing::debug!(
                        source = %source_name,
                        error = %e,
                        "processor scope unavailable; using stored cursor"
                    );
                    true
                }
            };
            stored_cursor = if scope_matches {
                match self.store.scan_cursor(source_name).await {
                    Ok(cursor) => cursor,
                    Err(e) => {
                        tracing::debug!(
                            source = %source_name,
                            error = %e,
                            "scan cursor unavailable; scanning all files"
                        );
                        None
                    }
                }
            } else {
                tracing::info!(
                    source = %source_name,
                    "processor settings changed; scanning all files"
                );
                None
            };
        }
        let StructuredSync {
            batch,
            manifest,
            cursor: next_cursor,
        } = connector
            .structured_sync(full, stored_cursor.as_deref())
            .await
            .map_err(|e| {
                KurultaiError::connector(
                    source_name,
                    format!("{} failed: {e}", if full { "full_sync" } else { "poll" }),
                )
            })?;
        let StructuredBatch {
            atoms,
            objects,
            edges,
        } = batch;
        let mut atoms = atoms;

        let fetched = atoms.len();
        tracing::debug!(source = %source_name, atoms = fetched, "connector returned atoms");

        // Nothing is removed until the new atoms are gated and embedded: the
        // old rows stay searchable, and a failure leaves them in place.
        let replace = full && connector.listing() == Listing::Complete;
        if replace && atoms.is_empty() {
            let stored = self.store.count_atoms_by_source(source_name).await?;
            if stored > 0 {
                return Err(KurultaiError::connector(
                    source_name,
                    format!(
                        "full_sync returned no atoms but {stored} are stored; \
                         refusing to empty the source (is its root missing or unmounted?)"
                    ),
                ));
            }
        }
        let namespaced = if objects.is_empty() && edges.is_empty() {
            None
        } else {
            Some(
                self.validate_structured(source_name, &objects, &edges)
                    .await?,
            )
        };
        if atoms.is_empty() && (!full || !objects.is_empty() || !edges.is_empty()) {
            if !full {
                if let Some(manifest) = &manifest {
                    let _ = self.deletion_block(source_name, manifest).await;
                }
            }
            let structured_changed = if let Some(namespaced) = &namespaced {
                let (objects_indexed, edges_indexed) = self
                    .write_structured(source_name, &objects, &edges, namespaced)
                    .await?;
                tracing::info!(
                    source = %source_name,
                    objects = objects_indexed,
                    edges = edges_indexed,
                    "structured objects indexed"
                );
                true
            } else {
                false
            };
            self.record_cursor(
                source_name,
                stored_cursor.as_deref(),
                next_cursor.as_deref(),
                &processor_scope,
            )
            .await;
            let duration_ms = started.elapsed().as_millis();
            tracing::info!(
                source = %source_name,
                fetched,
                indexed = 0,
                structured = structured_changed,
                duration_ms,
                "index complete"
            );
            return Ok((
                IndexStats {
                    source: source_name.to_string(),
                    atoms_fetched: fetched,
                    atoms_indexed: 0,
                    duration_ms,
                    full_sync: full,
                    reconcile: None,
                },
                structured_changed,
                HashSet::new(),
            ));
        }
        // Recorded only after the empty-scan refusal, so a rejected scan never
        // becomes the root baseline.
        let settings = self.reconcile.get(source_name).copied().unwrap_or_default();
        let mut block = None;
        if let Some(manifest) = &manifest {
            block = self.deletion_block(source_name, manifest).await;
            tracing::debug!(
                source = %source_name,
                present = manifest.present_paths.len(),
                skipped = manifest.skipped_paths.len(),
                incomplete = manifest.incomplete.len(),
                deletion_block = ?block,
                "scan manifest"
            );
        }

        if full {
            // Connectors list in no fixed order. Sorting keeps the same copy of
            // duplicated content trusted from one run to the next.
            atoms.sort_by(|a, b| a.id.cmp(&b.id));
        }
        let incoming: HashSet<String> = atoms.iter().map(|a| a.id.clone()).collect();
        let mode = settings.mode;
        let scan_time = settings.now.unwrap_or(scan_started);
        let mut plan = match &manifest {
            Some(manifest) if replace && mode != ReconcileMode::Off => {
                let read = async {
                    let rows = self.store.source_rows(source_name).await?;
                    Result::Ok((rows, self.reconcile_hold(source_name).await?))
                };
                match read.await {
                    Ok((rows, held)) => Some(reconcile::plan(
                        &rows,
                        manifest,
                        &incoming,
                        scan_started,
                        block.as_ref(),
                        settings.allow_mass_delete,
                        held,
                    )),
                    // Without the plan, apply cannot know what to keep.
                    Err(e) if mode == ReconcileMode::Apply => return Err(e),
                    Err(e) => {
                        tracing::warn!(source = %source_name, error = %e, "reconcile report failed");
                        None
                    }
                }
            }
            _ => None,
        };
        // Rows apply mode held on to stay when the mode is changed, until the
        // owner clears them. Everything else is replaced as usual.
        let guard = if replace && mode != ReconcileMode::Apply {
            let (kept, pending) = self.held_rows(source_name).await?;
            // Nothing held is the usual case, and needs no row read.
            let rows = if kept.is_empty() && pending.is_empty() {
                Vec::new()
            } else {
                self.store.source_rows(source_name).await?
            };
            let absent = reconcile::retained(&rows, manifest.as_ref(), &incoming, &pending, &kept);
            (!absent.is_empty()).then(|| {
                tracing::warn!(
                    source = %source_name,
                    rows = absent.len(),
                    mode = mode.as_str(),
                    "rows held by apply mode are kept; run `kurultai reconcile clear {source_name}` to drop them"
                );
                let removable: HashSet<String> = rows
                    .into_iter()
                    .map(|r| r.id)
                    .filter(|id| !absent.contains(id))
                    .collect();
                (removable, absent)
            })
        } else {
            None
        };
        let no_standing = HashSet::new();
        let replaced = full.then(|| Replaced {
            source: replace.then_some(source_name),
            ids: &incoming,
            standing: match &plan {
                Some(plan) if mode == ReconcileMode::Apply => &plan.standing,
                _ => &no_standing,
            },
        });

        let mut enriched = atoms;

        // Apply per-source corpus_tier / visibility_labels / visibility scope
        // defaults from the SourceConfig (only when the atom hasn't already set
        // them — i.e. the atom is still at the default Public tier with no
        // labels and default Personal scope). Frontmatter or connector-supplied
        // values win; this only fills in blanks.
        if let Some(cfg) = self.sources.get(source_name) {
            let default_tier = cfg.default_corpus_tier();
            let default_labels = cfg.default_visibility_labels();
            let default_scope = cfg.default_visibility_scope();
            if default_tier != CorpusTier::Public
                || !default_labels.is_empty()
                || default_scope != VisibilityScope::Personal
            {
                for atom in &mut enriched {
                    if atom.corpus_tier == CorpusTier::Public {
                        atom.corpus_tier = default_tier;
                    }
                    if atom.visibility_labels.is_empty() {
                        atom.visibility_labels = default_labels.clone();
                    }
                    if atom.visibility == VisibilityScope::Personal {
                        atom.visibility = default_scope;
                    }
                }
            }
        }

        // Resolved before the gate, which needs to know the targets.
        let supersedes = match crate::ontology::resolve_replacement_supersedes(
            self.store.as_ref(),
            &enriched,
            source_name,
        )
        .await
        {
            Ok(marks) => marks,
            Err(e) if !replace => {
                tracing::warn!(source = %source_name, error = %e, "supersede resolution failed");
                Vec::new()
            }
            Err(e) => return Err(e),
        };
        let superseding: HashSet<&str> = supersedes
            .iter()
            .filter(|(target, by)| target != by)
            .map(|(target, _)| target.as_str())
            .collect();

        // The first trusted copy in a batch keeps its hash, so gate in keeper
        // order: stored trusted rows oldest first, then new ones by id, and
        // superseded rows last so they never take it from a live copy.
        let standing = self.store.gate_standing(source_name).await?;
        let mut gate_order: Vec<usize> = (0..enriched.len()).collect();
        gate_order.sort_by_cached_key(|&i| {
            let atom = &enriched[i];
            let row = standing.get(&atom.id);
            let superseded =
                superseding.contains(atom.id.as_str()) || row.is_some_and(|r| r.superseded);
            let since = row
                .filter(|r| r.content_hash == sha256_hex(&atom.content))
                .and_then(|r| r.trusted_since.clone());
            (superseded, since.is_none(), since, atom.id.clone())
        });

        // Gate each atom before embed (KTD7: don't pay embed on junk / quarantine).
        // Track in-batch content hashes so exact dupes in the same connector batch
        // quarantine even before commit.
        let mut batch_seen_hashes = std::collections::HashSet::new();
        let force_quarantine = self
            .sources
            .get(source_name)
            .and_then(|c| c.default_trust_lane())
            == Some(crate::types::TrustLane::Quarantine);
        for i in gate_order {
            let atom = &mut enriched[i];
            let hash = sha256_hex(&atom.content);
            let outcome = if batch_seen_hashes.contains(&hash) {
                crate::quality::GateOutcome::Quarantine {
                    reason: format!("exact_duplicate:batch:{hash}"),
                }
            } else {
                match &replaced {
                    Some(r) => evaluate_replacing(self.store.as_ref(), atom, Some(r)).await?,
                    None => evaluate(self.store.as_ref(), atom).await?,
                }
            };
            apply_gate(atom, outcome);
            if force_quarantine {
                atom.trust_lane = crate::types::TrustLane::Quarantine;
                if atom.quarantine_reason.is_none() {
                    atom.quarantine_reason =
                        Some(format!("source_default_trust_lane:{source_name}"));
                }
                atom.embedding = None;
            }
            if atom.trust_lane == crate::types::TrustLane::Quarantine {
                atom.embedding = None;
            } else {
                batch_seen_hashes.insert(hash);
            }
            crate::provenance::stamp_indexed(atom);
        }

        let mut skipped_embed = 0usize;
        if self.embedder.is_live() {
            let model = embed_model_id(self.embedder.as_ref());
            // A full index keeps a stored vector only when this embedder made it
            // from the same input, so unchanged atoms cost no API call.
            let stored = if full {
                self.store.embedded_inputs(source_name).await?
            } else {
                HashMap::new()
            };
            // Embed trusted atoms only. Hash-skip: unchanged content_hash + existing
            // vector → leave embedding None so upsert preserves the stored vec row.
            let mut pending_idx = Vec::new();
            let mut pending_texts = Vec::new();
            for (i, atom) in enriched.iter().enumerate() {
                if atom.trust_lane != crate::types::TrustLane::Trusted {
                    continue;
                }
                if atom.embedding.is_some() {
                    continue;
                }
                let text = embed_input(atom);
                let input_hash = sha256_hex(&text);
                let fresh = if full {
                    stored
                        .get(&atom.id)
                        .is_some_and(|(was, by)| *was == input_hash && *by == model)
                } else {
                    let hash = sha256_hex(&atom.content);
                    self.store
                        .has_fresh_embedding(&atom.id, &hash, &input_hash)
                        .await?
                };
                if fresh {
                    skipped_embed += 1;
                    continue;
                }
                pending_idx.push(i);
                pending_texts.push(text);
            }
            if !pending_texts.is_empty() {
                let refs: Vec<&str> = pending_texts.iter().map(String::as_str).collect();
                let vectors = self.embedder.embed_batch(&refs).await.map_err(|e| {
                    KurultaiError::Embed(format!("batch embed failed for {source_name}: {e}"))
                })?;
                if vectors.len() != pending_idx.len() {
                    return Err(KurultaiError::Embed(format!(
                        "embedder returned {} vectors for {} texts from {source_name}",
                        vectors.len(),
                        pending_idx.len()
                    )));
                }
                for (i, emb) in pending_idx.into_iter().zip(vectors) {
                    enriched[i].embedding = Some(emb);
                    enriched[i].embed_model = Some(model.clone());
                }
            }
            if skipped_embed > 0 {
                tracing::debug!(
                    source = %source_name,
                    skipped_embed,
                    "hash-skip re-embed for unchanged atoms"
                );
            }
        } else {
            tracing::debug!(
                source = %source_name,
                "embedder not live — indexing FTS-only (no vectors)"
            );
        }

        // Written before the replacement commits: without it, the next scan
        // would count the new files and could get under the caps.
        if let Some(plan) = plan.as_ref().filter(|_| mode == ReconcileMode::Apply) {
            if plan.report.held.is_some() {
                let json = serde_json::to_string(&plan.report)
                    .map_err(|e| KurultaiError::Store(format!("encode reconcile status: {e}")))?;
                self.store
                    .record_reconcile_status(source_name, &json)
                    .await?;
            }
        }

        // Also before the replacement, so a later change of mode cannot delete
        // what this run keeps.
        if let Some(plan) = plan.as_ref().filter(|_| mode == ReconcileMode::Apply) {
            let json = serde_json::to_string(&plan.absent_paths)
                .map_err(|e| KurultaiError::Store(format!("encode reconcile kept: {e}")))?;
            self.store.record_reconcile_kept(source_name, &json).await?;
        }

        let mut changed_work = full;
        let mut cursor_safe = true;
        let mut written_ids: HashSet<String> = HashSet::new();
        let mut active: Vec<&KnowledgeAtom> = Vec::new();
        if !enriched.is_empty() {
            if replace {
                let replacement = Replacement {
                    atoms: &enriched,
                    scan_started,
                    supersedes: &supersedes,
                    retain: match (&plan, &guard) {
                        (Some(p), _) if mode == ReconcileMode::Apply => Some(Retention {
                            removable: &p.removable,
                            absent: &p.absent,
                        }),
                        (_, Some((removable, absent))) => Some(Retention { removable, absent }),
                        _ => None,
                    },
                };
                self.store
                    .replace_source(source_name, &replacement)
                    .await
                    .map_err(|e| KurultaiError::Store(format!("replace_source failed: {e}")))?;
            } else {
                let written = self
                    .store
                    .upsert_changed(&enriched)
                    .await
                    .map_err(|e| KurultaiError::Store(format!("upsert_changed failed: {e}")))?;
                written_ids.extend(written);
                if !full {
                    changed_work = !written_ids.is_empty();
                }
            }

            // Maintenance covers every atom the scan returned, not only rows
            // written this run: a retry after a post-commit failure has no
            // written ids but still needs upkeep.
            active = enriched.iter().collect();

            // A replacement applies these inside its own transaction.
            if !replace {
                // Read again, so no longer waiting for removal.
                let seen: Vec<String> = enriched.iter().map(|a| a.id.clone()).collect();
                self.store.clear_pending_removal(&seen).await?;
                let back: HashSet<&str> = enriched
                    .iter()
                    .filter_map(|a| a.metadata.get("rel_path").map(String::as_str))
                    .collect();
                self.unhold_paths(source_name, |path| back.contains(path))
                    .await?;
                if mode == ReconcileMode::Apply {
                    self.store.clear_dangling_marks(&seen).await?;
                }
                if !self.apply_supersedes(source_name, &active).await {
                    cursor_safe = false;
                }
            }

            if self.late_embedder.is_live() {
                // Late-interaction lane: per-token vectors for trusted atoms only.
                // Best-effort — failures log and skip, never fail the index.
                let trusted: Vec<&crate::types::KnowledgeAtom> = active
                    .iter()
                    .copied()
                    .filter(|a| a.trust_lane == crate::types::TrustLane::Trusted)
                    .collect();
                let mut mv = 0usize;
                for chunk in trusted.chunks(32) {
                    let texts: Vec<String> = chunk
                        .iter()
                        .map(|a| format!("{}\n{}", a.title, a.content))
                        .collect();
                    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
                    let batch = match self.late_embedder.embed_document_batch(&refs).await {
                        Ok(b) => b,
                        Err(e) => {
                            tracing::warn!(error = %e, "late embed batch failed");
                            cursor_safe = false;
                            continue;
                        }
                    };
                    for (atom, vecs) in chunk.iter().zip(batch) {
                        if vecs.is_empty() {
                            continue;
                        }
                        if let Err(e) = self.store.upsert_multivecs(&atom.id, &vecs).await {
                            tracing::warn!(atom = %atom.id, error = %e, "multivec upsert failed");
                            cursor_safe = false;
                        } else {
                            mv += 1;
                        }
                    }
                }
                if mv > 0 {
                    tracing::debug!(source = %source_name, mv, "late-interaction vectors written");
                }
            }

            // Zero-LLM graph edges: [[wiki-links]], @mentions, frontmatter
            // rels → references links (competitive-sweep U3). Extraction
            // failure must not fail the index.
            let (anchors, instances_ok) = self.maintain_instances(&active, !full && !replace).await;
            if !instances_ok {
                cursor_safe = false;
            }
            match crate::ontology::apply_extracted_graph(
                self.store.as_ref(),
                &active,
                &anchors,
                source_name,
            )
            .await
            {
                Ok((entities, links)) if entities > 0 || links > 0 => {
                    tracing::info!(
                        source = %source_name,
                        entities,
                        links,
                        "extracted reference graph"
                    );
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(
                        source = %source_name,
                        error = %e,
                        "reference graph extraction failed"
                    );
                    cursor_safe = false;
                }
            }
        }

        // A file that is back has been rewritten, so its path is no longer held.
        // Apply mode rewrites the list itself.
        if let Some(manifest) = manifest
            .as_ref()
            .filter(|_| replace && mode != ReconcileMode::Apply)
        {
            self.unhold_paths(source_name, |path| manifest.present_paths.contains(path))
                .await?;
        }

        // As in apply mode, a kept copy of text another file holds is not shown
        // twice.
        if let Some((_, absent)) = &guard {
            self.store.demote_duplicates(absent).await?;
        }

        // After the replacement has committed, before orphan pruning.
        let report = match plan.take() {
            Some(plan) => Some(
                self.reconcile_source(source_name, plan, mode, scan_time)
                    .await,
            ),
            None => None,
        };
        if full {
            let before = scan_time - chrono::Duration::days(ARCHIVE_KEEP_DAYS);
            if let Err(e) = self.store.expire_archive(before).await {
                tracing::warn!(error = %e, "archive expiry failed");
            }
        }

        if full {
            if let Err(e) = crate::ontology::prune_orphan_stubs(self.store.as_ref()).await {
                tracing::warn!(error = %e, "ontology stub prune failed");
            }
        }
        if self.ontology.is_some() {
            documents.extend(candidates(&active));
        }

        // Inbox tray finalization (trusted → processed/, quarantine → failed/).
        if let Err(e) = crate::connectors::inbox::finalize_inbox_batch(&enriched) {
            tracing::warn!(source = %source_name, error = %e, "inbox tray finalize failed");
            cursor_safe = false;
        }
        if let Some(namespaced) = &namespaced {
            let (objects_indexed, edges_indexed) = self
                .write_structured(source_name, &objects, &edges, namespaced)
                .await?;
            changed_work = true;
            tracing::info!(
                source = %source_name,
                objects = objects_indexed,
                edges = edges_indexed,
                "structured objects indexed"
            );
        }
        if cursor_safe {
            self.record_cursor(
                source_name,
                stored_cursor.as_deref(),
                next_cursor.as_deref(),
                &processor_scope,
            )
            .await;
        }

        let duration_ms = started.elapsed().as_millis();
        tracing::info!(
            source = %source_name,
            fetched,
            indexed = enriched.len(),
            duration_ms,
            "index complete"
        );

        Ok((
            IndexStats {
                source: source_name.to_string(),
                atoms_fetched: fetched,
                atoms_indexed: enriched.len(),
                duration_ms,
                full_sync: full,
                reconcile: report,
            },
            changed_work,
            written_ids,
        ))
    }
}

fn structured_object_id(source_name: &str, object_id: &str) -> String {
    format!("object:{source_name}:{object_id}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::markdown::MarkdownConnector;
    use crate::connectors::Connector;
    use crate::embed::NullEmbedder;
    use crate::store::{SearchFilter, SqliteVecStore};
    use crate::types::{SourceConfig, SourceKind, VisibilityScope};
    use chrono::Utc;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    fn notes_config(name: &str, root: &Path) -> SourceConfig {
        SourceConfig {
            name: name.into(),
            kind: SourceKind::Markdown,
            enabled: true,
            poll_interval_secs: 60,
            extra: HashMap::from([("root_path".into(), root.to_string_lossy().into_owned())]),
        }
    }

    async fn notes_connector(config: &SourceConfig) -> MarkdownConnector {
        let mut connector = MarkdownConnector::new();
        connector.init(config).await.unwrap();
        connector
    }

    fn note_body(marker: &str) -> String {
        format!(
            "---\ntags: [ops]\n---\n\n{marker} operational notes about deployments, \
             migrations, rollbacks and checksum verification for the cluster.\n"
        )
    }

    fn notes_pipeline(store: &Arc<SqliteVecStore>, config: &SourceConfig) -> IndexPipeline {
        let mut pipeline = IndexPipeline::new(
            Arc::clone(store) as Arc<dyn Store>,
            Arc::new(NullEmbedder::new(4)),
        );
        pipeline.register_sources(std::slice::from_ref(config));
        pipeline
    }

    struct Stub(Option<&'static str>);

    #[async_trait::async_trait]
    impl Connector for Stub {
        fn name(&self) -> &str {
            "stub"
        }
        async fn init(&mut self, _config: &SourceConfig) -> Result<()> {
            Ok(())
        }
        async fn poll(&self) -> Result<Vec<crate::types::KnowledgeAtom>> {
            match self.0 {
                Some(reason) => Err(KurultaiError::Other(anyhow::anyhow!(reason))),
                None => Ok(Vec::new()),
            }
        }
        async fn full_sync(&self) -> Result<Vec<crate::types::KnowledgeAtom>> {
            self.poll().await
        }
    }

    #[tokio::test]
    async fn every_failing_source_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
        let pipeline = IndexPipeline::new(store, Arc::new(NullEmbedder::new(4)));
        let mut registry = ConnectorRegistry::new();
        registry.register("good".into(), Box::new(Stub(None)));
        registry.register("bad".into(), Box::new(Stub(Some("first boom"))));
        registry.register("worse".into(), Box::new(Stub(Some("second boom"))));

        let err = pipeline
            .index_all(&registry, false)
            .await
            .unwrap_err()
            .to_string();
        let report = pipeline.index_each(&registry, false).await;
        assert_eq!(report.stats.len(), 1);
        assert_eq!(report.stats[0].source, "good");
        assert_eq!(report.failures.len(), 2);
        assert!(err.contains("first boom"), "{err}");
        assert!(err.contains("second boom"), "{err}");
    }

    #[tokio::test]
    async fn index_fixture_vault_fts_hit() {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault");
        assert!(
            fixture.is_dir(),
            "missing fixture vault at {}",
            fixture.display()
        );

        let db_dir = std::env::temp_dir().join(format!(
            "kurultai-pipe-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&db_dir).unwrap();
        let store = Arc::new(SqliteVecStore::open(db_dir.join("store.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let pipeline = IndexPipeline::new(Arc::clone(&store) as Arc<dyn Store>, embedder);

        let mut connector = MarkdownConnector::new();
        let mut extra = HashMap::new();
        extra.insert("root_path".into(), fixture.to_string_lossy().into_owned());
        let config = SourceConfig {
            name: "notes".into(),
            kind: SourceKind::Markdown,
            enabled: true,
            poll_interval_secs: 60,
            extra,
        };
        connector.init(&config).await.unwrap();

        let stats = pipeline
            .index_connector("notes", &connector, true)
            .await
            .unwrap();
        assert!(stats.atoms_indexed > 0);

        let hits = store
            .fts_search("KNOWN_PHRASE_KURULTAI_42", 5, SearchFilter::default())
            .await
            .unwrap();
        assert!(!hits.is_empty(), "expected FTS hit on golden phrase");
        assert_eq!(hits[0].0.source, "notes");
    }

    #[tokio::test]
    async fn index_pipeline_applies_visibility_scope_from_source() {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault");
        assert!(
            fixture.is_dir(),
            "missing fixture vault at {}",
            fixture.display()
        );

        let db_dir = std::env::temp_dir().join(format!(
            "kurultai-pipe-scope-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&db_dir).unwrap();
        let store = Arc::new(SqliteVecStore::open(db_dir.join("store.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let mut pipeline = IndexPipeline::new(Arc::clone(&store) as Arc<dyn Store>, embedder);

        let mut extra = HashMap::new();
        extra.insert("root_path".into(), fixture.to_string_lossy().into_owned());
        extra.insert("default_visibility_scope".into(), "team".into());
        let config = SourceConfig {
            name: "notes".into(),
            kind: SourceKind::Markdown,
            enabled: true,
            poll_interval_secs: 60,
            extra,
        };
        pipeline.register_sources(std::slice::from_ref(&config));

        let mut connector = MarkdownConnector::new();
        connector.init(&config).await.unwrap();

        let stats = pipeline
            .index_connector("notes", &connector, true)
            .await
            .unwrap();
        assert!(stats.atoms_indexed > 0);

        let hits = store
            .fts_search("KNOWN_PHRASE_KURULTAI_42", 5, SearchFilter::default())
            .await
            .unwrap();
        assert!(!hits.is_empty(), "expected FTS hit on golden phrase");
        for (atom, _score) in hits {
            assert_eq!(atom.visibility, VisibilityScope::Team);
        }
    }

    /// Counts embed_batch invocations for hash-skip verification.
    struct CountingEmbedder {
        dim: usize,
        calls: std::sync::Mutex<usize>,
    }

    impl CountingEmbedder {
        fn new(dim: usize) -> Self {
            Self {
                dim,
                calls: std::sync::Mutex::new(0),
            }
        }
        fn calls(&self) -> usize {
            *self.calls.lock().unwrap()
        }
    }

    #[async_trait::async_trait]
    impl Embedder for CountingEmbedder {
        fn name(&self) -> &str {
            "counting"
        }
        fn dim(&self) -> usize {
            self.dim
        }
        fn is_live(&self) -> bool {
            true
        }
        async fn embed(&self, text: &str) -> Result<Vec<f32>> {
            let mut batch = self.embed_batch(&[text]).await?;
            Ok(batch.pop().unwrap())
        }
        async fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
            *self.calls.lock().unwrap() += 1;
            Ok(texts
                .iter()
                .enumerate()
                .map(|(i, _)| {
                    let mut v = vec![0.0f32; self.dim];
                    v[0] = 0.1 + (i as f32) * 0.01;
                    v
                })
                .collect())
        }
    }

    #[tokio::test]
    async fn hash_skip_avoids_second_embed_batch() {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault");
        let db_dir = std::env::temp_dir().join(format!(
            "kurultai-hashskip-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&db_dir).unwrap();
        let store = Arc::new(SqliteVecStore::open(db_dir.join("store.db"), 4).unwrap());
        let embedder = Arc::new(CountingEmbedder::new(4));
        let pipeline = IndexPipeline::new(
            Arc::clone(&store) as Arc<dyn Store>,
            Arc::clone(&embedder) as Arc<dyn Embedder>,
        );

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
        let first_calls = embedder.calls();
        assert!(first_calls >= 1);

        // Incremental re-index of unchanged vault — must not call embed_batch again.
        pipeline
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
        assert_eq!(
            embedder.calls(),
            first_calls,
            "unchanged content must hash-skip re-embed"
        );
    }

    #[tokio::test]
    async fn live_embedder_writes_vectors_searchable() {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault");
        let db_dir = std::env::temp_dir().join(format!(
            "kurultai-live-vec-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&db_dir).unwrap();
        let store = Arc::new(SqliteVecStore::open(db_dir.join("store.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(CountingEmbedder::new(4));
        assert!(embedder.is_live());
        let pipeline = IndexPipeline::new(Arc::clone(&store) as Arc<dyn Store>, embedder);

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

        let q = vec![0.1f32, 0.0, 0.0, 0.0];
        let hits = store
            .vector_search(&q, 5, SearchFilter::default())
            .await
            .unwrap();
        assert!(
            !hits.is_empty(),
            "live embedder must write searchable atoms_vec rows"
        );
    }

    struct Cursorless(crate::types::KnowledgeAtom);

    #[async_trait::async_trait]
    impl Connector for Cursorless {
        fn name(&self) -> &str {
            "cursorless"
        }
        async fn init(&mut self, _config: &SourceConfig) -> Result<()> {
            Ok(())
        }
        async fn poll(&self) -> Result<Vec<crate::types::KnowledgeAtom>> {
            Ok(vec![self.0.clone()])
        }
        async fn full_sync(&self) -> Result<Vec<crate::types::KnowledgeAtom>> {
            self.poll().await
        }
    }

    #[tokio::test]
    async fn incremental_cursor_noop_and_touch_write_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        std::fs::create_dir_all(&root).unwrap();
        let body = note_body("alpha");
        std::fs::write(root.join("a.md"), &body).unwrap();

        let config = notes_config("notes", &root);
        let connector = notes_connector(&config).await;
        let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
        let pipeline = notes_pipeline(&store, &config);

        let first = pipeline
            .index_connector("notes", &connector, true)
            .await
            .unwrap();
        assert_eq!(first.atoms_fetched, 1);
        assert_eq!(first.atoms_indexed, 1);
        let before = store.source_rows("notes").await.unwrap();
        assert_eq!(before.len(), 1);
        let source_updated_at = store
            .get(&before[0].id)
            .await
            .unwrap()
            .unwrap()
            .source_updated_at;
        assert!(store.scan_cursor("notes").await.unwrap().is_some());
        let epoch = store.atom_epoch();

        let noop = pipeline
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
        assert_eq!(noop.atoms_fetched, 0);
        assert_eq!(noop.atoms_indexed, 0);
        assert_eq!(store.atom_epoch(), epoch);

        // Same-size touch with a visible mtime change: the scan catches it, but
        // content did not change, so the row and its source timestamp stay put.
        let path = root.join("a.md");
        let touched_file = std::fs::File::options().write(true).open(&path).unwrap();
        touched_file
            .set_modified(std::time::SystemTime::now() + Duration::from_secs(2))
            .unwrap();
        drop(touched_file);
        let touched = pipeline
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
        assert_eq!(touched.atoms_fetched, 1);
        assert_eq!(touched.atoms_indexed, 1);
        assert_eq!(store.atom_epoch(), epoch);
        let after = store.source_rows("notes").await.unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].indexed_at, before[0].indexed_at);
        assert_eq!(
            store
                .get(&before[0].id)
                .await
                .unwrap()
                .unwrap()
                .source_updated_at,
            source_updated_at
        );

        let full_file = std::fs::File::options().write(true).open(&path).unwrap();
        full_file
            .set_modified(std::time::SystemTime::now() + Duration::from_secs(4))
            .unwrap();
        drop(full_file);
        pipeline
            .index_connector("notes", &connector, true)
            .await
            .unwrap();
        assert_eq!(store.atom_epoch(), epoch);
        let after_full = store.source_rows("notes").await.unwrap();
        assert_eq!(after_full[0].indexed_at, before[0].indexed_at);
        assert_eq!(
            store
                .get(&before[0].id)
                .await
                .unwrap()
                .unwrap()
                .source_updated_at,
            source_updated_at
        );
    }

    #[tokio::test]
    async fn incremental_cursor_updates_only_the_changed_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.md"), note_body("alpha")).unwrap();
        std::fs::write(root.join("b.md"), note_body("bravo")).unwrap();

        let config = notes_config("notes", &root);
        let connector = notes_connector(&config).await;
        let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
        let pipeline = notes_pipeline(&store, &config);
        let first = pipeline
            .index_connector("notes", &connector, true)
            .await
            .unwrap();
        assert_eq!(first.atoms_fetched, 2);
        let before = store.source_rows("notes").await.unwrap();
        let epoch = store.atom_epoch();

        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(root.join("a.md"), note_body("alpha revised")).unwrap();
        let changed = pipeline
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
        assert_eq!(changed.atoms_fetched, 1);
        assert_eq!(changed.atoms_indexed, 1);
        assert!(store.atom_epoch() > epoch);

        let after = store.source_rows("notes").await.unwrap();
        assert_eq!(after.len(), before.len() + 1);
        for old in &before {
            let kept = after.iter().find(|row| row.id == old.id).unwrap();
            assert_eq!(
                kept.indexed_at, old.indexed_at,
                "unrelated or old row {} was restamped",
                old.id
            );
        }
        let added = after
            .iter()
            .find(|row| !before.iter().any(|old| old.id == row.id))
            .unwrap();
        assert_eq!(added.rel_path.as_deref(), Some("a.md"));
        let atom = store.get(&added.id).await.unwrap().unwrap();
        assert!(atom.content.contains("alpha revised"));
    }

    #[tokio::test]
    async fn deleted_file_is_ignored_incrementally_and_removed_by_full_index() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.md"), note_body("alpha")).unwrap();
        std::fs::write(root.join("b.md"), note_body("bravo")).unwrap();

        let config = notes_config("notes", &root);
        let connector = notes_connector(&config).await;
        let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
        let pipeline = notes_pipeline(&store, &config);
        pipeline
            .index_connector("notes", &connector, true)
            .await
            .unwrap();
        let epoch = store.atom_epoch();

        std::fs::remove_file(root.join("b.md")).unwrap();
        let incremental = pipeline
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
        assert_eq!(incremental.atoms_fetched, 0);
        assert_eq!(store.atom_epoch(), epoch);
        assert_eq!(store.source_rows("notes").await.unwrap().len(), 2);

        let full = pipeline
            .index_connector("notes", &connector, true)
            .await
            .unwrap();
        assert_eq!(full.atoms_fetched, 1);
        let rows = store.source_rows("notes").await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].rel_path.as_deref(), Some("a.md"));
    }

    #[tokio::test]
    async fn failed_incremental_write_keeps_cursor_for_retry() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.md"), note_body("alpha")).unwrap();

        let config = notes_config("notes", &root);
        let connector = notes_connector(&config).await;
        let db_path = dir.path().join("store.db");
        let store = Arc::new(SqliteVecStore::open(db_path.clone(), 4).unwrap());
        let pipeline = notes_pipeline(&store, &config);
        pipeline
            .index_connector("notes", &connector, true)
            .await
            .unwrap();
        let cursor_before = store.scan_cursor("notes").await.unwrap().unwrap();

        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(root.join("a.md"), note_body("alpha revised")).unwrap();
        let db = rusqlite::Connection::open(&db_path).unwrap();
        db.execute_batch(
            "CREATE TRIGGER fail_atom_writes BEFORE INSERT ON knowledge_atoms
             BEGIN SELECT RAISE(ABORT, 'forced write failure'); END;",
        )
        .unwrap();
        let err = pipeline
            .index_connector("notes", &connector, false)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("forced write failure"), "{err}");
        assert_eq!(
            store.scan_cursor("notes").await.unwrap().as_deref(),
            Some(cursor_before.as_str())
        );

        db.execute_batch("DROP TRIGGER fail_atom_writes").unwrap();
        let retry = pipeline
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
        assert_eq!(retry.atoms_fetched, 1);
        assert_eq!(retry.atoms_indexed, 1);
        assert_ne!(
            store.scan_cursor("notes").await.unwrap().as_deref(),
            Some(cursor_before.as_str())
        );
        let rows = store.source_rows("notes").await.unwrap();
        let mut found = false;
        for row in rows {
            let atom = store.get(&row.id).await.unwrap().unwrap();
            found |= atom.content.contains("alpha revised");
        }
        assert!(found);
    }

    #[tokio::test]
    async fn post_commit_maintenance_failure_retries_on_next_poll() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.md"), note_body("alpha")).unwrap();

        let config = notes_config("notes", &root);
        let connector = notes_connector(&config).await;
        let db_path = dir.path().join("store.db");
        let store = Arc::new(SqliteVecStore::open(db_path.clone(), 4).unwrap());
        let pipeline = notes_pipeline(&store, &config);
        pipeline
            .index_connector("notes", &connector, true)
            .await
            .unwrap();
        let cursor_before = store.scan_cursor("notes").await.unwrap().unwrap();

        std::thread::sleep(Duration::from_millis(20));
        let linked = format!("{} See [[Deploy Runbook]].", note_body("alpha linked"));
        std::fs::write(root.join("a.md"), linked).unwrap();
        let db = rusqlite::Connection::open(&db_path).unwrap();
        db.execute_batch(
            "CREATE TRIGGER fail_edge_writes BEFORE INSERT ON ontology_entities
             BEGIN SELECT RAISE(ABORT, 'forced edge failure'); END;",
        )
        .unwrap();
        let first = pipeline
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
        assert_eq!(first.atoms_fetched, 1);
        assert!(store
            .get_ontology_entity("ent:deploy-runbook")
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            store.scan_cursor("notes").await.unwrap().as_deref(),
            Some(cursor_before.as_str()),
            "failed upkeep must hold the cursor"
        );

        db.execute_batch("DROP TRIGGER fail_edge_writes").unwrap();
        let epoch = store.atom_epoch();
        let retry = pipeline
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
        assert_eq!(retry.atoms_fetched, 1);
        assert_eq!(retry.atoms_indexed, 1);
        assert_eq!(store.atom_epoch(), epoch, "retry must not rewrite atoms");
        assert!(
            store
                .get_ontology_entity("ent:deploy-runbook")
                .await
                .unwrap()
                .is_some(),
            "retry replays edge extraction for already-written atoms"
        );
        assert_ne!(
            store.scan_cursor("notes").await.unwrap().as_deref(),
            Some(cursor_before.as_str())
        );
    }

    #[tokio::test]
    async fn failed_repoint_rolls_back_and_retries_on_next_scan() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        std::fs::create_dir_all(&root).unwrap();
        let first_a = format!("{} See [[Deploy Runbook]].", note_body("alpha initial"));
        let first_b = format!("{} See [[Rollback Guide]].", note_body("bravo initial"));
        std::fs::write(root.join("a.md"), first_a).unwrap();
        std::fs::write(root.join("b.md"), first_b).unwrap();

        let config = notes_config("notes", &root);
        let connector = notes_connector(&config).await;
        let db_path = dir.path().join("store.db");
        let store = Arc::new(SqliteVecStore::open(db_path.clone(), 4).unwrap());
        let pipeline = notes_pipeline(&store, &config);
        pipeline
            .index_connector("notes", &connector, true)
            .await
            .unwrap();
        let cursor_before = store.scan_cursor("notes").await.unwrap().unwrap();
        let a_doc = crate::ontology::document::document_entity_id("notes", "a.md");
        let b_doc = crate::ontology::document::document_entity_id("notes", "b.md");
        let a_anchor = store
            .get_ontology_entity(&a_doc)
            .await
            .unwrap()
            .unwrap()
            .atom_id
            .unwrap();
        let b_anchor = store
            .get_ontology_entity(&b_doc)
            .await
            .unwrap()
            .unwrap()
            .atom_id
            .unwrap();

        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(
            root.join("a.md"),
            format!("{} See [[Deploy Runbook]].", note_body("alpha revised")),
        )
        .unwrap();
        std::fs::write(
            root.join("b.md"),
            format!("{} See [[Rollback Guide]].", note_body("bravo revised")),
        )
        .unwrap();
        let db = rusqlite::Connection::open(&db_path).unwrap();
        // Anchor updates are sorted by document entity id; fail the last one so
        // the earlier update must actually be rolled back.
        let last_doc = if a_doc > b_doc { &a_doc } else { &b_doc };
        db.execute_batch(&format!(
            "CREATE TRIGGER fail_repoint BEFORE UPDATE ON ontology_entities
             WHEN OLD.id = '{last_doc}'
             BEGIN SELECT RAISE(ABORT, 'forced repoint failure'); END;"
        ))
        .unwrap();
        let failed = pipeline
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
        assert_eq!(failed.atoms_fetched, 2);
        assert_eq!(
            store
                .get_ontology_entity(&a_doc)
                .await
                .unwrap()
                .unwrap()
                .atom_id,
            Some(a_anchor.clone()),
            "earlier anchor update must roll back"
        );
        assert_eq!(
            store
                .get_ontology_entity(&b_doc)
                .await
                .unwrap()
                .unwrap()
                .atom_id,
            Some(b_anchor.clone())
        );
        assert_eq!(
            store.scan_cursor("notes").await.unwrap().as_deref(),
            Some(cursor_before.as_str()),
            "failed upkeep must hold the cursor"
        );

        db.execute_batch("DROP TRIGGER fail_repoint").unwrap();
        let retry = pipeline
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
        assert_eq!(retry.atoms_fetched, 2);
        let mut current_a = None;
        let mut current_b = None;
        for row in store.source_rows("notes").await.unwrap() {
            let Some(atom) = store.get(&row.id).await.unwrap() else {
                continue;
            };
            if atom.metadata.get("rel_path").map(String::as_str) == Some("a.md")
                && atom.content.contains("alpha revised")
            {
                current_a = Some(atom.id.clone());
            }
            if atom.metadata.get("rel_path").map(String::as_str) == Some("b.md")
                && atom.content.contains("bravo revised")
            {
                current_b = Some(atom.id.clone());
            }
        }
        assert_eq!(
            store
                .get_ontology_entity(&a_doc)
                .await
                .unwrap()
                .unwrap()
                .atom_id,
            current_a
        );
        assert_eq!(
            store
                .get_ontology_entity(&b_doc)
                .await
                .unwrap()
                .unwrap()
                .atom_id,
            current_b
        );
        assert_ne!(
            store.scan_cursor("notes").await.unwrap().as_deref(),
            Some(cursor_before.as_str())
        );
    }

    #[tokio::test]
    async fn failed_late_link_rolls_back_graph_batch_and_retries_on_next_scan() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.md"), note_body("alpha initial")).unwrap();

        let config = notes_config("notes", &root);
        let connector = notes_connector(&config).await;
        let db_path = dir.path().join("store.db");
        let store = Arc::new(SqliteVecStore::open(db_path.clone(), 4).unwrap());
        let pipeline = notes_pipeline(&store, &config);
        pipeline
            .index_connector("notes", &connector, true)
            .await
            .unwrap();
        let cursor_before = store.scan_cursor("notes").await.unwrap().unwrap();
        let doc_id = crate::ontology::document::document_entity_id("notes", "a.md");
        let zulu_link = format!("link:{doc_id}:references:ent:zulu-target");
        assert!(store
            .get_ontology_entity("ent:alpha-target")
            .await
            .unwrap()
            .is_none());

        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(
            root.join("a.md"),
            format!(
                "{} See [[Alpha Target]] and [[Zulu Target]].",
                note_body("alpha linked")
            ),
        )
        .unwrap();
        let db = rusqlite::Connection::open(&db_path).unwrap();
        db.execute_batch(&format!(
            "CREATE TRIGGER fail_late_link BEFORE INSERT ON ontology_links
             WHEN NEW.id = '{zulu_link}'
             BEGIN SELECT RAISE(ABORT, 'forced late link failure'); END;"
        ))
        .unwrap();
        let failed = pipeline
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
        assert_eq!(failed.atoms_fetched, 1);
        for id in [doc_id.as_str(), "ent:alpha-target", "ent:zulu-target"] {
            assert!(
                store.get_ontology_entity(id).await.unwrap().is_none(),
                "{id} must roll back with the failed graph batch"
            );
        }
        assert_eq!(
            store
                .list_ontology_links(None)
                .await
                .unwrap()
                .iter()
                .filter(|l| l.actor == "extract:notes")
                .count(),
            0
        );
        assert_eq!(
            store.scan_cursor("notes").await.unwrap().as_deref(),
            Some(cursor_before.as_str()),
            "failed graph batch must hold the cursor"
        );

        db.execute_batch("DROP TRIGGER fail_late_link").unwrap();
        let epoch = store.atom_epoch();
        let retry = pipeline
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
        assert_eq!(retry.atoms_fetched, 1);
        assert_eq!(retry.atoms_indexed, 1);
        assert_eq!(store.atom_epoch(), epoch, "retry must not rewrite atoms");
        for id in [doc_id.as_str(), "ent:alpha-target", "ent:zulu-target"] {
            assert!(
                store.get_ontology_entity(id).await.unwrap().is_some(),
                "{id} must exist after retry"
            );
        }
        let links = store.list_ontology_links(None).await.unwrap();
        let retried: Vec<&crate::types::OntologyLink> = links
            .iter()
            .filter(|l| l.actor == "extract:notes")
            .collect();
        assert_eq!(retried.len(), 2);
        assert!(retried.iter().any(|l| l.id == zulu_link));
        assert_ne!(
            store.scan_cursor("notes").await.unwrap().as_deref(),
            Some(cursor_before.as_str())
        );
    }

    #[tokio::test]
    async fn full_empty_index_still_runs_ontology_tail() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        std::fs::create_dir_all(&root).unwrap();
        let config = notes_config("notes", &root);
        let connector = notes_connector(&config).await;
        let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
        store
            .upsert_ontology_entity(&crate::types::OntologyEntity {
                id: "ent:orphan".into(),
                kind: "instance".into(),
                name: "Orphan".into(),
                atom_id: None,
                attributes: serde_json::json!({"auto": "extract"}),
            })
            .await
            .unwrap();
        let pipeline = notes_pipeline(&store, &config);
        let stats = pipeline
            .index_connector("notes", &connector, true)
            .await
            .unwrap();
        assert_eq!(stats.atoms_fetched, 0);
        assert!(
            store
                .get_ontology_entity("ent:orphan")
                .await
                .unwrap()
                .is_none(),
            "full empty scan still prunes stubs"
        );
    }

    #[tokio::test]
    async fn embedder_or_ontology_change_invalidates_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.md"), note_body("alpha")).unwrap();
        let config = notes_config("notes", &root);
        let connector = notes_connector(&config).await;
        let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());

        let mut off = IndexPipeline::new(
            Arc::clone(&store) as Arc<dyn Store>,
            Arc::new(NullEmbedder::new(4)),
        );
        off.register_sources(std::slice::from_ref(&config));
        off.index_connector("notes", &connector, true)
            .await
            .unwrap();

        let counting = Arc::new(CountingEmbedder::new(4));
        let mut on = IndexPipeline::new(
            Arc::clone(&store) as Arc<dyn Store>,
            Arc::clone(&counting) as Arc<dyn Embedder>,
        );
        on.register_sources(std::slice::from_ref(&config));
        let changed = on
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
        assert_eq!(changed.atoms_fetched, 1);
        assert_eq!(changed.atoms_indexed, 1);
        assert!(counting.calls() >= 1);
        let embedded = store.embedded_inputs("notes").await.unwrap();
        assert!(embedded.values().any(|(_, model)| model == "counting@4"));

        let calls = counting.calls();
        let noop = on
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
        assert_eq!((noop.atoms_fetched, counting.calls()), (0, calls));

        let mut classified = IndexPipeline::new(
            Arc::clone(&store) as Arc<dyn Store>,
            Arc::clone(&counting) as Arc<dyn Embedder>,
        );
        classified.register_sources(std::slice::from_ref(&config));
        classified.with_classification(crate::types::OntologyConfig::default(), None);
        let scanned = classified
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
        assert_eq!(scanned.atoms_fetched, 1);
        assert_eq!(
            store
                .list_ontology_proposals(Some("pending"), 10)
                .await
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn corrupt_cursor_falls_back_to_full_scan_without_writes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.md"), note_body("alpha")).unwrap();
        std::fs::write(root.join("b.md"), note_body("bravo")).unwrap();

        let config = notes_config("notes", &root);
        let connector = notes_connector(&config).await;
        let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
        let pipeline = notes_pipeline(&store, &config);
        pipeline
            .index_connector("notes", &connector, true)
            .await
            .unwrap();
        store
            .record_scan_cursor("notes", "{not json")
            .await
            .unwrap();
        let epoch = store.atom_epoch();

        let fallback = pipeline
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
        assert_eq!(fallback.atoms_fetched, 2);
        assert_eq!(fallback.atoms_indexed, 2);
        assert_eq!(store.atom_epoch(), epoch);
        assert_eq!(store.source_rows("notes").await.unwrap().len(), 2);
        let repaired = store.scan_cursor("notes").await.unwrap().unwrap();
        assert_ne!(repaired, "{not json");
    }

    #[tokio::test]
    async fn changed_root_invalidates_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let root_a = dir.path().join("notes-a");
        let root_b = dir.path().join("notes-b");
        std::fs::create_dir_all(&root_a).unwrap();
        std::fs::create_dir_all(&root_b).unwrap();
        std::fs::write(root_a.join("a.md"), note_body("alpha")).unwrap();
        std::fs::write(root_b.join("b.md"), note_body("bravo")).unwrap();

        let config_a = notes_config("notes", &root_a);
        let connector_a = notes_connector(&config_a).await;
        let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
        notes_pipeline(&store, &config_a)
            .index_connector("notes", &connector_a, true)
            .await
            .unwrap();
        let cursor_a = store.scan_cursor("notes").await.unwrap().unwrap();

        let config_b = notes_config("notes", &root_b);
        let connector_b = notes_connector(&config_b).await;
        let moved = notes_pipeline(&store, &config_b)
            .index_connector("notes", &connector_b, false)
            .await
            .unwrap();
        assert_eq!(moved.atoms_fetched, 1);
        assert_eq!(moved.atoms_indexed, 1);
        let rows = store.source_rows("notes").await.unwrap();
        assert!(rows
            .iter()
            .any(|row| row.rel_path.as_deref() == Some("b.md")));
        assert_ne!(
            store.scan_cursor("notes").await.unwrap().as_deref(),
            Some(cursor_a.as_str())
        );
    }

    #[tokio::test]
    async fn cursorless_connector_still_uses_upsert_changed() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
        let pipeline = IndexPipeline::new(
            Arc::clone(&store) as Arc<dyn Store>,
            Arc::new(NullEmbedder::new(4)),
        );
        let atom = crate::types::KnowledgeAtom {
            id: "cursorless-static".into(),
            source: "cursorless".into(),
            source_id: "static".into(),
            title: "Static".into(),
            content: "static operational notes about deployments, migrations, \
                      rollbacks and checksum verification for the cluster."
                .into(),
            ..Default::default()
        };
        let connector = Cursorless(atom);

        let first = pipeline
            .index_connector("cursorless", &connector, true)
            .await
            .unwrap();
        assert_eq!(first.atoms_fetched, 1);
        assert_eq!(first.atoms_indexed, 1);
        let epoch = store.atom_epoch();

        let second = pipeline
            .index_connector("cursorless", &connector, false)
            .await
            .unwrap();
        assert_eq!(second.atoms_fetched, 1);
        assert_eq!(second.atoms_indexed, 1);
        assert_eq!(store.atom_epoch(), epoch);
        assert_eq!(store.source_rows("cursorless").await.unwrap().len(), 1);
    }
}
