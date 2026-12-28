mod reconcile;
pub use reconcile::{
    clear as clear_reconcile, overview as reconcile_overview, Hold, LastReport, Preview,
    ReconcileMode, ReconcileReport, ReconcileSettings, SourceReconcile,
};

use crate::connectors::{ConnectorRegistry, DeletionBlock, Listing, Manifest, RootIdentity, Scan};
use crate::embed::{embed_input, embed_model_id, Embedder, MultiVectorEmbedder};
use crate::error::{KurultaiError, Result};
use crate::hashutil::sha256_hex;
use crate::ontology::classify::{candidates, propose_classes, Candidate, ClassPicker};
use crate::ontology::document::{atom_entity_id, chunk_order};
use crate::quality::gate::{evaluate_replacing, Replaced};
use crate::quality::{apply_gate, evaluate};
use crate::store::{Replacement, Retention, Store, ARCHIVE_KEEP_DAYS};
use crate::types::{CorpusTier, KnowledgeAtom, OntologyConfig, SourceConfig, VisibilityScope};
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
        let Scan { atoms, manifest } = connector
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

    /// The kept paths of `source_name`, and every pending atom id.
    async fn held_rows(&self, source_name: &str) -> Result<(BTreeSet<String>, HashSet<String>)> {
        let kept = reconcile::kept_paths(self.store.as_ref(), source_name).await?;
        let pending = self.store.pending_removal_ids().await?;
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
        for (name, connector) in registry.iter() {
            match self
                .index_source(name, connector, full, &mut documents)
                .await
            {
                Ok(stats) => report.stats.push(stats),
                Err(e) => {
                    tracing::warn!(source = %name, error = %e, "source index failed");
                    report.failures.push(e);
                }
            }
        }
        // One pass for the whole run: the cap and class ordering span sources.
        self.classify(documents).await;

        // Near-dupe off the write hot path — fire-and-forget after the batch.
        let store = Arc::clone(&self.store);
        let embedder = Arc::clone(&self.embedder);
        tokio::spawn(async move {
            match crate::quality::near_dupe::run_near_dupe_pass(store.as_ref(), &embedder).await {
                Ok((merges, pending)) if merges > 0 || pending > 0 => {
                    tracing::info!(merges, pending, "near-dupe pass complete");
                }
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "near-dupe pass failed"),
            }
        });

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
        let stats = self
            .index_source(source_name, connector, full, &mut documents)
            .await?;
        self.classify(documents).await;
        Ok(stats)
    }

    /// Queue class proposals. A failure never fails the index run.
    async fn classify(&self, documents: Vec<Candidate>) {
        let Some(config) = &self.ontology else {
            return;
        };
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
        atoms: &'a [KnowledgeAtom],
    ) -> HashMap<String, &'a KnowledgeAtom> {
        let mut anchors: HashMap<String, &KnowledgeAtom> = HashMap::new();
        for atom in atoms {
            let anchor = anchors.entry(atom_entity_id(atom)).or_insert(atom);
            if chunk_order(atom) < chunk_order(anchor) {
                *anchor = atom;
            }
        }
        let store = self.store.as_ref();
        let upkeep = async {
            crate::ontology::drop_chunk_instances(store, atoms).await?;
            for anchor in anchors.values() {
                crate::ontology::repoint_instance(store, anchor).await?;
            }
            Result::Ok(())
        };
        if let Err(e) = upkeep.await {
            tracing::warn!(error = %e, "ontology instance upkeep failed");
        }
        anchors
    }

    /// Bi-temporal-lite (U4): frontmatter `supersedes:` marks the older atoms
    /// invalid from now; exclusion is enforced at query time.
    async fn apply_supersedes(&self, source_name: &str, atoms: &[KnowledgeAtom]) {
        let mut superseded_total = 0u64;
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
                            tracing::warn!(atom = %atom.id, error = %e, "mark_superseded failed")
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(atom = %atom.id, error = %e, "supersede resolution failed")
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
        for id in &plan.seen_again {
            self.restore_demoted(id).await?;
        }
        let mut missing: Vec<String> = plan.missing.iter().cloned().collect();
        missing.sort();
        report.marked = self.store.mark_pending_removal(&missing, scan_time).await? as usize;
        // Refused and blocked rows too: left trusted, the sweep could fold the
        // copy on disk into one whose file is gone.
        let mut absent: Vec<&String> = plan.absent.iter().collect();
        absent.sort();
        for id in absent {
            self.demote_duplicate(id, &plan.absent).await?;
        }
        let due = self.store.pending_due(&missing, scan_time).await?;
        // First, so no content is left without a trusted copy.
        for removal in &due {
            self.release_duplicate(&removal.content_hash).await?;
        }
        let ids: Vec<String> = due.into_iter().map(|d| d.id).collect();
        report.purged = self.store.archive_pending(&ids, scan_time).await?.len();
        Ok(())
    }

    /// An absent copy whose text a live atom holds is not shown twice.
    async fn demote_duplicate(&self, id: &str, absent: &HashSet<String>) -> Result<()> {
        let Some(atom) = self.store.get(id).await? else {
            return Ok(());
        };
        if atom.trust_lane != crate::types::TrustLane::Trusted {
            return Ok(());
        }
        let hash = sha256_hex(&atom.content);
        let holder = self
            .store
            .trusted_by_content_hash(&hash)
            .await?
            .into_iter()
            .map(|(holder, _)| holder)
            .find(|holder| holder != id && !absent.contains(holder));
        if let Some(holder) = holder {
            let reason = format!("pending_duplicate:{holder}");
            self.store
                .set_trust_lane(id, crate::types::TrustLane::Quarantine, Some(&reason))
                .await?;
        }
        Ok(())
    }

    /// Undo [`Self::demote_duplicate`] for a kept file that is there again, if
    /// nothing else holds its text.
    async fn restore_demoted(&self, id: &str) -> Result<()> {
        let Some(atom) = self.store.get(id).await? else {
            return Ok(());
        };
        let demoted = atom
            .quarantine_reason
            .as_deref()
            .is_some_and(|r| r.starts_with("pending_duplicate:"));
        let hash = sha256_hex(&atom.content);
        if demoted
            && self
                .store
                .find_trusted_by_content_hash(&hash)
                .await?
                .is_none()
        {
            self.store
                .set_trust_lane(id, crate::types::TrustLane::Trusted, None)
                .await?;
        }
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

    async fn index_source(
        &self,
        source_name: &str,
        connector: &dyn crate::connectors::Connector,
        full: bool,
        documents: &mut Vec<Candidate>,
    ) -> Result<IndexStats> {
        let started = Instant::now();
        tracing::info!(source = %source_name, full, "index started");

        let scan_started = chrono::Utc::now();
        let Scan {
            mut atoms,
            manifest,
        } = if full {
            connector.scan().await.map_err(|e| {
                KurultaiError::connector(source_name, format!("full_sync failed: {e}"))
            })?
        } else {
            let atoms = connector
                .poll()
                .await
                .map_err(|e| KurultaiError::connector(source_name, format!("poll failed: {e}")))?;
            Scan {
                atoms,
                manifest: None,
            }
        };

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
            let mut kept = BTreeSet::new();
            for row in self.store.source_rows(source_name).await? {
                if plan.absent.contains(&row.id) {
                    kept.extend(row.rel_path);
                }
            }
            let json = serde_json::to_string(&kept)
                .map_err(|e| KurultaiError::Store(format!("encode reconcile kept: {e}")))?;
            self.store.record_reconcile_kept(source_name, &json).await?;
        }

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
                self.store
                    .upsert_batch(&enriched)
                    .await
                    .map_err(|e| KurultaiError::Store(format!("upsert_batch failed: {e}")))?;
            }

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
                self.apply_supersedes(source_name, &enriched).await;
            }

            if self.late_embedder.is_live() {
                // Late-interaction lane: per-token vectors for trusted atoms only.
                // Best-effort — failures log and skip, never fail the index.
                let trusted: Vec<&crate::types::KnowledgeAtom> = enriched
                    .iter()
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
                            continue;
                        }
                    };
                    for (atom, vecs) in chunk.iter().zip(batch) {
                        if vecs.is_empty() {
                            continue;
                        }
                        if let Err(e) = self.store.upsert_multivecs(&atom.id, &vecs).await {
                            tracing::warn!(atom = %atom.id, error = %e, "multivec upsert failed");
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
            let anchors = self.maintain_instances(&enriched).await;
            let mut edge_atoms = 0usize;
            let mut edge_links = 0usize;
            for atom in &enriched {
                let anchor = anchors.get(&atom_entity_id(atom)).copied().unwrap_or(atom);
                match crate::ontology::apply_extracted_edges(
                    self.store.as_ref(),
                    atom,
                    anchor,
                    source_name,
                )
                .await
                {
                    Ok((_, l)) => {
                        if l > 0 {
                            edge_atoms += 1;
                            edge_links += l;
                        }
                    }
                    Err(e) => {
                        tracing::warn!(atom = %atom.id, error = %e, "edge extraction failed")
                    }
                }
            }
            if edge_links > 0 {
                tracing::info!(
                    source = %source_name,
                    atoms = edge_atoms,
                    links = edge_links,
                    "extracted references edges"
                );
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
            for id in absent {
                self.demote_duplicate(id, absent).await?;
            }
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
            documents.extend(candidates(&enriched));
        }

        // Inbox tray finalization (trusted → processed/, quarantine → failed/).
        if let Err(e) = crate::connectors::inbox::finalize_inbox_batch(&enriched) {
            tracing::warn!(source = %source_name, error = %e, "inbox tray finalize failed");
        }

        let duration_ms = started.elapsed().as_millis();
        tracing::info!(
            source = %source_name,
            fetched,
            indexed = enriched.len(),
            duration_ms,
            "index complete"
        );

        Ok(IndexStats {
            source: source_name.to_string(),
            atoms_fetched: fetched,
            atoms_indexed: enriched.len(),
            duration_ms,
            full_sync: full,
            reconcile: report,
        })
    }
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
    use std::path::PathBuf;
    use std::sync::Arc;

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
}
