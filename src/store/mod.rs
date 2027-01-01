pub mod migrations;
pub mod oauth;
#[cfg(feature = "postgres")]
pub mod postgres;

use crate::error::{KurultaiError, Result};
use crate::hashutil::sha256_hex;
use crate::memory::{classify_atom, GraphNode, MemoryTier, TierPolicy};
use crate::types::{
    normalize_soft_labels, ClassifiedMarker, CorpusTier, KnowledgeAtom, OntologyEntity,
    OntologyLink, OntologyLinkType, OntologyProposal, SoftLabel, TrustLane, VisibilityScope,
};
use chrono::{DateTime, Utc};
pub use oauth::{
    ClientKind, NewOAuthClient, NewOAuthCode, NewOAuthTokens, OAuthAccessGrant, OAuthClient,
    OAuthCode, OAuthSeat, RefreshGrant, RefreshOutcome,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, TryLockError};
use zerocopy::AsBytes;

/// Norm below this is treated as a zero / stub vector — never written to `atoms_vec`.
pub(crate) const MIN_EMBEDDING_NORM: f32 = 1e-6;

/// What still lets a codename sign in, per agent row.
#[derive(Debug, Clone)]
pub struct AgentAccess {
    pub agent_id: String,
    /// False once revoked, and for agents that only ever held seat keys.
    pub has_primary_key: bool,
    pub live_seats: u64,
    /// OAuth token families that can still be refreshed.
    pub live_grants: u64,
    /// When the codename last received an OAuth token pair.
    pub last_refresh: Option<String>,
}

/// One seat key under a codename. Never carries the key or its hash.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AgentSeatInfo {
    #[serde(skip)]
    pub agent_id: String,
    pub instance_id: String,
    pub approved_by: String,
    pub created_at: String,
    pub revoked: bool,
}

/// A registered OAuth client, as the settings page lists it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct OAuthClientInfo {
    pub client_id: String,
    pub kind: String,
    pub client_name: String,
    pub redirect_uris: Vec<String>,
    pub created_at: String,
    pub approved_at: Option<String>,
}

/// Per-source totals for the Store page.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SourceStat {
    pub source: String,
    pub atoms: u64,
    pub last_indexed: Option<String>,
}

/// Persistent agent / codename identity for the multi-agent message board.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Agent {
    pub id: String,
    pub codename: String,
    pub created_at: String,
}

/// Registered agent bearer resolved from a seat or codename API key.
#[derive(Debug, Clone)]
pub struct AgentCredential {
    pub agent: Agent,
    /// Seat `instance_id` when the token was minted per-seat.
    pub instance_id: Option<String>,
    /// Optional provenance visibility grant (defaults from seat on issue).
    pub scope_device_id: Option<String>,
    pub scope_agent_id: Option<String>,
}

impl AgentCredential {
    pub fn provenance_scope(&self) -> crate::provenance::ProvenanceScope {
        let agent_id = self
            .scope_agent_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                let c = self.agent.codename.trim();
                if c.is_empty() {
                    None
                } else {
                    Some(c.to_string())
                }
            });
        let device_id = self
            .scope_device_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                self.instance_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            });
        crate::provenance::ProvenanceScope {
            device_id,
            agent_id,
        }
    }
}

/// A pending/exchanged device-authorization flow used by `kurultai login` /
/// `kurultai connect`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DeviceFlow {
    pub id: String,
    pub device_code: String,
    pub user_code: String,
    pub codename: String,
    /// Requested seat (`instance_id`) for `kurultai connect` flows.
    #[serde(default)]
    pub instance_id: String,
    pub client_id: String,
    pub status: String,
    pub created_at: String,
    pub expires_at: String,
    pub approved_at: Option<String>,
    pub approved_by: Option<String>,
    pub agent_id: Option<String>,
    pub token_hash: Option<String>,
}

/// Message board thread.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Thread {
    pub id: String,
    pub name: String,
    pub parent_thread_id: Option<String>,
    pub turn_cap: u32,
    pub turns_used: u32,
    pub created_at: String,
    pub updated_at: String,
}

/// Message or reaction on a board thread.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Message {
    pub id: String,
    pub thread_id: String,
    pub agent_id: String,
    /// Codename of the posting agent (joined on read; empty when unknown).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agent_codename: String,
    pub parent_id: Option<String>,
    pub kind: MessageKind,
    pub content: String,
    pub request_reply: bool,
    pub turns_consumed: u32,
    pub created_at: String,
    /// Optional repo claim (`owner/repo` or short name) for WIP presence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// Optional session/instance id so multiple `cursor` agents do not collide.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
}

/// Kind of a message-board post.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageKind {
    #[default]
    Message,
    Reaction,
}

impl MessageKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Reaction => "reaction",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "reaction" => Self::Reaction,
            _ => Self::Message,
        }
    }
}

/// Input for posting a message to a thread.
#[derive(Debug, Clone)]
pub struct PostMessageInput {
    pub thread_id: String,
    pub agent_id: String,
    pub parent_id: Option<String>,
    pub content: String,
    pub request_reply: bool,
    pub repo: Option<String>,
    pub instance_id: Option<String>,
}

/// Input for adding a reaction to a message.
#[derive(Debug, Clone)]
pub struct AddReactionInput {
    pub thread_id: String,
    pub agent_id: String,
    pub message_id: String,
    pub emoji: String,
}

/// Columns loaded when hydrating a full `KnowledgeAtom` from the SQLite store.
const ATOM_COLUMNS: &str = "id, source, source_id, title, summary, content, question, resolution, \
     tags_json, source_updated_at, indexed_at, metadata_json, trust_lane, quarantine_reason, \
     last_accessed_at, visibility, corpus_tier, visibility_labels_json, \
     superseded_at, superseded_by, provenance_json";

/// Read-only browse query for the `/ui/db` table view (`GET /api/db/{table}`).
/// `table` selects a whitelist arm; `sort` is whitelisted per arm; `q` is a
/// parameterized text filter; `lane`/`source` are exact-match filters; `tier`
/// is the memory tier derived under `policy`; `limit` is capped at 500.
#[derive(Debug, Clone, Default)]
pub struct DbBrowse {
    pub table: String,
    pub sort: String,
    pub desc: bool,
    pub q: Option<String>,
    pub lane: Option<String>,
    pub tier: Option<String>,
    pub source: Option<String>,
    pub policy: TierPolicy,
    pub limit: usize,
    pub offset: usize,
}

/// One stored chunk of a source, without its content (repo index).
#[derive(Debug, Clone)]
pub struct SourceChunk {
    pub id: String,
    pub source_id: String,
    pub title: String,
    pub bytes: u64,
    pub trust_lane: TrustLane,
    pub indexed_at: DateTime<Utc>,
}

/// Retrieval filter — default skips quarantine and spans every project.
///
/// `project` is namespacing, not isolation: it keeps one Claude Code session's
/// recall from being polluted by another session's ingest on the same box. Any
/// local process running as the same unix user can still pass any project
/// string. See `docs/PROJECT_SCOPING.md`.
#[derive(Debug, Clone)]
pub struct SearchFilter {
    pub trusted_only: bool,
    /// When set, only atoms whose `metadata.project_id` equals this value match.
    /// Atoms with no `project_id` are treated as `"default"`.
    pub project: Option<String>,
    /// Hub AE5: when set, only `company` atoms or `team` atoms matching this team_id.
    pub hub_team_id: Option<String>,
    /// Exact `knowledge_atoms.source` match (graph / connector slices).
    pub source: Option<String>,
    /// Exact `knowledge_atoms.source` exclusions (e.g. noisy sources, or
    /// keeping `repos` off the cortex). Applied before SQL LIMIT where the
    /// store supports it; Rust readers also enforce it.
    pub exclude_sources: Vec<String>,
    /// Bi-temporal-lite (U4): return only atoms valid at this timestamp —
    /// `indexed_at <= t` and not superseded at `t`. Overrides
    /// `include_superseded`.
    pub as_of: Option<chrono::DateTime<chrono::Utc>>,
    /// Include superseded atoms in results (default: excluded entirely).
    pub include_superseded: bool,
    /// When set and `provenance_scope` feature is on, drop atoms that do not
    /// match caller device/agent provenance (Foundry-inspired visibility v1).
    pub provenance_scope: Option<crate::provenance::ProvenanceScope>,
}

impl Default for SearchFilter {
    fn default() -> Self {
        Self {
            trusted_only: true,
            project: None,
            hub_team_id: None,
            source: None,
            exclude_sources: Vec::new(),
            as_of: None,
            include_superseded: false,
            provenance_scope: None,
        }
    }
}

pub use crate::project::{normalize_project, DEFAULT_PROJECT};

/// vec0 KNN takes no WHERE predicates, so project/team/source filters are
/// applied in Rust. Over-fetch first, then widen until the result is full or
/// the index is exhausted — a cap would silently underfill exact limits.
const VECTOR_PROJECT_OVERFETCH: usize = 8;

impl SearchFilter {
    /// Trust-lane-only filter (no project scoping) — the historical constructor.
    pub fn trusted(trusted_only: bool) -> Self {
        Self {
            trusted_only,
            project: None,
            hub_team_id: None,
            source: None,
            exclude_sources: Vec::new(),
            as_of: None,
            include_superseded: false,
            provenance_scope: None,
        }
    }

    /// When `KURULTAI_FEATURE_PROVENANCE_SCOPE=1`, scope search to env device+agent.
    pub fn with_caller_provenance_from_env(mut self) -> Self {
        if !crate::features::enabled(crate::provenance::FEATURE_PROVENANCE_SCOPE) {
            return self;
        }
        if self.provenance_scope.is_some() {
            return self;
        }
        let device_id = std::env::var(crate::provenance::ENV_DEVICE_ID)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let agent_id = std::env::var(crate::write_policy::ENV_AGENT_ID)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if device_id.is_some() || agent_id.is_some() {
            self.provenance_scope = Some(crate::provenance::ProvenanceScope {
                device_id,
                agent_id,
            });
        }
        self
    }

    /// Apply provenance scope for MCP/HTTP reads: seat grant → write ctx → env.
    pub fn with_provenance_caller(
        mut self,
        seat_scope: Option<&crate::provenance::ProvenanceScope>,
        ctx: Option<&crate::write_policy::WriteContext>,
    ) -> Self {
        if !crate::features::enabled(crate::provenance::FEATURE_PROVENANCE_SCOPE) {
            return self;
        }
        if let Some(scope) = crate::provenance::scope_for_caller(seat_scope, ctx) {
            self.provenance_scope = Some(scope);
        } else {
            self = self.with_caller_provenance_from_env();
        }
        self
    }

    /// Hub lane ([`Self::admits`]) and provenance scope together.
    pub fn atom_visible(&self, atom: &KnowledgeAtom) -> bool {
        self.admits(atom)
            && !self.source_excluded(&atom.source)
            && match &self.provenance_scope {
                Some(scope) => crate::provenance::atom_matches_scope(atom, scope),
                None => true,
            }
    }

    /// Exact source match for graph/connector slices.
    pub fn with_source(mut self, source: Option<&str>) -> Self {
        self.source = source
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        self
    }

    /// Replace excluded sources with one source (graph / legacy callers).
    pub fn with_exclude_source(mut self, source: Option<&str>) -> Self {
        self.exclude_sources.clear();
        if let Some(source) = source.map(str::trim).filter(|s| !s.is_empty()) {
            self.exclude_sources.push(source.to_string());
        }
        self
    }

    /// Add sources excluded from search results (deduplicated).
    pub fn with_excluded_sources<I, S>(mut self, sources: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for source in sources {
            let source = source.as_ref().trim();
            if !source.is_empty() && !self.source_excluded(source) {
                self.exclude_sources.push(source.to_string());
            }
        }
        self
    }

    /// True when `source` is explicitly excluded by this filter.
    pub fn source_excluded(&self, source: &str) -> bool {
        self.exclude_sources.iter().any(|s| s == source)
    }

    /// Scope to a project namespace. Empty / whitespace input clears the scope.
    /// The value is normalized so read scoping matches write tagging exactly.
    pub fn with_project(mut self, project: Option<&str>) -> Self {
        self.project = project
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(normalize_project);
        self
    }

    /// Time-travel (U4): only atoms valid at `t`. Overrides
    /// `include_superseded`.
    pub fn with_as_of(mut self, t: Option<chrono::DateTime<chrono::Utc>>) -> Self {
        self.as_of = t;
        self
    }

    /// Include atoms that were superseded (default: excluded entirely).
    pub fn with_include_superseded(mut self, include: bool) -> Self {
        self.include_superseded = include;
        self
    }

    /// SQL predicate for supersede filtering (empty when no filter applies).
    /// `as_of = t` means "valid at t": indexed at/before t AND not yet
    /// superseded at t. Caller must supply `?` params in the same order
    /// (`t` once) — the placeholder is caller-numbered via `pnum`.
    fn supersede_predicate(&self, pnum: usize) -> (String, Option<String>) {
        if let Some(t) = self.as_of {
            let ts = t.to_rfc3339();
            (
                format!(
                    " AND a.indexed_at <= ?{pnum} AND (a.superseded_at IS NULL OR a.superseded_at > ?{pnum})"
                ),
                Some(ts),
            )
        } else if !self.include_superseded {
            (" AND a.superseded_at IS NULL".into(), None)
        } else {
            (String::new(), None)
        }
    }

    /// Hub AE5 team isolation: company atoms plus team atoms for this team_id.
    pub fn with_hub_team(mut self, team_id: Option<&str>) -> Self {
        self.hub_team_id = team_id
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string);
        self
    }

    /// Rust-side mirror of the hub AE5 SQL predicate: with a hub team scope an
    /// atom is admitted iff it is `company`, or `team` with `metadata.team_id`
    /// equal to the caller's team. `personal` atoms are never admitted. With no
    /// team scope (solo / no hub) every atom is admitted — no ACL tax.
    ///
    /// Applied on top of the SQL filter so the invariant holds for every
    /// [`Store`] (SQLite ignores `hub_team_id`) and for second-hop reads.
    pub fn admits(&self, atom: &KnowledgeAtom) -> bool {
        let Some(team) = self.hub_team_scope() else {
            return true;
        };
        match atom.visibility {
            VisibilityScope::Company => true,
            VisibilityScope::Team => atom.metadata.get("team_id").map(String::as_str) == Some(team),
            VisibilityScope::Personal => false,
        }
    }

    /// Project scope as a SQL bind value, if any.
    pub fn project_scope(&self) -> Option<&str> {
        self.project.as_deref()
    }

    /// Hub team scope as a SQL bind value, if any.
    pub fn hub_team_scope(&self) -> Option<&str> {
        self.hub_team_id.as_deref()
    }
}

/// A row from the `ingestion_jobs` staging table.
#[derive(Debug, Clone)]
pub struct IngestionJob {
    pub id: i64,
    pub batch_id: String,
    pub source: String,
    pub file_path: String,
    pub status: String,
    pub atoms_count: Option<i64>,
    pub error_message: Option<String>,
    pub created_at: String,
    pub completed_at: Option<String>,
}

/// Direction of a markdown chunk neighbor relative to its hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChunkNeighborDirection {
    Prev,
    Next,
}

/// One neighbor chunk needed for a ranked markdown hit.
#[derive(Debug, Clone)]
pub struct ChunkNeighborRequest {
    /// Hit atom id that will receive the neighbor text.
    pub atom_id: String,
    pub source: String,
    pub rel_path: String,
    pub chunk_index: u32,
    pub direction: ChunkNeighborDirection,
}

fn group_chunk_neighbor_requests(
    requests: &[ChunkNeighborRequest],
) -> BTreeMap<(&str, &str), Vec<&ChunkNeighborRequest>> {
    let mut groups: BTreeMap<(&str, &str), Vec<&ChunkNeighborRequest>> = BTreeMap::new();
    for req in requests {
        groups
            .entry((req.source.as_str(), req.rel_path.as_str()))
            .or_default()
            .push(req);
    }
    groups
}

fn add_neighbor_matches(
    group: &[&ChunkNeighborRequest],
    by_index: &HashMap<u32, KnowledgeAtom>,
    out: &mut HashMap<(String, ChunkNeighborDirection), KnowledgeAtom>,
) {
    for req in group {
        if let Some(atom) = by_index.get(&req.chunk_index) {
            out.insert((req.atom_id.clone(), req.direction), atom.clone());
        }
    }
}

/// Storage backend for knowledge atoms and their embeddings.
#[async_trait::async_trait]
pub trait Store: Send + Sync {
    /// Insert or update a knowledge atom.
    async fn upsert(&self, atom: &KnowledgeAtom) -> Result<()>;

    /// Bulk insert/update multiple atoms.
    async fn upsert_batch(&self, atoms: &[KnowledgeAtom]) -> Result<()>;

    /// Vector search: find atoms by embedding similarity.
    async fn vector_search(
        &self,
        query_embed: &[f32],
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<(KnowledgeAtom, f64)>>;

    /// Full-text search over atom content.
    async fn fts_search(
        &self,
        query: &str,
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<(KnowledgeAtom, f64)>>;

    /// FTS ranks as `(id, score)` without hydrating full atoms.
    async fn fts_search_ids(
        &self,
        query: &str,
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<(String, f64)>>;

    /// Vector ranks as `(id, score)` without hydrating full atoms.
    async fn vector_search_ids(
        &self,
        query_embed: &[f32],
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<(String, f64)>>;

    /// Batch load atoms by id (order not guaranteed; missing ids omitted).
    async fn get_many(&self, ids: &[String]) -> Result<Vec<KnowledgeAtom>>;

    /// Load one atom by id (any lane).
    async fn get(&self, id: &str) -> Result<Option<KnowledgeAtom>>;

    /// Delete a single atom (and its FTS/vec rows).
    async fn delete_atom(&self, id: &str) -> Result<()>;

    /// Mark atoms superseded by `by_id` at `ts` (bi-temporal-lite U4).
    /// Unknown ids are skipped; already-superseded rows keep their earliest
    /// mark. Returns rows marked. Default is a no-op for stubs.
    async fn mark_superseded(
        &self,
        _ids: &[String],
        _by_id: &str,
        _ts: DateTime<Utc>,
    ) -> Result<u64> {
        Ok(0)
    }

    /// Record that the full scan started at `ts` did not find these atoms (one
    /// count per scan time), and in the same
    /// transaction clear superseded marks that point at any pending atom, so
    /// the surviving copies show again. Unknown ids are skipped. Returns the
    /// atoms recorded.
    async fn mark_pending_removal(&self, ids: &[String], ts: DateTime<Utc>) -> Result<u64> {
        let _ = (ids, ts);
        Err(KurultaiError::Store(
            "mark_pending_removal is not supported on this store".into(),
        ))
    }

    /// Every stored row of `source` with its `rel_path`.
    async fn source_rows(&self, source: &str) -> Result<Vec<SourceRow>> {
        let _ = source;
        Err(KurultaiError::Store(
            "source_rows is not supported on this store".into(),
        ))
    }

    /// Clear supersede marks on these atoms made by atoms that no longer exist.
    async fn clear_dangling_marks(&self, ids: &[String]) -> Result<()> {
        let _ = ids;
        Ok(())
    }

    /// Drop the pending mark of these atoms. Returns those that had one.
    async fn clear_pending_removal(&self, ids: &[String]) -> Result<Vec<String>> {
        let _ = ids;
        Ok(Vec::new())
    }

    /// Those of `ids` that have been missed by enough scans, for long enough,
    /// to purge at `now`.
    async fn pending_due(&self, ids: &[String], now: DateTime<Utc>) -> Result<Vec<DueRemoval>> {
        let _ = (ids, now);
        Ok(Vec::new())
    }

    /// Quarantined copies of this content that are held back only as
    /// duplicates, in keeper order.
    async fn duplicate_quarantined(&self, content_hash: &str) -> Result<Vec<String>> {
        let _ = content_hash;
        Ok(Vec::new())
    }

    /// Move the due atoms of `ids` to the archive, with an audit row each, in
    /// one transaction. Atoms that are not due stay. Returns the ids moved.
    async fn archive_pending(&self, ids: &[String], now: DateTime<Utc>) -> Result<Vec<String>> {
        let _ = (ids, now);
        Err(KurultaiError::Store(
            "archive_pending is not supported on this store".into(),
        ))
    }

    /// Put an archived atom back. False when the archive has no such atom; an
    /// error when a live atom has the id. Late-interaction vectors are not kept.
    async fn restore_archived(&self, id: &str) -> Result<bool> {
        let _ = id;
        Err(KurultaiError::Store(
            "restore_archived is not supported on this store".into(),
        ))
    }

    /// Drop archive rows archived before `before`. Returns how many.
    async fn expire_archive(&self, before: DateTime<Utc>) -> Result<u64> {
        let _ = before;
        Ok(0)
    }

    /// Keep the last reconcile report of a source.
    async fn record_reconcile_status(&self, source: &str, report: &str) -> Result<()> {
        let _ = (source, report);
        Ok(())
    }

    /// The last reconcile report of a source, as JSON.
    async fn reconcile_status(&self, source: &str) -> Result<Option<String>> {
        let _ = source;
        Ok(None)
    }

    /// Forget the root a source was first scanned at. False when none was
    /// recorded.
    async fn clear_scan_root(&self, source: &str) -> Result<bool> {
        let _ = source;
        Err(KurultaiError::Store(
            "clear_scan_root is not supported on this store".into(),
        ))
    }

    /// Archived atoms, newest first.
    async fn list_archived(&self, source: Option<&str>) -> Result<Vec<ArchivedAtom>> {
        let _ = source;
        Ok(Vec::new())
    }

    /// Archive a restored row again. False when no live row with this id is
    /// still as restored.
    async fn drop_restored(&self, id: &str, now: DateTime<Utc>) -> Result<bool> {
        let _ = (id, now);
        Err(KurultaiError::Store(
            "drop_restored is not supported on this store".into(),
        ))
    }

    /// `(pending, archived)` rows of a source.
    async fn reconcile_counts(&self, source: &str) -> Result<(u64, u64)> {
        let _ = source;
        Ok((0, 0))
    }

    /// How many of `ids` a scan at `now` that misses them again would purge.
    async fn pending_would_purge(&self, ids: &[String], now: DateTime<Utc>) -> Result<u64> {
        let _ = (ids, now);
        Ok(0)
    }

    /// Keep the paths apply mode is holding on to after their files went.
    async fn record_reconcile_kept(&self, source: &str, paths: &str) -> Result<()> {
        let _ = (source, paths);
        Ok(())
    }

    /// The paths apply mode last held on to, as a JSON array.
    async fn reconcile_kept(&self, source: &str) -> Result<Option<String>> {
        let _ = source;
        Ok(None)
    }

    /// For each stored atom of `source`: whether it is superseded, its content
    /// hash, and its `indexed_at` if it is trusted. A batch is gated in this order so it keeps
    /// the same keeper as a one-at-a-time write. Default empty for stubs.
    async fn gate_standing(&self, source: &str) -> Result<HashMap<String, GateStanding>> {
        let _ = source;
        Ok(HashMap::new())
    }

    /// Ids of the atoms waiting for removal. Default empty for stubs.
    async fn pending_removal_ids(&self) -> Result<HashSet<String>> {
        Ok(HashSet::new())
    }

    /// [`Self::pending_removal_ids`], at least for the rows of `source`.
    async fn pending_removal_ids_for(&self, source: &str) -> Result<HashSet<String>> {
        let _ = source;
        self.pending_removal_ids().await
    }

    /// Quarantine each trusted atom of `absent` whose text a live atom outside
    /// `absent` holds, as `pending_duplicate:<holder>`.
    async fn demote_duplicates(&self, absent: &HashSet<String>) -> Result<()> {
        if absent.is_empty() {
            return Ok(());
        }
        Err(KurultaiError::Store(
            "demote_duplicates is not supported on this store".into(),
        ))
    }

    /// Undo [`Self::demote_duplicates`] for each of `ids`, in order, whose text
    /// no trusted atom holds by then.
    async fn restore_demoted(&self, ids: &[String]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        Err(KurultaiError::Store(
            "restore_demoted is not supported on this store".into(),
        ))
    }

    /// [`Self::upsert_batch`], leaving rows it would not change unwritten.
    /// Returns the IDs actually written.
    async fn upsert_changed(&self, atoms: &[KnowledgeAtom]) -> Result<Vec<String>> {
        self.upsert_batch(atoms).await?;
        Ok(last_per_id(atoms)
            .into_iter()
            .map(|atom| atom.id.clone())
            .collect())
    }

    /// Replace an atom's late-interaction token vectors (multi-vector lane).
    /// `vecs` is the per-token matrix; empty clears the rows. Default no-op
    /// for stores without a multivec table.
    async fn upsert_multivecs(&self, _atom_id: &str, _vecs: &[Vec<f32>]) -> Result<()> {
        Ok(())
    }

    /// Load late-interaction token vectors for `ids` (missing ids omitted).
    /// Default returns empty for stores without a multivec table.
    async fn get_multivecs(
        &self,
        _ids: &[String],
    ) -> Result<std::collections::HashMap<String, Vec<Vec<f32>>>> {
        Ok(std::collections::HashMap::new())
    }

    /// Content-hash groups having >1 trusted atom that is neither superseded
    /// nor pending removal (sweep U5). Each entry is `(content_hash, ids)`
    /// ordered by `indexed_at`, then id — `ids[0]` is the keeper. Default empty
    /// for stubs.
    async fn duplicate_content_groups(&self) -> Result<Vec<(String, Vec<String>)>> {
        Ok(Vec::new())
    }

    /// Whether this store has ontology tables for sweep maintenance.
    /// Stores without them skip stale-link and orphan-entity pruning.
    fn has_ontology_tables(&self) -> bool {
        true
    }

    /// Delete ontology links/entities whose endpoints no longer exist
    /// (dangling link endpoint, or entity whose `atom_id` atom was deleted).
    /// Returns `(links_removed, entities_removed)`. Default no-op for stubs.
    async fn prune_stale_ontology(&self) -> Result<(u64, u64)> {
        Ok((0, 0))
    }

    /// Atomic auto-merge: upsert survivor, delete loser (fts+vec+row), insert quality_audit
    /// in one `BEGIN IMMEDIATE` transaction.
    async fn apply_auto_merge(
        &self,
        survivor: &KnowledgeAtom,
        loser_id: &str,
        audit_detail: &serde_json::Value,
    ) -> Result<()>;

    /// Delete atoms for a given source (for re-index).
    async fn delete_source(&self, source: &str) -> Result<()>;

    /// Make the new atoms the whole content of `source` in one transaction:
    /// rows not in the set are removed, changed and new atoms are written, and
    /// identical rows are left alone. Readers see the old rows until the
    /// commit, and nothing changes on error. Supersede marks made by removed or
    /// rewritten atoms are dropped and the declared ones applied.
    async fn replace_source(&self, source: &str, replacement: &Replacement<'_>) -> Result<()> {
        let _ = (source, replacement);
        Err(KurultaiError::Store(
            "replace_source is not supported on this store".into(),
        ))
    }

    /// `(embed input hash, embed model)` of each vector of `source` that
    /// records both. Empty means nothing can be reused.
    async fn embedded_inputs(&self, source: &str) -> Result<HashMap<String, (String, String)>> {
        let _ = source;
        Ok(HashMap::new())
    }

    /// `(id, source)` of every trusted atom with this content hash that is
    /// neither superseded nor pending removal, keeper first.
    async fn trusted_by_content_hash(&self, content_hash: &str) -> Result<Vec<(String, String)>> {
        let _ = content_hash;
        Err(KurultaiError::Store(
            "trusted_by_content_hash is not supported on this store".into(),
        ))
    }

    /// Total atom count.
    async fn count(&self) -> Result<u64>;

    /// Count atoms in a trust lane.
    async fn count_by_lane(&self, lane: TrustLane) -> Result<u64>;

    /// Lookup by source + source_id (cite path).
    async fn get_by_source_id(
        &self,
        source: &str,
        source_id: &str,
    ) -> Result<Option<KnowledgeAtom>>;

    /// Markdown neighbor by `rel_path` + `chunk_index` metadata (same source).
    async fn get_by_chunk_meta(
        &self,
        source: &str,
        rel_path: &str,
        chunk_index: u32,
    ) -> Result<Option<KnowledgeAtom>>;

    /// [`Store::get_by_source_id`] within a hub caller's lane (#115). Backends
    /// that can hold several teams' rows override this so the team condition
    /// picks the row; this default only hides an out-of-lane one.
    async fn get_by_source_id_scoped(
        &self,
        source: &str,
        source_id: &str,
        filter: &SearchFilter,
    ) -> Result<Option<KnowledgeAtom>> {
        Ok(self
            .get_by_source_id(source, source_id)
            .await?
            .filter(|atom| filter.admits(atom)))
    }

    /// [`Store::get_by_chunk_meta`] within a hub caller's lane (#115).
    async fn get_by_chunk_meta_scoped(
        &self,
        source: &str,
        rel_path: &str,
        chunk_index: u32,
        filter: &SearchFilter,
    ) -> Result<Option<KnowledgeAtom>> {
        Ok(self
            .get_by_chunk_meta(source, rel_path, chunk_index)
            .await?
            .filter(|atom| filter.admits(atom)))
    }

    /// Resolve every markdown chunk neighbor in one store operation.
    async fn get_chunk_neighbors(
        &self,
        requests: &[ChunkNeighborRequest],
        filter: &SearchFilter,
    ) -> Result<HashMap<(String, ChunkNeighborDirection), KnowledgeAtom>>;

    /// True when atom `id` already has `content_hash` and a stored vector (hash-skip re-embed).
    async fn has_fresh_embedding(
        &self,
        id: &str,
        content_hash: &str,
        input_hash: &str,
    ) -> Result<bool>;

    /// Return up to `limit` atoms ordered newest-first.
    async fn list_atoms(&self, limit: usize, filter: SearchFilter) -> Result<Vec<KnowledgeAtom>>;

    /// Newest-first list until `limit` atoms pass [`SearchFilter::atom_visible`].
    async fn list_atoms_visible(
        &self,
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<KnowledgeAtom>>;

    /// Read-only browse page for the `/ui/db` table view (atoms / derived
    /// shared-tag links): the rows, plus how many match `browse` before
    /// `limit` / `offset`. Default: unsupported — only the SQLite store
    /// implements it today.
    async fn db_page(&self, _browse: &DbBrowse) -> Result<(Vec<serde_json::Value>, u64)> {
        Err(KurultaiError::Unsupported(
            "db browse not supported on this store".into(),
        ))
    }

    /// Distinct atom sources, sorted, ignoring every filter.
    async fn db_sources(&self) -> Result<Vec<String>> {
        Err(KurultaiError::Unsupported(
            "db browse not supported on this store".into(),
        ))
    }

    /// Live chunks of `source`, both trust lanes, without content. `id_range`
    /// keeps only `start <= source_id < end`; `None` returns all of them.
    async fn source_chunks(
        &self,
        _source: &str,
        _id_range: Option<(&str, &str)>,
    ) -> Result<Vec<SourceChunk>> {
        Err(KurultaiError::Unsupported(
            "repo index not supported on this store".into(),
        ))
    }

    /// Return atoms whose `source_id` matches any of the given SQL LIKE patterns.
    async fn find_atoms_by_source_id_patterns(
        &self,
        patterns: &[&str],
    ) -> Result<Vec<KnowledgeAtom>>;

    /// The keeper of this content hash: the first of
    /// [`Store::trusted_by_content_hash`] (exact-dupe gate).
    async fn find_trusted_by_content_hash(&self, content_hash: &str) -> Result<Option<String>>;

    /// Update trust lane + optional quarantine reason.
    async fn set_trust_lane(
        &self,
        id: &str,
        lane: TrustLane,
        quarantine_reason: Option<&str>,
    ) -> Result<()>;

    /// Append a quality_audit row.
    async fn insert_quality_audit(
        &self,
        action: &str,
        atom_id: &str,
        actor: &str,
        detail: &serde_json::Value,
    ) -> Result<()>;

    /// Insert merge candidate if not already pending; returns true when inserted.
    async fn insert_merge_candidate(
        &self,
        atom_a: &str,
        atom_b: &str,
        reason: &str,
    ) -> Result<bool>;

    /// Pending merge_candidates count.
    async fn count_merge_candidates_pending(&self) -> Result<u64>;

    /// Periodic housekeeping: fold the write-ahead log back into the database
    /// without waiting on readers or writers. No-op for stores without one.
    async fn checkpoint_wal(&self) -> Result<()> {
        Ok(())
    }

    /// Quarantine + recently indexed atoms for near-dupe scan. Superseded and
    /// pending-removal rows are left out.
    async fn list_near_dupe_candidates(&self, limit: usize) -> Result<Vec<KnowledgeAtom>>;

    /// Bump `last_accessed_at` (search / cite / UI focus).
    async fn touch_access(&self, id: &str) -> Result<()>;

    /// Count atoms by derived memory tier (hot / warm / cold).
    async fn count_by_tier(&self, policy: TierPolicy) -> Result<(u64, u64, u64)>;

    /// Graph stubs ordered by access freshness; optional tier filter.
    async fn list_graph_nodes(
        &self,
        tier: Option<MemoryTier>,
        limit: usize,
        filter: SearchFilter,
        policy: TierPolicy,
    ) -> Result<Vec<GraphNode>>;

    /// Monotonic epoch bumped by every `knowledge_atoms` content mutation
    /// (upsert / batch / delete / lane change / auto-merge). Ordering-only
    /// writes (`touch_access`) do not bump — prepared graph payloads are
    /// allowed bounded ordering staleness but must reflect add/remove/promote.
    ///
    /// `u64::MAX` (default) means "this store cannot observe mutations" —
    /// callers must always assemble live (e.g. the Postgres hub, where other
    /// processes write behind our back).
    fn atom_epoch(&self) -> u64 {
        u64::MAX
    }

    // ── Ingestion staging ────────────────────────────────────────────────────

    /// Record the start of an ingestion job; returns the new job `id`.
    async fn record_ingestion_start(
        &self,
        batch_id: &str,
        source: &str,
        file_path: &str,
    ) -> Result<i64>;

    /// Mark an ingestion job as completed (success) or failed.
    ///
    /// When `error_message` is `Some`, status is set to `'failed'`;
    /// otherwise status is set to `'completed'` and `atoms_count` is recorded.
    async fn record_ingestion_finish(
        &self,
        job_id: i64,
        atoms_count: Option<i64>,
        error_message: Option<&str>,
    ) -> Result<()>;

    /// Return all ingestion jobs with `status = 'pending'`.
    async fn list_pending_ingestion_jobs(&self) -> Result<Vec<IngestionJob>>;

    /// Typed collections (schema v20): insert or update a collection schema.
    async fn upsert_collection(&self, c: &crate::collections::Collection) -> Result<()> {
        let _ = c;
        Err(KurultaiError::Store(
            "collections are not supported on this store".into(),
        ))
    }

    /// Insert a new collection without replacing an existing schema.
    /// Returns `true` when inserted, `false` when the slug already exists.
    async fn insert_collection(&self, c: &crate::collections::Collection) -> Result<bool> {
        let _ = c;
        Err(KurultaiError::Store(
            "collections are not supported on this store".into(),
        ))
    }

    async fn get_collection(&self, slug: &str) -> Result<Option<crate::collections::Collection>> {
        let _ = slug;
        Err(KurultaiError::Store(
            "collections are not supported on this store".into(),
        ))
    }

    async fn list_collections(&self) -> Result<Vec<crate::collections::Collection>> {
        Err(KurultaiError::Store(
            "collections are not supported on this store".into(),
        ))
    }

    async fn delete_collection(&self, slug: &str) -> Result<()> {
        let _ = slug;
        Err(KurultaiError::Store(
            "collections are not supported on this store".into(),
        ))
    }

    /// All atoms for one exact source (collection rows), newest first, bounded.
    async fn list_atoms_by_source(&self, source: &str, limit: usize) -> Result<Vec<KnowledgeAtom>> {
        let _ = (source, limit);
        Err(KurultaiError::Store(
            "list_atoms_by_source is not supported on this store".into(),
        ))
    }

    /// Root identity recorded for a folder source, as stored.
    async fn scan_root(&self, source: &str) -> Result<Option<String>> {
        let _ = source;
        Err(KurultaiError::Store(
            "scan_root is not supported on this store".into(),
        ))
    }

    /// Record a folder source's root identity unless one is already stored.
    async fn record_scan_root(&self, source: &str, identity: &str) -> Result<()> {
        let _ = (source, identity);
        Err(KurultaiError::Store(
            "record_scan_root is not supported on this store".into(),
        ))
    }

    /// Persisted incremental cursor for a folder source.
    async fn scan_cursor(&self, source: &str) -> Result<Option<String>> {
        let _ = source;
        Err(KurultaiError::Store(
            "scan_cursor is not supported on this store".into(),
        ))
    }

    /// Persist an incremental cursor after a successful index.
    async fn record_scan_cursor(&self, source: &str, cursor: &str) -> Result<()> {
        let _ = (source, cursor);
        Err(KurultaiError::Store(
            "record_scan_cursor is not supported on this store".into(),
        ))
    }

    /// Processor identity (embedders and ontology settings) the cursor was
    /// recorded with. A change forces a full scan so vectors and classes catch up.
    async fn scan_processor_scope(&self, source: &str) -> Result<Option<String>> {
        let _ = source;
        Err(KurultaiError::Store(
            "scan_processor_scope is not supported on this store".into(),
        ))
    }

    /// Persist the processor identity that matches the stored cursor.
    async fn record_scan_processor_scope(&self, source: &str, scope: &str) -> Result<()> {
        let _ = (source, scope);
        Err(KurultaiError::Store(
            "record_scan_processor_scope is not supported on this store".into(),
        ))
    }

    async fn count_atoms_by_source(&self, source: &str) -> Result<usize> {
        let _ = source;
        Err(KurultaiError::Store(
            "count_atoms_by_source is not supported on this store".into(),
        ))
    }

    /// Insert or replace an ontology entity (O1).
    async fn upsert_ontology_entity(&self, e: &OntologyEntity) -> Result<()>;

    async fn get_ontology_entity(&self, id: &str) -> Result<Option<OntologyEntity>>;

    async fn get_ontology_entities(
        &self,
        ids: &[String],
    ) -> Result<HashMap<String, OntologyEntity>> {
        let mut seen = HashSet::new();
        let mut out = HashMap::new();
        for id in ids {
            if !seen.insert(id.as_str()) {
                continue;
            }
            if let Some(entity) = self.get_ontology_entity(id).await? {
                out.insert(entity.id.clone(), entity);
            }
        }
        Ok(out)
    }

    async fn upsert_ontology_entities(&self, entities: &[OntologyEntity]) -> Result<()> {
        for entity in entities {
            self.upsert_ontology_entity(entity).await?;
        }
        Ok(())
    }

    /// Insert entities and links only when absent. Returns actual inserted
    /// entity and link counts.
    async fn apply_ontology_graph_if_absent(
        &self,
        entities: &[OntologyEntity],
        links: &[OntologyLink],
    ) -> Result<(usize, usize)> {
        let mut inserted_entities = 0;
        for entity in entities {
            if self.get_ontology_entity(&entity.id).await?.is_none() {
                self.upsert_ontology_entity(entity).await?;
                inserted_entities += 1;
            }
        }
        let mut inserted_links = 0;
        for link in links {
            if self.insert_ontology_link_if_absent(link).await? {
                inserted_links += 1;
            }
        }
        Ok((inserted_entities, inserted_links))
    }

    async fn list_ontology_entities(&self, limit: usize) -> Result<Vec<OntologyEntity>>;

    /// All entities of a kind (e.g. every `class` row — not subject to the graph cap).
    async fn list_ontology_entities_by_kind(
        &self,
        kind: &str,
        limit: usize,
    ) -> Result<Vec<OntologyEntity>>;

    /// Count approved `instance_of` edges grouped by target class id.
    async fn ontology_instance_of_counts(
        &self,
    ) -> Result<std::collections::BTreeMap<String, usize>>;

    /// Instances linked to `class_id` via approved `instance_of`.
    async fn list_ontology_instances_of_class(
        &self,
        class_id: &str,
        limit: usize,
    ) -> Result<Vec<OntologyEntity>>;

    /// Insert or update a typed ontology link. Duplicate `(from,to,rel)` updates confidence/actor.
    async fn upsert_ontology_link(&self, l: &OntologyLink) -> Result<()>;

    /// Insert a link unless its `(from,to,rel)` triple exists. Returns whether
    /// it was inserted.
    async fn insert_ontology_link_if_absent(&self, l: &OntologyLink) -> Result<bool> {
        let exists = self
            .list_ontology_links(Some(&l.from_id))
            .await?
            .iter()
            .any(|x| x.from_id == l.from_id && x.to_id == l.to_id && x.rel == l.rel);
        if !exists {
            self.upsert_ontology_link(l).await?;
        }
        Ok(!exists)
    }

    /// All links, or those incident on an entity id / atom id.
    async fn list_ontology_links(&self, endpoint: Option<&str>) -> Result<Vec<OntologyLink>>;

    /// Board v2 (#320): delete an entity plus every link touching it so no
    /// dangling edges remain. Missing id is an error — a no-op is not a delete.
    async fn delete_ontology_entity(&self, id: &str) -> Result<()>;

    /// Board v2 (#320): delete a link by id. Missing id is an error.
    async fn delete_ontology_link(&self, id: &str) -> Result<()>;

    /// Per-document auto-classification markers, keyed by document instance id.
    /// Stores without them skip auto-classification.
    async fn ontology_markers(&self) -> Result<HashMap<String, ClassifiedMarker>> {
        Err(KurultaiError::Store(
            "ontology_markers: not supported by this store".into(),
        ))
    }

    /// Insert or replace one auto-classification marker.
    async fn put_ontology_marker(&self, _m: &ClassifiedMarker) -> Result<()> {
        Err(KurultaiError::Store(
            "put_ontology_marker: not supported by this store".into(),
        ))
    }

    /// Forget what the classifier did with a document.
    async fn delete_ontology_marker(&self, _entity_id: &str) -> Result<()> {
        Err(KurultaiError::Store(
            "delete_ontology_marker: not supported by this store".into(),
        ))
    }

    /// Insert a pending proposal only while its proposer has fewer than
    /// `max_pending` waiting and none for the same document. The check and the
    /// insert are one statement. Returns whether it was inserted.
    async fn insert_ontology_proposal_capped(
        &self,
        _p: &OntologyProposal,
        _max_pending: usize,
    ) -> Result<bool> {
        Err(KurultaiError::Store(
            "insert_ontology_proposal_capped: not supported by this store".into(),
        ))
    }

    /// O3: queue an ontology mutation proposal for human review (#118).
    async fn insert_ontology_proposal(&self, p: &OntologyProposal) -> Result<()>;

    /// Fetch a proposal by id.
    async fn get_ontology_proposal(&self, id: &str) -> Result<Option<OntologyProposal>>;

    /// List proposals; `status` filters to `pending`/`approved`/`rejected`.
    async fn list_ontology_proposals(
        &self,
        status: Option<&str>,
        limit: usize,
    ) -> Result<Vec<OntologyProposal>>;

    /// Whether a `pending` proposal (`new_link` or `propose_memory_link`)
    /// would create the link `from_id -rel-> to_id`.
    async fn has_pending_link_proposal(
        &self,
        from_id: &str,
        rel: &str,
        to_id: &str,
    ) -> Result<bool>;

    /// Transition a `pending` proposal to `approved`/`rejected`. Errors when
    /// the proposal is missing or already decided — a no-op is not a decision.
    async fn decide_ontology_proposal(
        &self,
        id: &str,
        status: &str,
        decided_by: &str,
        decided_at: &str,
    ) -> Result<OntologyProposal>;

    // ── Agent identity (multi-agent message board) ────────────────────────────

    /// Stored setting overrides as `(key, value)`.
    async fn settings_list(&self) -> Result<Vec<(String, String)>> {
        Ok(Vec::new())
    }

    /// Persist (`Some`) or remove (`None`) setting overrides, all or nothing.
    async fn settings_apply(&self, changes: &[(String, Option<String>)], by: &str) -> Result<()> {
        let _ = (changes, by);
        Err(KurultaiError::Unsupported(
            "editable settings not supported on this store".into(),
        ))
    }

    /// Atom count and newest index time per source.
    async fn source_stats(&self) -> Result<Vec<SourceStat>> {
        Err(KurultaiError::Unsupported(
            "source stats not supported on this store".into(),
        ))
    }

    /// Every seat key row, live and revoked.
    async fn list_agent_seats(&self) -> Result<Vec<AgentSeatInfo>> {
        Ok(Vec::new())
    }

    async fn oauth_list_clients(&self) -> Result<Vec<OAuthClientInfo>> {
        Ok(Vec::new())
    }

    /// Forget a client and revoke every token it holds. False when unknown.
    async fn oauth_delete_client(&self, client_id: &str) -> Result<bool> {
        let _ = client_id;
        Err(KurultaiError::Unsupported(
            "OAuth not supported on this store".into(),
        ))
    }

    /// Register a new codename, generate and store a key hash, and return `(id, plaintext_key)`.
    /// The caller must persist `plaintext_key` exactly once; it cannot be recovered.
    async fn register_agent(&self, codename: &str) -> Result<(String, String)> {
        let _ = codename;
        Err(KurultaiError::Store(
            "agent identity not implemented for this store".into(),
        ))
    }

    /// Resolve an agent by the SHA-256 hash of its plaintext API key. A store
    /// with no agent registry knows no keys, so the default is `Ok(None)`;
    /// `Err` is reserved for a lookup that failed.
    async fn resolve_agent_by_key_hash(&self, key_hash: &str) -> Result<Option<Agent>> {
        Ok(self
            .resolve_agent_credential_by_key_hash(key_hash)
            .await?
            .map(|c| c.agent))
    }

    /// Seat-aware resolution including provenance visibility grants.
    async fn resolve_agent_credential_by_key_hash(
        &self,
        key_hash: &str,
    ) -> Result<Option<AgentCredential>> {
        let _ = key_hash;
        Ok(None)
    }

    /// List all registered agents (for admin/CLI review).
    async fn list_agents(&self) -> Result<Vec<Agent>> {
        Err(KurultaiError::Store(
            "agent identity not implemented for this store".into(),
        ))
    }

    /// Live credential summary for every registered agent as of `now`.
    async fn agent_access(&self, now: DateTime<Utc>) -> Result<Vec<AgentAccess>> {
        let _ = now;
        Err(KurultaiError::Unsupported(
            "agent access summary not supported on this store".into(),
        ))
    }

    /// Issue (or rotate) an agent token for `codename`, returning the agent row and plaintext token.
    async fn issue_agent_token(&self, codename: &str) -> Result<(Agent, String)> {
        let _ = codename;
        Err(KurultaiError::Store(
            "agent identity not implemented for this store".into(),
        ))
    }

    /// Issue (or rotate) a seat-scoped agent token for `(codename, instance_id)`,
    /// returning the shared agent row and plaintext token. Creates the codename
    /// agent row on first use; never forks `codename` into `codename-2` — the
    /// `instance_id` distinguishes concurrent seats (`agent_seats` table).
    async fn issue_agent_seat_token(
        &self,
        codename: &str,
        instance_id: &str,
        approved_by: &str,
    ) -> Result<(Agent, String)> {
        let _ = (codename, instance_id, approved_by);
        Err(KurultaiError::Store(
            "agent identity not implemented for this store".into(),
        ))
    }

    /// Revoke agent credentials. With `instance_id`, revokes just that seat;
    /// without it, revokes every seat plus the codename's primary key.
    /// Returns the number of credentials revoked.
    async fn revoke_agent(&self, codename: &str, instance_id: Option<&str>) -> Result<u64> {
        let _ = (codename, instance_id);
        Err(KurultaiError::Store(
            "agent identity not implemented for this store".into(),
        ))
    }

    // ── Device authorization (local sign-in for agents) ─────────────────────────

    /// Create a new device flow request and return it. `instance_id` is the
    /// requested seat ("" for the legacy `kurultai login` flow).
    async fn create_device_flow(
        &self,
        codename: &str,
        client_id: &str,
        instance_id: &str,
        expires_in_seconds: u64,
    ) -> Result<DeviceFlow> {
        let _ = (codename, client_id, instance_id, expires_in_seconds);
        Err(KurultaiError::Store(
            "device authorization not implemented for this store".into(),
        ))
    }

    /// Look up a device flow by its secret `device_code`.
    async fn get_device_flow_by_device_code(
        &self,
        device_code: &str,
    ) -> Result<Option<DeviceFlow>> {
        let _ = device_code;
        Err(KurultaiError::Store(
            "device authorization not implemented for this store".into(),
        ))
    }

    /// Look up a device flow by its short `user_code`.
    async fn get_device_flow_by_user_code(&self, user_code: &str) -> Result<Option<DeviceFlow>> {
        let _ = user_code;
        Err(KurultaiError::Store(
            "device authorization not implemented for this store".into(),
        ))
    }

    /// Approve a pending device flow by `user_code`, recording who approved it.
    async fn approve_device_flow(&self, user_code: &str, approved_by: &str) -> Result<()> {
        let _ = (user_code, approved_by);
        Err(KurultaiError::Store(
            "device authorization not implemented for this store".into(),
        ))
    }

    /// Deny a pending device flow by `user_code` (`/connect` deny button).
    async fn deny_device_flow(&self, user_code: &str, denied_by: &str) -> Result<()> {
        let _ = (user_code, denied_by);
        Err(KurultaiError::Store(
            "device authorization not implemented for this store".into(),
        ))
    }

    /// Mark a device flow as exchanged and record the token hash.
    async fn exchange_device_flow(
        &self,
        device_code: &str,
        token_hash: &str,
        agent_id: &str,
    ) -> Result<()> {
        let _ = (device_code, token_hash, agent_id);
        Err(KurultaiError::Store(
            "device authorization not implemented for this store".into(),
        ))
    }

    // ── OAuth (MCP agent sign-in) ─────────────────────────────────────────────

    /// Register a client, or refresh its metadata (keeps `created_at` and `approved_at`).
    async fn oauth_upsert_client(&self, client: &NewOAuthClient, now: DateTime<Utc>) -> Result<()> {
        let _ = (client, now);
        Err(KurultaiError::Store(
            "oauth not implemented for this store".into(),
        ))
    }

    /// Fetch a registered client.
    async fn oauth_get_client(&self, client_id: &str) -> Result<Option<OAuthClient>> {
        let _ = client_id;
        Err(KurultaiError::Store(
            "oauth not implemented for this store".into(),
        ))
    }

    /// Record the first human approval of a client (no-op if already approved).
    async fn oauth_mark_client_approved(&self, client_id: &str, now: DateTime<Utc>) -> Result<()> {
        let _ = (client_id, now);
        Err(KurultaiError::Store(
            "oauth not implemented for this store".into(),
        ))
    }

    /// Count registered clients of `kind` (`cimd` or `dcr`).
    async fn oauth_count_clients(&self, kind: &str) -> Result<u64> {
        let _ = kind;
        Err(KurultaiError::Store(
            "oauth not implemented for this store".into(),
        ))
    }

    /// Delete the oldest unapproved DCR client; false when there is none.
    async fn oauth_evict_oldest_unapproved_dcr(&self) -> Result<bool> {
        Err(KurultaiError::Store(
            "oauth not implemented for this store".into(),
        ))
    }

    /// Seats held under `instance_id` across all codenames, newest first.
    async fn oauth_seats_for_instance(&self, instance_id: &str) -> Result<Vec<OAuthSeat>> {
        let _ = instance_id;
        Err(KurultaiError::Store(
            "oauth not implemented for this store".into(),
        ))
    }

    /// Store a hashed authorization code valid for `AUTH_CODE_TTL`.
    async fn oauth_create_code(&self, code: &NewOAuthCode, now: DateTime<Utc>) -> Result<()> {
        let _ = (code, now);
        Err(KurultaiError::Store(
            "oauth not implemented for this store".into(),
        ))
    }

    /// Single-use take: deletes the code and returns it only if it had not expired.
    async fn oauth_take_code(
        &self,
        code_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<OAuthCode>> {
        let _ = (code_hash, now);
        Err(KurultaiError::Store(
            "oauth not implemented for this store".into(),
        ))
    }

    /// Insert the first token row of a new family and return the family id.
    async fn oauth_issue_tokens(
        &self,
        tokens: &NewOAuthTokens,
        now: DateTime<Utc>,
    ) -> Result<String> {
        let _ = (tokens, now);
        Err(KurultaiError::Store(
            "oauth not implemented for this store".into(),
        ))
    }

    /// Rotate a refresh token (grace window, reuse detection and idle expiry apply).
    async fn oauth_rotate_refresh(
        &self,
        refresh_hash: &str,
        client_id: &str,
        new_access_hash: &str,
        new_refresh_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<RefreshOutcome> {
        let _ = (
            refresh_hash,
            client_id,
            new_access_hash,
            new_refresh_hash,
            now,
        );
        Err(KurultaiError::Store(
            "oauth not implemented for this store".into(),
        ))
    }

    /// Resolve an access-token hash to its seat identity; `None` if revoked, expired or the seat is revoked.
    async fn resolve_oauth_access(
        &self,
        access_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<OAuthAccessGrant>> {
        // A store without OAuth has issued no grants.
        let _ = (access_hash, now);
        Ok(None)
    }

    /// Delete expired codes, stale unapproved DCR clients, expired unapproved
    /// CIMD clients and idle expired token rows. Returns rows deleted.
    async fn oauth_prune(&self, now: DateTime<Utc>) -> Result<u64> {
        let _ = now;
        Err(KurultaiError::Store(
            "oauth not implemented for this store".into(),
        ))
    }

    // ── Message board (multi-agent `hey.md`) ──────────────────────────────────

    /// Create a named thread. `parent_thread_id` may be `None` for a top-level board.
    async fn create_thread(
        &self,
        name: &str,
        parent_thread_id: Option<&str>,
        turn_cap: Option<u32>,
    ) -> Result<Thread> {
        let _ = (name, parent_thread_id, turn_cap);
        Err(KurultaiError::Store(
            "message board not implemented for this store".into(),
        ))
    }

    /// Look up a thread by its id.
    async fn get_thread(&self, id: &str) -> Result<Option<Thread>> {
        let _ = id;
        Err(KurultaiError::Store(
            "message board not implemented for this store".into(),
        ))
    }

    /// Look up a thread by its human-readable name (e.g. `hey.md`).
    async fn get_thread_by_name(&self, name: &str) -> Result<Option<Thread>> {
        let _ = name;
        Err(KurultaiError::Store(
            "message board not implemented for this store".into(),
        ))
    }

    /// List threads, newest first.
    async fn list_threads(&self, limit: usize) -> Result<Vec<Thread>> {
        let _ = limit;
        Err(KurultaiError::Store(
            "message board not implemented for this store".into(),
        ))
    }

    /// Post a message (or reply) to a thread, enforcing the turn cap.
    async fn post_message(&self, input: &PostMessageInput) -> Result<Message> {
        let _ = input;
        Err(KurultaiError::Store(
            "message board not implemented for this store".into(),
        ))
    }

    /// Add a lightweight reaction to an existing message. Reactions do not consume turns.
    async fn add_reaction(&self, input: &AddReactionInput) -> Result<Message> {
        let _ = input;
        Err(KurultaiError::Store(
            "message board not implemented for this store".into(),
        ))
    }

    /// List messages in a thread, newest first.
    async fn list_messages(&self, thread_id: &str, limit: usize) -> Result<Vec<Message>> {
        let _ = (thread_id, limit);
        Err(KurultaiError::Store(
            "message board not implemented for this store".into(),
        ))
    }

    /// Fetch a single message by id.
    async fn get_message(&self, id: &str) -> Result<Option<Message>> {
        let _ = id;
        Err(KurultaiError::Store(
            "message board not implemented for this store".into(),
        ))
    }

    /// Update a message's content in place. Does not consume turns and does
    /// not touch reactions or children.
    async fn update_message_content(&self, id: &str, content: &str) -> Result<Message> {
        let _ = (id, content);
        Err(KurultaiError::Store(
            "message board not implemented for this store".into(),
        ))
    }

    /// Delete a message and its reactions. Returns true when a row was removed.
    async fn delete_message(&self, id: &str) -> Result<bool> {
        let _ = id;
        Err(KurultaiError::Store(
            "message board not implemented for this store".into(),
        ))
    }
}

/// SQLite + sqlite-vec storage implementation (#1).
/// Open the default store from a loaded config (convenience helper for CLI commands).
pub async fn open_store(config: &crate::types::Config) -> Result<Arc<dyn Store>> {
    let path = crate::config::expand_path(&config.storage_path)?;
    Ok(Arc::new(SqliteVecStore::open(path, config.embed_dim)?) as Arc<dyn Store>)
}

/// Open SQLite read-only for `provenance scope-audit` (no migrations, no writes).
pub async fn open_store_read_only(config: &crate::types::Config) -> Result<Arc<dyn Store>> {
    let path = crate::config::expand_path(&config.storage_path)?;
    Ok(Arc::new(SqliteVecStore::open_read_only(path, config.embed_dim)?) as Arc<dyn Store>)
}

/// Shared-tier hub store. Never selected by [`open_store`] (solo stays SQLite).
///
/// Requires `--features postgres` **and** `KURULTAI_FEATURE_HUB=1`.
pub fn database_url_from_env() -> Option<String> {
    for key in ["KURULTAI_DATABASE_URL", "DATABASE_URL"] {
        if let Ok(v) = std::env::var(key) {
            let t = v.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    None
}

pub async fn open_hub_store(database_url: &str, embed_dim: usize) -> Result<Arc<dyn Store>> {
    if !crate::features::enabled("hub") {
        return Err(KurultaiError::Store(
            "hub store requires KURULTAI_FEATURE_HUB=1 (v0.5.0 flag, default off)".into(),
        ));
    }
    #[cfg(not(feature = "postgres"))]
    {
        let _ = (database_url, embed_dim);
        Err(KurultaiError::Store(
            "hub store requires `cargo build --features postgres`".into(),
        ))
    }
    #[cfg(feature = "postgres")]
    {
        Ok(
            Arc::new(postgres::PostgresStore::connect(database_url, embed_dim).await?)
                as Arc<dyn Store>,
        )
    }
}

/// How long a connection waits on a lock held by another process before
/// returning `SQLITE_BUSY`. Sized for many concurrent MCP stdio processes on
/// one box sharing a single `store.db`.
pub const BUSY_TIMEOUT_MS: u32 = 5_000;

/// Env override for [`BUSY_TIMEOUT_MS`], in milliseconds.
pub const BUSY_TIMEOUT_ENV: &str = "KURULTAI_SQLITE_BUSY_TIMEOUT_MS";

fn busy_timeout_ms() -> u32 {
    std::env::var(BUSY_TIMEOUT_ENV)
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .unwrap_or(BUSY_TIMEOUT_MS)
}

/// Size the WAL file is truncated back to once it has been checkpointed and
/// restarted. Sustained reads can still grow it past this while they last.
const WAL_SIZE_LIMIT_BYTES: i64 = 64 * 1024 * 1024;

/// Put a freshly opened connection into a state safe for concurrent
/// multi-process access.
///
/// Kurultai's shared deployment shape is N independent OS processes (one
/// `kurultai mcp` per agent session, plus `kurultai index` runs) each opening
/// the same `store.db`. The in-process `Mutex<Connection>` does nothing across
/// process boundaries, so the database itself has to be configured for it:
///
/// * `journal_mode = WAL` — readers no longer block on the writer. Under the
///   default `DELETE` journal a single writer takes an exclusive lock over the
///   whole file, so every concurrent `search` fails for the duration of an
///   index run. WAL is persisted in the database header, so this only has to
///   take effect once, but setting it on every open is cheap and correct.
/// * `busy_timeout` — per-connection, must be set every open. Without it the
///   losing process gets `SQLITE_BUSY` immediately instead of waiting.
/// * `synchronous = NORMAL` — per-connection, the standard companion to WAL.
///
/// `journal_mode` is a *query* pragma: `execute_batch` silently swallows a
/// failed switch, so the result is read back and verified. A failure to reach
/// WAL is a warning, not an error — a store on a filesystem that cannot do WAL
/// (e.g. a network mount) should still open for single-process use.
fn configure_multiprocess(conn: &Connection, path: &std::path::Path) -> Result<()> {
    let timeout = busy_timeout_ms();

    // busy_timeout first, so the journal_mode switch below can itself wait on
    // another process that currently holds the lock.
    conn.pragma_update(None, "busy_timeout", timeout)
        .map_err(|e| KurultaiError::Store(format!("set busy_timeout: {e}")))?;

    let mode: String = conn
        .pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))
        .map_err(|e| KurultaiError::Store(format!("set journal_mode=WAL: {e}")))?;

    if !mode.eq_ignore_ascii_case("wal") {
        tracing::warn!(
            path = %path.display(),
            journal_mode = %mode,
            "sqlite did not switch to WAL — concurrent readers will block on writes"
        );
    }

    conn.pragma_update(None, "synchronous", "NORMAL")
        .map_err(|e| KurultaiError::Store(format!("set synchronous=NORMAL: {e}")))?;

    conn.pragma_update(None, "journal_size_limit", WAL_SIZE_LIMIT_BYTES)
        .map_err(|e| KurultaiError::Store(format!("set journal_size_limit: {e}")))?;

    tracing::debug!(
        path = %path.display(),
        journal_mode = %mode,
        busy_timeout_ms = timeout,
        "sqlite configured for multi-process access"
    );
    Ok(())
}

/// Sidecar files SQLite creates alongside `store.db` in WAL mode.
///
/// These must be removed whenever `store.db` is replaced wholesale by a file
/// copy, or SQLite will apply the old WAL over the new database.
pub fn wal_sidecar_paths(db: &std::path::Path) -> [PathBuf; 2] {
    let name = db.file_name().unwrap_or_default().to_os_string();
    let mut wal = name.clone();
    wal.push("-wal");
    let mut shm = name;
    shm.push("-shm");
    let parent = db.parent().unwrap_or_else(|| std::path::Path::new("."));
    [parent.join(wal), parent.join(shm)]
}

/// Remove stale `-wal` / `-shm` sidecars next to `db`. Missing files are fine.
pub fn remove_wal_sidecars(db: &std::path::Path) -> Result<()> {
    for side in wal_sidecar_paths(db) {
        match std::fs::remove_file(&side) {
            Ok(()) => tracing::debug!(path = %side.display(), "removed stale sqlite sidecar"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(KurultaiError::Store(format!(
                    "remove {}: {e}",
                    side.display()
                )))
            }
        }
    }
    Ok(())
}

/// Upper bound on read-only connections per store.
const MAX_READ_CONNS: usize = 8;

/// How a SQLite store supplies read connections. Short-lived CLI and MCP
/// commands share the writer; the long-lived HTTP server opts into a lazy pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReaderPoolMode {
    /// No reader connections. Reads share the writer connection.
    #[default]
    WriterOnly,
    /// Fixed slots that open a query-only connection only when a read needs one.
    Lazy,
}

/// Allocate empty lazy-pool slots. Only WAL lets readers run while the writer
/// holds the database, so any other journal mode gets no slots.
fn lazy_reader_slots(writer: &Connection) -> Result<Vec<Mutex<Option<Connection>>>> {
    let mode: String = writer
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .map_err(|e| KurultaiError::Store(format!("read pragma journal_mode: {e}")))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Ok(Vec::new());
    }
    let n = std::thread::available_parallelism()
        .map_or(2, std::num::NonZeroUsize::get)
        .clamp(2, MAX_READ_CONNS);
    Ok((0..n).map(|_| Mutex::new(None)).collect())
}

fn reader_pool(writer: &Connection, mode: ReaderPoolMode) -> Vec<Mutex<Option<Connection>>> {
    match mode {
        ReaderPoolMode::WriterOnly => Vec::new(),
        ReaderPoolMode::Lazy => lazy_reader_slots(writer).unwrap_or_else(|err| {
            tracing::warn!(error = %err, "no read connections; reads will wait on the writer");
            Vec::new()
        }),
    }
}

fn open_lazy_reader(path: &std::path::Path) -> Result<Connection> {
    let conn = Connection::open(path).map_err(|e| {
        KurultaiError::Store(format!("failed to open reader {}: {e}", path.display()))
    })?;
    conn.pragma_update(None, "busy_timeout", busy_timeout_ms())
        .map_err(|e| KurultaiError::Store(format!("set reader busy_timeout: {e}")))?;
    conn.pragma_update(None, "query_only", "ON")
        .map_err(|e| KurultaiError::Store(format!("set reader query_only: {e}")))?;
    Ok(conn)
}

/// A read connection guard: either a writer fallback or a lazily opened reader.
enum ReadGuard<'a> {
    Writer(std::sync::MutexGuard<'a, Connection>),
    Reader(std::sync::MutexGuard<'a, Option<Connection>>),
}

impl Deref for ReadGuard<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        match self {
            ReadGuard::Writer(conn) => conn,
            ReadGuard::Reader(slot) => slot.as_ref().expect("lazy reader slot populated"),
        }
    }
}

/// Rowids that have a vector. Reads no vector data, which vec0 makes costly.
fn vector_rowids(conn: &Connection) -> rusqlite::Result<std::collections::HashSet<i64>> {
    conn.prepare_cached("SELECT rowid FROM atoms_vec")?
        .query_map([], |r| r.get(0))?
        .collect()
}

/// What a full index hands to [`Store::replace_source`].
pub struct Replacement<'a> {
    pub atoms: &'a [KnowledgeAtom],
    /// When the source was scanned. Rows indexed later were written by someone
    /// else and are neither removed nor overwritten.
    pub scan_started: DateTime<Utc>,
    /// `(target, by)` supersede marks the new atoms declare.
    pub supersedes: &'a [(String, String)],
    /// `None` removes every row that is not in the set.
    pub retain: Option<Retention<'a>>,
}

/// Which absent rows a reconciling replacement touches.
#[derive(Debug, Clone, Copy)]
pub struct Retention<'a> {
    /// The only rows that may be deleted.
    pub removable: &'a HashSet<String>,
    /// Kept rows whose file is gone. Marks they made are dropped, as if they
    /// had been removed; marks on them stay.
    pub absent: &'a HashSet<String>,
}

/// One stored row of a source, as a reconcile needs it.
#[derive(Debug, Clone)]
pub struct SourceRow {
    pub id: String,
    pub rel_path: Option<String>,
    pub indexed_at: DateTime<Utc>,
    /// Put back from the archive, and not read from its file since.
    pub restored: bool,
}

/// Metadata key `restore_archived` leaves on a row. Reading the file again
/// rewrites the metadata without it.
const RESTORED_KEY: &str = "reconcile_restored";

/// A row in the archive.
#[derive(Debug, Clone)]
pub struct ArchivedAtom {
    pub id: String,
    pub source: String,
    pub archived_at: String,
    pub title: String,
    pub rel_path: Option<String>,
}

/// A pending row old enough and confirmed often enough to purge.
#[derive(Debug, Clone)]
pub struct DueRemoval {
    pub id: String,
    pub content_hash: String,
}

/// Complete scans that must miss a row before it is purged.
pub const PURGE_MIN_SCANS: i64 = 2;
/// Time a row must have been missing before it is purged.
pub const PURGE_MIN_AGE_HOURS: i64 = 24;
/// How long a purged row can still be restored.
pub const ARCHIVE_KEEP_DAYS: i64 = 30;

/// Quarantine reasons of a copy held back only because another has its text.
const DUPLICATE_QUARANTINED: &str = "trust_lane = 'quarantine' AND superseded_at IS NULL \
     AND (quarantine_reason LIKE 'exact_duplicate:%' \
          OR quarantine_reason LIKE 'pending_duplicate:%') \
     AND NOT EXISTS (SELECT 1 FROM atom_pending_removal p WHERE p.atom_id = knowledge_atoms.id)";

/// `meta` key of a source's last reconcile report.
fn reconcile_status_key(source: &str) -> String {
    format!("reconcile:{source}")
}

/// `meta` key of the paths apply mode is holding on to.
fn reconcile_kept_key(source: &str) -> String {
    format!("reconcile_kept:{source}")
}

/// Lane a restored row takes, given the one it was archived with and whether
/// another live row holds its content.
fn restored_lane<'a>(
    reason: Option<&'a str>,
    lane: &'a str,
    holder: Option<&str>,
) -> (String, Option<String>) {
    match holder {
        Some(holder) if lane == "trusted" => (
            "quarantine".into(),
            Some(format!("exact_duplicate:{holder}")),
        ),
        None if reason.is_some_and(|r| r.starts_with("pending_duplicate:")) => {
            ("trusted".into(), None)
        }
        _ => (lane.into(), reason.map(str::to_string)),
    }
}

/// What [`Store::gate_standing`] reports about a stored atom.
#[derive(Debug, Clone, Default)]
pub struct GateStanding {
    pub superseded: bool,
    /// Rewritten content does not keep the row's age.
    pub content_hash: String,
    pub trusted_since: Option<String>,
}

const GATE_STANDING_COLUMNS: &str = "id, superseded_at IS NOT NULL,
     CASE WHEN trust_lane = 'trusted' THEN indexed_at END, content_hash";

/// Rows of `knowledge_atoms` that may hold a content hash against other copies.
const TRUSTED_HOLDER: &str = "trust_lane = 'trusted' AND superseded_at IS NULL \
     AND NOT EXISTS (SELECT 1 FROM atom_pending_removal p WHERE p.atom_id = knowledge_atoms.id)";

/// The atoms a `replace_source` writes: all from `source`, one per id (the
/// last wins, as repeated upserts would).
fn replacement_set<'a>(source: &str, atoms: &'a [KnowledgeAtom]) -> Result<Vec<&'a KnowledgeAtom>> {
    if let Some(atom) = atoms.iter().find(|a| a.source != source) {
        return Err(KurultaiError::Store(format!(
            "replace_source {source}: atom {} belongs to {}",
            atom.id, atom.source
        )));
    }
    Ok(last_per_id(atoms))
}

/// Most values bound in one `IN` list.
const IN_CHUNK: usize = 500;

fn ontology_attributes_json(attributes: &serde_json::Value) -> String {
    match attributes {
        serde_json::Value::Object(_) => attributes.to_string(),
        _ => "{}".into(),
    }
}

const UPSERT_ONTOLOGY_ENTITY_SQL: &str = r#"
    INSERT INTO ontology_entities (id, kind, name, atom_id, attributes_json)
    VALUES (?1, ?2, ?3, ?4, ?5)
    ON CONFLICT(id) DO UPDATE SET
        kind = excluded.kind,
        name = excluded.name,
        atom_id = excluded.atom_id,
        attributes_json = excluded.attributes_json
"#;

const INSERT_ONTOLOGY_ENTITY_IF_ABSENT_SQL: &str = r#"
    INSERT INTO ontology_entities (id, kind, name, atom_id, attributes_json)
    VALUES (?1, ?2, ?3, ?4, ?5)
    ON CONFLICT DO NOTHING
"#;

const INSERT_ONTOLOGY_LINK_IF_ABSENT_SQL: &str =
    "INSERT INTO ontology_links (id, from_id, to_id, rel, confidence, status, actor)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT DO NOTHING";

/// The part of a row that decides a duplicate demotion or its undoing.
struct LaneRow {
    id: String,
    lane: TrustLane,
    reason: Option<String>,
    content_hash: String,
    /// Superseded or pending rows hold no content hash against other copies.
    holds_when_trusted: bool,
}

/// `(id, reason)` for each row to quarantine. `holders` lists, per content
/// hash, the trusted holders oldest first.
fn demotions(
    rows: &[LaneRow],
    holders: &HashMap<String, Vec<String>>,
    absent: &HashSet<String>,
) -> Vec<(String, String)> {
    rows.iter()
        .filter(|row| row.lane == TrustLane::Trusted)
        .filter_map(|row| {
            let holder = holders
                .get(&row.content_hash)?
                .iter()
                .find(|holder| **holder != row.id && !absent.contains(*holder))?;
            Some((row.id.clone(), format!("pending_duplicate:{holder}")))
        })
        .collect()
}

/// The ids to trust again, taken in `ids` order so that of two copies only the
/// first is restored once it holds their text.
fn restorations(
    ids: &[String],
    rows: &[LaneRow],
    holders: &HashMap<String, Vec<String>>,
) -> Vec<String> {
    let rows: HashMap<&str, &LaneRow> = rows.iter().map(|r| (r.id.as_str(), r)).collect();
    let mut held: HashSet<&str> = holders.keys().map(String::as_str).collect();
    let mut restored = HashSet::new();
    let mut out = Vec::new();
    for id in ids {
        let Some(row) = rows.get(id.as_str()) else {
            continue;
        };
        let demoted = row
            .reason
            .as_deref()
            .is_some_and(|r| r.starts_with("pending_duplicate:"));
        if !demoted || restored.contains(id) || held.contains(row.content_hash.as_str()) {
            continue;
        }
        if row.holds_when_trusted {
            held.insert(row.content_hash.as_str());
        }
        restored.insert(id);
        out.push(id.clone());
    }
    out
}

/// Whether an upsert that brings no vector would also leave the stored one,
/// which `made_from` another embed input it would not.
fn upsert_keeps_vector(atom: &KnowledgeAtom, made_from: Option<&str>) -> bool {
    atom.embedding.is_some()
        || made_from.is_none_or(|was| was == sha256_hex(&crate::embed::embed_input(atom)))
}

/// One atom per id, the last winning, as repeated upserts would.
fn last_per_id(atoms: &[KnowledgeAtom]) -> Vec<&KnowledgeAtom> {
    let mut seen = HashSet::new();
    let mut out: Vec<&KnowledgeAtom> = atoms
        .iter()
        .rev()
        .filter(|a| seen.insert(a.id.as_str()))
        .collect();
    out.reverse();
    out
}

/// Largest per-component difference still read as the same embedding. An
/// embedder may jitter in the last digits; a different model differs by far more.
const SAME_VECTOR_TOLERANCE: f32 = 1e-4;

/// Whether writing `atom` over `stored` (and its vector) would change nothing
/// that a replacement is meant to change. `indexed_at`, `last_accessed_at` and
/// provenance are kept for unchanged content, so they do not count.
fn replacement_is_noop(
    atom: &KnowledgeAtom,
    stored: &KnowledgeAtom,
    stored_vector: Option<&[f32]>,
    stored_provenance: (Option<&str>, Option<&str>),
) -> bool {
    let same_row = atom.source == stored.source
        && atom.source_id == stored.source_id
        && atom.title == stored.title
        && atom.summary == stored.summary
        && atom.content == stored.content
        && atom.question == stored.question
        && atom.resolution == stored.resolution
        && atom.tags == stored.tags
        && atom.metadata == stored.metadata
        && atom.trust_lane == stored.trust_lane
        && atom.quarantine_reason == stored.quarantine_reason
        && atom.visibility == stored.visibility
        && atom.corpus_tier == stored.corpus_tier
        && atom.visibility_labels == stored.visibility_labels
        // Stored labels survive an empty incoming list.
        && atom.soft_labels.is_empty();
    if !same_row {
        return false;
    }
    if atom.trust_lane == TrustLane::Quarantine {
        return stored_vector.is_none();
    }
    match (&atom.embedding, stored_vector) {
        (None, _) => true,
        (Some(new), None) => embedding_norm(new) < MIN_EMBEDDING_NORM,
        // A new vector is also written when the row does not yet say what made it.
        (Some(new), Some(old)) => {
            let input_hash = sha256_hex(&crate::embed::embed_input(atom));
            stored_provenance == (Some(input_hash.as_str()), atom.embed_model.as_deref())
                && same_vector(Some(new), old)
        }
    }
}

fn same_vector(new: Option<&[f32]>, old: &[f32]) -> bool {
    new.is_some_and(|new| {
        new.len() == old.len()
            && new
                .iter()
                .zip(old)
                .all(|(a, b)| (a - b).abs() <= SAME_VECTOR_TOLERANCE)
    })
}

/// Chunk lookup prefix shared by single-row and batched neighbor lookups.
/// The `json_extract` expressions must stay textually equal to
/// `idx_atoms_chunk` (see `migrations::ensure_chunk_index`) or SQLite scans
/// every atom of the source.
fn chunk_lookup_prefix() -> &'static str {
    "source = ?1
     AND json_extract(metadata_json, '$.rel_path') = ?2
     AND CAST(json_extract(metadata_json, '$.chunk_index') AS INTEGER)"
}

fn chunk_meta_sql() -> String {
    format!(
        "SELECT {} FROM knowledge_atoms
         WHERE {} = ?3
           AND {}
         LIMIT 1",
        ATOM_COLUMNS,
        chunk_lookup_prefix(),
        sqlite_team_lane_sql(4)
    )
}

fn chunk_neighbors_sql(chunk_len: usize) -> String {
    let placeholders = (0..chunk_len)
        .map(|i| format!("?{}", i + 3))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "SELECT {}, CAST(json_extract(metadata_json, '$.chunk_index') AS INTEGER)
           AS matched_chunk_index FROM knowledge_atoms
         WHERE {} IN ({placeholders})
           AND {}",
        ATOM_COLUMNS,
        chunk_lookup_prefix(),
        sqlite_team_lane_sql(chunk_len + 3)
    )
}

pub struct SqliteVecStore {
    /// The only connection that writes.
    conn: Mutex<Connection>,
    /// Lazy read slots; absent until an explicit pool is enabled.
    readers: OnceLock<Vec<Mutex<Option<Connection>>>>,
    next_reader: std::sync::atomic::AtomicUsize,
    reader_open_warned: std::sync::atomic::AtomicBool,
    path: PathBuf,
    embed_dim: usize,
    atom_epoch: std::sync::atomic::AtomicU64,
    /// Access times not yet written because another writer held the lock.
    pending_touches: Mutex<std::collections::HashMap<String, String>>,
    #[cfg(test)]
    neighbor_batch_calls: std::sync::atomic::AtomicUsize,
}

/// Most access times held back while the store is busy.
const MAX_PENDING_TOUCHES: usize = 10_000;

impl SqliteVecStore {
    /// Open (or create) the database, run migrations, register sqlite-vec, create `atoms_vec`.
    pub fn open(path: PathBuf, embed_dim: usize) -> Result<Self> {
        Self::open_with_reader_pool(path, embed_dim, ReaderPoolMode::WriterOnly)
    }

    /// Open with an explicit reader-pool mode. Default is writer-only; serve
    /// opts into a lazy pool that opens readers on demand.
    pub fn open_with_reader_pool(
        path: PathBuf,
        embed_dim: usize,
        reader_pool_mode: ReaderPoolMode,
    ) -> Result<Self> {
        register_sqlite_vec();

        let conn = Connection::open(&path)
            .map_err(|e| KurultaiError::Store(format!("failed to open {}: {e}", path.display())))?;

        conn.execute_batch("PRAGMA foreign_keys = ON;")
            .map_err(|e| KurultaiError::Store(format!("enable foreign_keys: {e}")))?;

        configure_multiprocess(&conn, &path)?;
        // Room for every statement an upsert or a source replacement repeats.
        conn.set_prepared_statement_cache_capacity(64);

        migrations::migrate(&conn)?;
        migrations::ensure_vec_table(&conn, embed_dim)?;
        // Speed only: a row the index cannot parse must not stop the store opening.
        if let Err(err) = migrations::ensure_chunk_index(&conn) {
            tracing::warn!(error = %err, "chunk index not created; search will be slow");
        }
        let store = Self {
            conn: Mutex::new(conn),
            readers: OnceLock::new(),
            next_reader: std::sync::atomic::AtomicUsize::new(0),
            reader_open_warned: std::sync::atomic::AtomicBool::new(false),
            path,
            embed_dim,
            atom_epoch: std::sync::atomic::AtomicU64::new(0),
            pending_touches: Mutex::default(),
            #[cfg(test)]
            neighbor_batch_calls: std::sync::atomic::AtomicUsize::new(0),
        };
        if reader_pool_mode == ReaderPoolMode::Lazy {
            store.enable_lazy_reader_pool();
        }
        tracing::debug!(
            path = %store.path.display(),
            embed_dim = store.embed_dim,
            lazy_readers = store.reader_slots().len(),
            "sqlite store opened"
        );
        Ok(store)
    }

    /// Read-only open for audits: rejects missing files, skips migrations and vec setup.
    pub fn open_read_only(path: PathBuf, embed_dim: usize) -> Result<Self> {
        use rusqlite::OpenFlags;
        register_sqlite_vec();
        if !path.exists() {
            return Err(KurultaiError::Store(format!(
                "store path does not exist (use a file copy): {}",
                path.display()
            )));
        }
        let conn = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| {
            KurultaiError::Store(format!("failed to open {} read-only: {e}", path.display()))
        })?;
        let applied = migrations::current_applied_version(&conn);
        const MIN_AUDIT: i32 = 18;
        if applied < MIN_AUDIT {
            return Err(KurultaiError::Store(format!(
                "store schema v{applied} lacks provenance_json (need v{MIN_AUDIT}+); migrate a writable copy first"
            )));
        }
        tracing::debug!(
            path = %path.display(),
            embed_dim,
            schema = applied,
            "sqlite store opened read-only for audit"
        );
        Ok(Self {
            conn: Mutex::new(conn),
            readers: OnceLock::new(),
            next_reader: std::sync::atomic::AtomicUsize::new(0),
            reader_open_warned: std::sync::atomic::AtomicBool::new(false),
            path,
            embed_dim,
            atom_epoch: std::sync::atomic::AtomicU64::new(0),
            pending_touches: Mutex::default(),
            #[cfg(test)]
            neighbor_batch_calls: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    /// Bump the atom-content epoch — invalidates prepared `/api/graph`
    /// payloads served by the HTTP layer. Ordering-only writes
    /// (`touch_access`) intentionally do not bump.
    fn bump_atom_epoch(&self) {
        self.atom_epoch
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Read an integer pragma off this connection (e.g. `busy_timeout`).
    ///
    /// Exposed so deployment/acceptance checks can assert on the connection
    /// state set up by [`configure_multiprocess`] rather than trusting it.
    pub fn pragma_i64(&self, name: &str) -> Result<i64> {
        let conn = self.lock()?;
        conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
            .map_err(|e| KurultaiError::Store(format!("read pragma {name}: {e}")))
    }

    /// The journal mode this database is actually in — `"wal"` when
    /// multi-process access is safe.
    pub fn journal_mode(&self) -> Result<String> {
        let conn = self.lock()?;
        conn.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))
            .map_err(|e| KurultaiError::Store(format!("read pragma journal_mode: {e}")))
    }

    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    pub fn embed_dim(&self) -> usize {
        self.embed_dim
    }

    /// Fetch one atom by id (tests + cite path).
    pub fn get_by_id(&self, id: &str) -> Result<Option<KnowledgeAtom>> {
        let conn = self.read()?;
        load_atom_by_id(&conn, id)
    }

    /// Read-only browse page for the `/ui/db` table view: rows plus the total
    /// matching `browse`, ignoring `limit` / `offset`. `table` selects a fixed
    /// whitelist — SELECT only, sortable columns whitelisted, `q` always
    /// parameterized, `limit` capped at 500. Unknown tables error.
    // Each statement reads its own snapshot: a concurrent write can land between them.
    pub fn db_page_sync(&self, browse: &DbBrowse) -> Result<(Vec<serde_json::Value>, u64)> {
        let conn = self.read()?;
        let limit = browse.limit.clamp(1, 500);
        match browse.table.as_str() {
            "atoms" => {
                const SORTABLE: &[&str] = &[
                    "id",
                    "source",
                    "title",
                    "trust_lane",
                    "corpus_tier",
                    "indexed_at",
                    "last_accessed_at",
                ];
                let sort = if SORTABLE.contains(&browse.sort.as_str()) {
                    browse.sort.as_str()
                } else {
                    "indexed_at"
                };
                let dir = if browse.desc { "DESC" } else { "ASC" };
                let (where_sql, binds) = db_atom_where(browse);
                let tier = db_memory_tier(browse);
                // A memory-tier filter is applied after classification, so it
                // pages and counts in Rust rather than in SQL.
                let mut page_binds = binds.clone();
                let page_sql = if tier.is_some() {
                    ""
                } else {
                    page_binds.push((limit as i64).into());
                    page_binds.push((browse.offset as i64).into());
                    "LIMIT ? OFFSET ?"
                };
                let sql = format!(
                    "SELECT id, source, title, tags_json, trust_lane, corpus_tier, \
                     indexed_at, last_accessed_at, quarantine_reason \
                     FROM knowledge_atoms {where_sql} ORDER BY {sort} {dir}, id {page_sql}"
                );
                let err = |e: rusqlite::Error| KurultaiError::Store(format!("db_rows atoms: {e}"));
                let now = Utc::now();
                let mut stmt = conn.prepare(&sql).map_err(err)?;
                let mut rows = stmt
                    .query(rusqlite::params_from_iter(page_binds.iter()))
                    .map_err(err)?;
                let mut out = Vec::new();
                let mut matched = 0u64;
                while let Some(row) = rows.next().map_err(err)? {
                    let memory_tier = row_memory_tier(row, now, &browse.policy).map_err(err)?;
                    if let Some(wanted) = tier {
                        if wanted != memory_tier {
                            continue;
                        }
                        matched += 1;
                        if matched <= browse.offset as u64 || out.len() >= limit {
                            continue;
                        }
                    }
                    out.push(serde_json::json!({
                        "id": row.get::<_, String>("id").map_err(err)?,
                        "source": row.get::<_, String>("source").map_err(err)?,
                        "title": row.get::<_, String>("title").map_err(err)?,
                        "tags_json": row.get::<_, String>("tags_json").map_err(err)?,
                        "trust_lane": row.get::<_, String>("trust_lane").map_err(err)?,
                        "corpus_tier": row.get::<_, Option<String>>("corpus_tier").map_err(err)?,
                        "memory_tier": memory_tier.as_str(),
                        "indexed_at": row.get::<_, String>("indexed_at").map_err(err)?,
                        "last_accessed_at": row
                            .get::<_, Option<String>>("last_accessed_at")
                            .map_err(err)?,
                        "quarantine_reason": row
                            .get::<_, Option<String>>("quarantine_reason")
                            .map_err(err)?,
                    }));
                }
                if tier.is_none() {
                    let n: i64 = conn
                        .query_row(
                            &format!("SELECT COUNT(*) FROM knowledge_atoms {where_sql}"),
                            rusqlite::params_from_iter(binds.iter()),
                            |r| r.get(0),
                        )
                        .map_err(|e| KurultaiError::Store(format!("db_count atoms: {e}")))?;
                    matched = n.max(0) as u64;
                }
                Ok((out, matched))
            }
            "links" => {
                let links = db_link_rows(&conn, browse)?;
                let total = links.len() as u64;
                let page = links.into_iter().skip(browse.offset).take(limit).collect();
                Ok((page, total))
            }
            table => Err(unknown_db_table(table)),
        }
    }

    /// Distinct atom sources, sorted.
    pub fn db_sources_sync(&self) -> Result<Vec<String>> {
        let conn = self.read()?;
        let err = |e: rusqlite::Error| KurultaiError::Store(format!("db_sources: {e}"));
        let mut stmt = conn
            .prepare("SELECT DISTINCT source FROM knowledge_atoms ORDER BY source")
            .map_err(err)?;
        let rows = stmt.query_map([], |r| r.get(0)).map_err(err)?;
        rows.collect::<rusqlite::Result<Vec<String>>>().map_err(err)
    }

    /// Return up to `limit` atoms ordered by indexed_at DESC (newest first).
    pub fn list_atoms_sync(
        &self,
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<KnowledgeAtom>> {
        let conn = self.read()?;
        let sql = if filter.trusted_only {
            format!(
                "SELECT {} FROM knowledge_atoms WHERE trust_lane = 'trusted' \
                 ORDER BY indexed_at DESC LIMIT ?1",
                ATOM_COLUMNS
            )
        } else {
            format!(
                "SELECT {} FROM knowledge_atoms ORDER BY indexed_at DESC LIMIT ?1",
                ATOM_COLUMNS
            )
        };
        let mut stmt = conn
            .prepare(&sql)
            .map_err(|e| KurultaiError::Store(format!("list_atoms prepare: {e}")))?;
        let atoms = stmt
            .query_map([limit as i64], row_to_atom)
            .map_err(|e| KurultaiError::Store(format!("list_atoms query: {e}")))?;
        let mut atoms = atoms
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| KurultaiError::Store(format!("list_atoms collect: {e}")))?;
        attach_soft_labels(&conn, &mut atoms)?;
        Ok(atoms)
    }

    /// Up to `limit` atoms satisfying [`SearchFilter::atom_visible`], newest first.
    ///
    /// Same query and order as [`Self::list_atoms_sync`]. The fetch window doubles
    /// until `limit` visible atoms are found or the table is exhausted.
    pub fn list_atoms_visible_sync(
        &self,
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<KnowledgeAtom>> {
        if limit == 0 {
            return Ok(vec![]);
        }
        let mut fetch = limit;
        loop {
            let mut atoms = self.list_atoms_sync(fetch, filter.clone())?;
            let page_len = atoms.len();
            atoms.retain(|a| filter.atom_visible(a));
            if atoms.len() >= limit || page_len < fetch {
                atoms.truncate(limit);
                return Ok(atoms);
            }
            fetch = fetch.saturating_mul(2);
        }
    }

    /// Keyset-paginated atom list with optional embeddings (`ORDER BY id`, `id > after_id`).
    ///
    /// Used by export/import combine walks — avoids `OFFSET` scan cost on large stores.
    pub fn list_atoms_page_sync(
        &self,
        after_id: Option<&str>,
        limit: usize,
        filter: SearchFilter,
        with_embeddings: bool,
    ) -> Result<Vec<KnowledgeAtom>> {
        let conn = self.read()?;
        // A store opened read-only may predate the column.
        let model = if migrations::column_exists(&conn, "knowledge_atoms", "embed_model")? {
            "knowledge_atoms.embed_model"
        } else {
            "NULL"
        };
        let select = if with_embeddings {
            format!(
                "SELECT {}, atoms_vec.embedding, {model} FROM knowledge_atoms \
                 LEFT JOIN atoms_vec ON atoms_vec.rowid = knowledge_atoms.rowid",
                ATOM_COLUMNS
            )
        } else {
            format!("SELECT {} FROM knowledge_atoms", ATOM_COLUMNS)
        };
        let trusted = if filter.trusted_only {
            "trust_lane = 'trusted'"
        } else {
            "1=1"
        };

        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<KnowledgeAtom> {
            let mut atom = row_to_atom(row)?;
            if with_embeddings {
                // ATOM_COLUMNS ends at index 17 (`visibility_labels_json`); embedding is the next select.
                const EMBEDDING_COL: usize = 18;
                atom.embed_model = row.get(EMBEDDING_COL + 1)?;
                let blob: Option<Vec<u8>> = row.get(EMBEDDING_COL)?;
                if let Some(bytes) = blob {
                    atom.embedding = Some(embedding_f32s_from_blob(&bytes).map_err(|e| {
                        rusqlite::Error::FromSqlConversionFailure(
                            EMBEDDING_COL,
                            rusqlite::types::Type::Blob,
                            Box::new(std::io::Error::new(
                                std::io::ErrorKind::InvalidData,
                                e.to_string(),
                            )),
                        )
                    })?);
                }
            }
            Ok(atom)
        };

        let atoms = match after_id {
            Some(id) => {
                let sql = format!("{select} WHERE {trusted} AND id > ?1 ORDER BY id LIMIT ?2");
                let mut stmt = conn
                    .prepare(&sql)
                    .map_err(|e| KurultaiError::Store(format!("list_atoms_page prepare: {e}")))?;
                let rows = stmt
                    .query_map(params![id, limit as i64], map_row)
                    .map_err(|e| KurultaiError::Store(format!("list_atoms_page query: {e}")))?;
                rows.collect::<std::result::Result<Vec<_>, _>>()
            }
            None => {
                let sql = format!("{select} WHERE {trusted} ORDER BY id LIMIT ?1");
                let mut stmt = conn
                    .prepare(&sql)
                    .map_err(|e| KurultaiError::Store(format!("list_atoms_page prepare: {e}")))?;
                let rows = stmt
                    .query_map(params![limit as i64], map_row)
                    .map_err(|e| KurultaiError::Store(format!("list_atoms_page query: {e}")))?;
                rows.collect::<std::result::Result<Vec<_>, _>>()
            }
        }
        .map_err(|e| KurultaiError::Store(format!("list_atoms_page collect: {e}")))?;
        let mut atoms = atoms;
        attach_soft_labels(&conn, &mut atoms)?;
        Ok(atoms)
    }

    /// Atom count (sync).
    pub fn count_sync(&self) -> Result<u64> {
        let conn = self.read()?;
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM knowledge_atoms", [], |row| row.get(0))
            .map_err(|e| KurultaiError::Store(format!("count failed: {e}")))?;
        Ok(count as u64)
    }

    /// Online backup of this store to `dst` (safe while the connection is open).
    pub fn backup_to_path(&self, dst: &std::path::Path) -> Result<()> {
        let src = self.lock()?;
        src.backup(
            rusqlite::MAIN_DB,
            dst,
            None::<fn(rusqlite::backup::Progress)>,
        )
        .map_err(|e| KurultaiError::Store(format!("sqlite backup to {}: {e}", dst.display())))?;
        Ok(())
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|e| KurultaiError::Store(format!("lock poisoned: {e}")))
    }

    /// Enable the lazy reader pool after bootstrap reads are done. Allocates
    /// empty slots only; no connection opens until a read needs one.
    pub fn enable_lazy_reader_pool(&self) {
        if self.readers.get().is_some() {
            return;
        }
        let slots = match self.lock() {
            Ok(writer) => reader_pool(&writer, ReaderPoolMode::Lazy),
            Err(err) => {
                tracing::warn!(error = %err, "no read connections; reads will wait on the writer");
                Vec::new()
            }
        };
        let _ = self.readers.set(slots);
    }

    fn reader_slots(&self) -> &[Mutex<Option<Connection>>] {
        self.readers.get().map(Vec::as_slice).unwrap_or(&[])
    }

    fn populate_reader(&self, slot: &mut Option<Connection>) -> Result<()> {
        if slot.is_none() {
            match open_lazy_reader(&self.path) {
                Ok(conn) => *slot = Some(conn),
                Err(err) => {
                    if !self
                        .reader_open_warned
                        .swap(true, std::sync::atomic::Ordering::Relaxed)
                    {
                        tracing::warn!(
                            error = %err,
                            path = %self.path.display(),
                            "lazy sqlite reader open failed; falling back to the writer"
                        );
                    }
                    return Err(err);
                }
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn neighbor_batch_calls(&self) -> usize {
        self.neighbor_batch_calls
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// A connection for a read that writes nothing: the first idle or empty
    /// lazy reader slot, or a wait on the next one in turn. Falls back to the
    /// writer when no pool is configured or a reader cannot be opened.
    fn read(&self) -> Result<ReadGuard<'_>> {
        let readers = self.reader_slots();
        let n = readers.len();
        if n == 0 {
            return Ok(ReadGuard::Writer(self.lock()?));
        }
        let start = self
            .next_reader
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // Sequential reads reuse an already-open idle slot. New slots open
        // only when concurrent reads cannot find an idle one.
        for i in 0..n {
            let idx = start.wrapping_add(i) % n;
            if let Ok(slot) = readers[idx].try_lock() {
                if slot.is_some() {
                    return Ok(ReadGuard::Reader(slot));
                }
            }
        }
        for i in 0..n {
            let idx = start.wrapping_add(i) % n;
            match readers[idx].try_lock() {
                Ok(mut slot) if slot.is_none() => {
                    if self.populate_reader(&mut slot).is_err() {
                        drop(slot);
                        return Ok(ReadGuard::Writer(self.lock()?));
                    }
                    return Ok(ReadGuard::Reader(slot));
                }
                Ok(slot) if slot.is_some() => return Ok(ReadGuard::Reader(slot)),
                Ok(_) => {}
                // A panic cannot leave a read-only connection half-written.
                Err(TryLockError::Poisoned(p)) => {
                    let mut slot = p.into_inner();
                    if slot.is_none() && self.populate_reader(&mut slot).is_err() {
                        drop(slot);
                        return Ok(ReadGuard::Writer(self.lock()?));
                    }
                    return Ok(ReadGuard::Reader(slot));
                }
                Err(TryLockError::WouldBlock) => {}
            }
        }
        let mut slot = readers[start % n]
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() && self.populate_reader(&mut slot).is_err() {
            drop(slot);
            return Ok(ReadGuard::Writer(self.lock()?));
        }
        Ok(ReadGuard::Reader(slot))
    }

    /// Number of reader connections currently open. Test hook only.
    #[cfg(test)]
    pub(crate) fn open_reader_count(&self) -> usize {
        self.reader_slots()
            .iter()
            .filter(|slot| match slot.try_lock() {
                Ok(guard) => guard.is_some(),
                Err(TryLockError::WouldBlock) => true,
                Err(TryLockError::Poisoned(p)) => p.get_ref().is_some(),
            })
            .count()
    }

    /// `?` placeholders for an `IN` list of `n` values.
    fn placeholders(n: usize) -> String {
        vec!["?"; n].join(",")
    }

    /// The rows of `ids` that `only` selects.
    fn lane_rows(conn: &Connection, ids: &[String], only: &str) -> rusqlite::Result<Vec<LaneRow>> {
        let mut out = Vec::new();
        for chunk in ids.chunks(IN_CHUNK) {
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT id, trust_lane, quarantine_reason, content,
                        superseded_at IS NULL AND NOT EXISTS
                            (SELECT 1 FROM atom_pending_removal p WHERE p.atom_id = knowledge_atoms.id)
                 FROM knowledge_atoms WHERE {only} AND id IN ({})",
                Self::placeholders(chunk.len())
            ))?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk), |r| {
                Ok(LaneRow {
                    id: r.get(0)?,
                    lane: TrustLane::parse(&r.get::<_, String>(1)?),
                    reason: r.get(2)?,
                    content_hash: sha256_hex(&r.get::<_, String>(3)?),
                    holds_when_trusted: r.get(4)?,
                })
            })?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    /// Trusted holders of the content of `rows`, oldest first per hash.
    fn holders(
        conn: &Connection,
        rows: &[LaneRow],
    ) -> rusqlite::Result<HashMap<String, Vec<String>>> {
        let mut hashes: Vec<&str> = rows.iter().map(|r| r.content_hash.as_str()).collect();
        hashes.sort_unstable();
        hashes.dedup();
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        for chunk in hashes.chunks(IN_CHUNK) {
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT content_hash, id FROM knowledge_atoms
                 WHERE content_hash IN ({}) AND {TRUSTED_HOLDER}
                 ORDER BY indexed_at, id",
                Self::placeholders(chunk.len())
            ))?;
            let found = stmt.query_map(rusqlite::params_from_iter(chunk), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in found {
                let (hash, id) = row?;
                out.entry(hash).or_default().push(id);
            }
        }
        Ok(out)
    }

    /// What [`Store::demote_duplicates`] has to write.
    fn planned_demotions(
        conn: &Connection,
        ids: &[String],
        absent: &HashSet<String>,
    ) -> rusqlite::Result<Vec<(String, String)>> {
        let rows = Self::lane_rows(conn, ids, "trust_lane = 'trusted'")?;
        Ok(demotions(&rows, &Self::holders(conn, &rows)?, absent))
    }

    /// What [`Store::restore_demoted`] has to write.
    fn planned_restorations(conn: &Connection, ids: &[String]) -> rusqlite::Result<Vec<String>> {
        let mut rows = Self::lane_rows(
            conn,
            ids,
            "quarantine_reason LIKE 'pending\\_duplicate:%' ESCAPE '\\'",
        )?;
        // `LIKE` ignores case.
        rows.retain(|r| {
            r.reason
                .as_deref()
                .is_some_and(|r| r.starts_with("pending_duplicate:"))
        });
        Ok(restorations(ids, &rows, &Self::holders(conn, &rows)?))
    }

    /// The atoms whose rows a replacement has to write. Read before the write
    /// lock, which is safe: a row another process adds or rewrites afterwards is
    /// newer than the scan and left alone, and one it only retags or removes
    /// keeps that process's state until the next full index.
    fn changed_rows<'a>(
        conn: &Connection,
        atoms: &[&'a KnowledgeAtom],
    ) -> Result<Vec<&'a KnowledgeAtom>> {
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("replace_source diff: {e}"));
        let mut row = conn
            .prepare_cached(
                "SELECT rowid, embed_input_hash, embed_model FROM knowledge_atoms WHERE id = ?1",
            )
            .map_err(fail)?;
        // By rowid: joined to `knowledge_atoms`, vec0 scans the whole table.
        let mut vector = conn
            .prepare_cached("SELECT embedding FROM atoms_vec WHERE rowid = ?1")
            .map_err(fail)?;
        let embedded = vector_rowids(conn).map_err(fail)?;
        let mut changed = Vec::new();
        for atom in atoms {
            let Some(stored) = load_atom_by_id(conn, &atom.id)? else {
                changed.push(*atom);
                continue;
            };
            let (rowid, input_hash, model): (i64, Option<String>, Option<String>) = row
                .query_row([&atom.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(fail)?;
            // Without a new vector, only whether one is stored matters.
            let blob: Option<Vec<u8>> = match (&atom.embedding, embedded.contains(&rowid)) {
                (_, false) => None,
                (None, true) => Some(Vec::new()),
                (Some(_), true) => vector
                    .query_row([rowid], |r| r.get(0))
                    .optional()
                    .map_err(fail)?,
            };
            let stored_vector: Option<Vec<f32>> = blob.map(|b| {
                b.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| f32::from_le_bytes(*c))
                    .collect()
            });
            let provenance = (input_hash.as_deref(), model.as_deref());
            if !replacement_is_noop(atom, &stored, stored_vector.as_deref(), provenance) {
                changed.push(*atom);
            }
        }
        Ok(changed)
    }

    /// Body of `replace_source`; the caller owns the transaction. `changed`
    /// comes from [`Self::changed_rows`], read before the write lock was taken.
    fn replace_source_in_tx(
        conn: &Connection,
        source: &str,
        atoms: &[&KnowledgeAtom],
        changed: &[&KnowledgeAtom],
        replacement: &Replacement<'_>,
        embed_dim: usize,
    ) -> Result<(usize, usize)> {
        use std::collections::{HashMap, HashSet};
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("replace_source: {e}"));
        let incoming: HashSet<&str> = atoms.iter().map(|a| a.id.as_str()).collect();
        // `to_rfc3339` UTC strings order the same way as the times.
        let cutoff = replacement.scan_started.to_rfc3339();

        let mut newer: HashSet<String> = HashSet::new();
        let mut removed: Vec<(i64, String)> = Vec::new();
        {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT rowid, id, indexed_at >= ?2,
                            json_extract(metadata_json, '$.reconcile_restored') IS NOT NULL
                     FROM knowledge_atoms WHERE source = ?1",
                )
                .map_err(fail)?;
            let rows = stmt
                .query_map(params![source, cutoff], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, bool>(2)?,
                        r.get::<_, bool>(3)?,
                    ))
                })
                .map_err(fail)?;
            for row in rows {
                // A restored row has no archive copy left, so only its file replaces it.
                let (rowid, id, is_newer, restored) = row.map_err(fail)?;
                if is_newer {
                    newer.insert(id);
                } else if !incoming.contains(id.as_str())
                    && !restored
                    && replacement.retain.is_none_or(|r| r.removable.contains(&id))
                {
                    removed.push((rowid, id));
                }
            }
        }
        let changed: Vec<&KnowledgeAtom> = changed
            .iter()
            .copied()
            .filter(|a| !newer.contains(&a.id))
            .collect();

        // Marks that are declared again keep the time they were first made.
        let declared: HashSet<(&str, &str)> = replacement
            .supersedes
            .iter()
            .map(|(target, by)| (target.as_str(), by.as_str()))
            .collect();
        let marks: HashMap<String, (String, String)> = conn
            .prepare_cached(
                "SELECT id, superseded_at, superseded_by FROM knowledge_atoms
                 WHERE superseded_at IS NOT NULL AND superseded_by IS NOT NULL",
            )
            .map_err(fail)?
            .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))
            .map_err(fail)?
            .collect::<std::result::Result<_, _>>()
            .map_err(fail)?;

        // A mark made by a removed or rewritten atom, or on rewritten content,
        // is stale unless declared again.
        let mut stale_by: HashSet<&str> = removed.iter().map(|(_, id)| id.as_str()).collect();
        if let Some(retain) = replacement.retain {
            stale_by.extend(retain.absent.iter().map(String::as_str));
        }
        let mut rewritten_content: HashSet<&str> = HashSet::new();
        for atom in &changed {
            let prior: Option<String> = conn
                .prepare_cached("SELECT content_hash FROM knowledge_atoms WHERE id = ?1")
                .map_err(fail)?
                .query_row([&atom.id], |r| r.get(0))
                .optional()
                .map_err(fail)?;
            if let Some(prior) = prior {
                stale_by.insert(atom.id.as_str());
                if prior != sha256_hex(&atom.content) {
                    rewritten_content.insert(atom.id.as_str());
                }
            }
        }
        for (target, (_, by)) in &marks {
            let stale = stale_by.contains(by.as_str()) && !declared.contains(&(target, by));
            // Deleted text stays hidden while it waits to be purged.
            let gone = replacement
                .retain
                .is_some_and(|r| r.absent.contains(target));
            if (stale && !gone) || rewritten_content.contains(target.as_str()) {
                conn.prepare_cached(
                    "UPDATE knowledge_atoms SET superseded_at = NULL, superseded_by = NULL
                     WHERE id = ?1",
                )
                .map_err(fail)?
                .execute([target])
                .map_err(fail)?;
            }
        }

        if !removed.is_empty() || !changed.is_empty() {
            conn.execute_batch(
                "CREATE TEMP TABLE IF NOT EXISTS replace_ids (id TEXT PRIMARY KEY);
                 DELETE FROM temp.replace_ids;",
            )
            .map_err(fail)?;
            let touched = removed
                .iter()
                .map(|(_, id)| id.as_str())
                .chain(changed.iter().map(|a| a.id.as_str()));
            for id in touched {
                conn.prepare_cached("INSERT OR IGNORE INTO temp.replace_ids (id) VALUES (?1)")
                    .map_err(fail)?
                    .execute([id])
                    .map_err(fail)?;
            }
            conn.execute(
                "DELETE FROM atoms_fts WHERE id IN (SELECT id FROM temp.replace_ids)",
                [],
            )
            .map_err(fail)?;
            // Late-interaction vectors are rewritten after the commit.
            let has_multivecs = conn
                .query_row(
                    "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'atoms_multivec'",
                    [],
                    |_| Ok(()),
                )
                .optional()
                .map_err(fail)?
                .is_some();
            if has_multivecs {
                conn.execute(
                    "DELETE FROM atoms_multivec WHERE atom_id IN (SELECT id FROM temp.replace_ids)",
                    [],
                )
                .map_err(fail)?;
            }
            conn.execute("DELETE FROM temp.replace_ids", [])
                .map_err(fail)?;
        }

        if !removed.is_empty() {
            let gone: HashSet<&str> = removed.iter().map(|(_, id)| id.as_str()).collect();
            let candidates: Vec<(i64, String, String)> = conn
                .prepare_cached("SELECT id, atom_a, atom_b FROM merge_candidates")
                .map_err(fail)?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(fail)?
                .collect::<std::result::Result<_, _>>()
                .map_err(fail)?;
            for (id, a, b) in candidates {
                if gone.contains(a.as_str()) || gone.contains(b.as_str()) {
                    conn.prepare_cached("DELETE FROM merge_candidates WHERE id = ?1")
                        .map_err(fail)?
                        .execute([id])
                        .map_err(fail)?;
                }
            }
        }
        for (rowid, _) in &removed {
            conn.prepare_cached("DELETE FROM atoms_vec WHERE rowid = ?1")
                .map_err(fail)?
                .execute([rowid])
                .map_err(fail)?;
            conn.prepare_cached("DELETE FROM knowledge_atoms WHERE rowid = ?1")
                .map_err(fail)?
                .execute([rowid])
                .map_err(fail)?;
        }

        for atom in &changed {
            Self::upsert_sync(conn, atom, embed_dim, true)?;
        }
        // Seen again. Before the marks below, which a pending atom cannot make.
        for atom in atoms {
            conn.prepare_cached("DELETE FROM atom_pending_removal WHERE atom_id = ?1")
                .map_err(fail)?
                .execute([&atom.id])
                .map_err(fail)?;
        }

        let mut meta_touched = 0usize;
        // A kept mark can outlive its maker; read again, the row must show.
        if replacement.retain.is_some() {
            for atom in atoms {
                meta_touched += conn
                    .prepare_cached(
                        "UPDATE knowledge_atoms SET superseded_at = NULL, superseded_by = NULL
                         WHERE id = ?1 AND superseded_by IS NOT NULL
                           AND superseded_by NOT IN (SELECT id FROM knowledge_atoms)",
                    )
                    .map_err(fail)?
                    .execute([&atom.id])
                    .map_err(fail)?;
            }
        }

        let now = Utc::now().to_rfc3339();
        for (target, by) in replacement.supersedes {
            if target == by {
                continue;
            }
            let since = marks
                .get(target)
                .filter(|(_, was)| was == by)
                .map_or(now.as_str(), |(at, _)| at.as_str());
            meta_touched += conn
                .prepare_cached(
                    "UPDATE knowledge_atoms SET superseded_at = ?1, superseded_by = ?2
                     WHERE id = ?3 AND superseded_at IS NULL",
                )
                .map_err(fail)?
                .execute(params![since, by, target])
                .map_err(fail)?;
        }
        Ok((changed.len() + removed.len(), meta_touched))
    }

    /// `fts_cleared` says the caller already removed this atom's FTS row.
    /// Removing it here scans the whole FTS table, so bulk writers do it once.
    fn upsert_sync(
        conn: &Connection,
        atom: &KnowledgeAtom,
        embed_dim: usize,
        fts_cleared: bool,
    ) -> Result<()> {
        let tags_json = serde_json::to_string(&atom.tags)
            .map_err(|e| KurultaiError::Store(format!("tags serialize: {e}")))?;
        let metadata_json = serde_json::to_string(&atom.metadata)
            .map_err(|e| KurultaiError::Store(format!("metadata serialize: {e}")))?;
        let content_hash = sha256_hex(&atom.content);
        let prior: Option<(String, String, Option<String>)> = conn
            .prepare_cached(
                "SELECT content_hash, title, embed_input_hash FROM knowledge_atoms WHERE id = ?1",
            )
            .and_then(|mut s| {
                s.query_row([&atom.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .optional()
            })
            .map_err(|e| KurultaiError::Store(format!("prior hash lookup: {e}")))?;
        let input_hash = sha256_hex(&crate::embed::embed_input(atom));
        // Whether a vector already stored still describes this row. Rows written
        // before provenance was recorded are judged by title and content.
        let vector_current = prior.as_ref().is_some_and(|(content, title, made_from)| {
            made_from.as_ref().map_or_else(
                || *content == content_hash && *title == atom.title,
                |made_from| *made_from == input_hash,
            )
        });

        let trust_lane = atom.trust_lane.as_str();
        let quarantine_reason = atom.quarantine_reason.as_deref();
        let visibility = atom.visibility.as_str();
        let corpus_tier = atom.corpus_tier.as_str();
        let visibility_labels_json = serde_json::to_string(&atom.visibility_labels)
            .map_err(|e| KurultaiError::Store(format!("visibility_labels serialize: {e}")))?;
        let provenance_json = serde_json::to_string(&atom.provenance)
            .map_err(|e| KurultaiError::Store(format!("provenance serialize: {e}")))?;
        let last_accessed = if atom.last_accessed_at.timestamp() == 0 {
            atom.indexed_at
        } else {
            atom.last_accessed_at
        };
        // What made the stored vector: set with a new one, kept with an old one.
        let wrote = atom.trust_lane != TrustLane::Quarantine
            && atom
                .embedding
                .as_ref()
                .is_some_and(|emb| embedding_norm(emb) >= MIN_EMBEDDING_NORM);
        let keep_provenance =
            atom.trust_lane != TrustLane::Quarantine && atom.embedding.is_none() && vector_current;
        let made_from = wrote.then_some(&input_hash);
        let made_by = atom.embed_model.as_ref().filter(|_| wrote);
        conn.prepare_cached(
            r#"
            INSERT INTO knowledge_atoms (
                id, source, source_id, title, summary, content,
                question, resolution, tags_json,
                source_updated_at, indexed_at, metadata_json, content_hash,
                trust_lane, quarantine_reason, last_accessed_at, visibility,
                corpus_tier, visibility_labels_json, provenance_json,
                embed_input_hash, embed_model
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)
            ON CONFLICT(id) DO UPDATE SET
                source = excluded.source,
                source_id = excluded.source_id,
                title = excluded.title,
                summary = excluded.summary,
                content = excluded.content,
                question = excluded.question,
                resolution = excluded.resolution,
                tags_json = excluded.tags_json,
                source_updated_at = excluded.source_updated_at,
                indexed_at = CASE
                    WHEN knowledge_atoms.content_hash = excluded.content_hash
                    THEN knowledge_atoms.indexed_at
                    ELSE excluded.indexed_at
                END,
                metadata_json = excluded.metadata_json,
                content_hash = excluded.content_hash,
                trust_lane = excluded.trust_lane,
                quarantine_reason = excluded.quarantine_reason,
                visibility = excluded.visibility,
                corpus_tier = excluded.corpus_tier,
                visibility_labels_json = excluded.visibility_labels_json,
                provenance_json = CASE
                    WHEN knowledge_atoms.content_hash = excluded.content_hash
                    THEN knowledge_atoms.provenance_json
                    ELSE excluded.provenance_json
                END,
                embed_input_hash = CASE
                    WHEN ?23 THEN knowledge_atoms.embed_input_hash
                    ELSE excluded.embed_input_hash
                END,
                embed_model = CASE
                    WHEN ?23 THEN knowledge_atoms.embed_model
                    ELSE excluded.embed_model
                END
            "#,
        )
        .and_then(|mut s| s.execute(params![
                atom.id,
                atom.source,
                atom.source_id,
                atom.title,
                atom.summary,
                atom.content,
                atom.question,
                atom.resolution,
                tags_json,
                atom.source_updated_at.to_rfc3339(),
                atom.indexed_at.to_rfc3339(),
                metadata_json,
                content_hash,
                trust_lane,
                quarantine_reason,
                last_accessed.to_rfc3339(),
                visibility,
                corpus_tier,
                visibility_labels_json,
                provenance_json,
                made_from,
                made_by,
                keep_provenance,
            ]))
        .map_err(|e| KurultaiError::Store(format!("upsert atom failed: {e}")))?;

        let rowid: i64 = conn
            .prepare_cached("SELECT rowid FROM knowledge_atoms WHERE id = ?1")
            .and_then(|mut s| s.query_row([&atom.id], |r| r.get(0)))
            .map_err(|e| KurultaiError::Store(format!("rowid lookup failed: {e}")))?;

        // FTS: delete + insert (fts5 has no reliable UPSERT by id).
        if !fts_cleared {
            conn.prepare_cached("DELETE FROM atoms_fts WHERE id = ?1")
                .and_then(|mut s| s.execute([&atom.id]))
                .map_err(|e| KurultaiError::Store(format!("fts delete failed: {e}")))?;
        }
        conn.prepare_cached(
            "INSERT INTO atoms_fts(id, title, summary, content) VALUES (?1, ?2, ?3, ?4)",
        )
        .and_then(|mut s| s.execute(params![atom.id, atom.title, atom.summary, atom.content]))
        .map_err(|e| KurultaiError::Store(format!("fts insert failed: {e}")))?;

        // Vector: write when a new embedding is provided; preserve existing when
        // it still matches the embed input and the caller skipped re-embed (hash-skip).
        // Quarantine always clears vec (KTD7 — don't pollute atoms_vec with junk).
        if atom.trust_lane == TrustLane::Quarantine {
            conn.prepare_cached("DELETE FROM atoms_vec WHERE rowid = ?1")
                .and_then(|mut s| s.execute([rowid]))
                .map_err(|e| KurultaiError::Store(format!("vec delete failed: {e}")))?;
        } else {
            match &atom.embedding {
                Some(emb) => {
                    conn.prepare_cached("DELETE FROM atoms_vec WHERE rowid = ?1")
                        .and_then(|mut s| s.execute([rowid]))
                        .map_err(|e| KurultaiError::Store(format!("vec delete failed: {e}")))?;
                    if emb.len() != embed_dim {
                        return Err(KurultaiError::Store(format!(
                            "embedding dim {} != store embed_dim {embed_dim} for atom {}",
                            emb.len(),
                            atom.id
                        )));
                    }
                    if embedding_norm(emb) >= MIN_EMBEDDING_NORM {
                        conn.prepare_cached(
                            "INSERT INTO atoms_vec(rowid, embedding) VALUES (?1, ?2)",
                        )
                        .and_then(|mut s| s.execute(params![rowid, emb.as_bytes()]))
                        .map_err(|e| KurultaiError::Store(format!("vec insert failed: {e}")))?;
                    } else {
                        tracing::debug!(id = %atom.id, "skipping near-zero embedding for vec index");
                    }
                }
                None if !vector_current => {
                    conn.prepare_cached("DELETE FROM atoms_vec WHERE rowid = ?1")
                        .and_then(|mut s| s.execute([rowid]))
                        .map_err(|e| KurultaiError::Store(format!("vec delete failed: {e}")))?;
                }
                None => {}
            }
        }

        // Soft labels: replace when caller provided any; preserve existing when empty
        // so re-index / hash-skip paths do not wipe distillation scores.
        if !atom.soft_labels.is_empty() {
            replace_soft_labels(conn, &atom.id, &atom.soft_labels)?;
        }

        Ok(())
    }
}

/// Write queued access times in one transaction. Ids with no row are ignored.
fn write_touches(
    conn: &Connection,
    batch: &std::collections::HashMap<String, String>,
) -> rusqlite::Result<()> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    for (id, at) in batch {
        tx.prepare_cached("UPDATE knowledge_atoms SET last_accessed_at = ?1 WHERE id = ?2")?
            .execute(params![at, id])?;
    }
    tx.commit()
}

/// The classifier's proposer name must stay unclaimable by any agent.
fn refuse_reserved_codename(codename: &str) -> Result<()> {
    if codename
        .trim()
        .eq_ignore_ascii_case(crate::ontology::classify::CLASSIFIER_ACTOR)
    {
        return Err(KurultaiError::Store(format!(
            "agent codename '{}' is reserved",
            crate::ontology::classify::CLASSIFIER_ACTOR
        )));
    }
    Ok(())
}

impl SqliteVecStore {
    fn insert_proposal(&self, p: &OntologyProposal, max_pending: Option<usize>) -> Result<bool> {
        let conn = self.lock()?;
        let payload_json = serde_json::to_string(&p.payload)
            .map_err(|e| KurultaiError::Store(format!("proposal payload serialize: {e}")))?;
        let prov_json = serde_json::to_string(&p.proposer_provenance)
            .map_err(|e| KurultaiError::Store(format!("proposal provenance serialize: {e}")))?;
        // A negative LIMIT-style cap means "no cap".
        let cap = max_pending.map_or(-1, |max| i64::try_from(max).unwrap_or(i64::MAX));
        let conflict = if max_pending.is_some() {
            "ON CONFLICT DO NOTHING"
        } else {
            ""
        };
        let sql = format!(
            "INSERT INTO ontology_proposals
                (id, kind, payload_json, status, proposed_by, reason, created_at, decided_by, decided_at, provenance_json)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10
             WHERE ?11 < 0 OR (SELECT COUNT(*) FROM ontology_proposals
                               WHERE status = 'pending' AND proposed_by = ?5) < ?11
             {conflict}"
        );
        let inserted = conn
            .execute(
                &sql,
                params![
                    p.id,
                    p.kind,
                    payload_json,
                    p.status,
                    p.proposed_by,
                    p.reason,
                    p.created_at,
                    p.decided_by,
                    p.decided_at,
                    prov_json,
                    cap,
                ],
            )
            .map_err(|e| KurultaiError::Store(format!("insert_ontology_proposal: {e}")))?;
        Ok(inserted == 1)
    }
}

/// Meta key of a folder source's root identity.
pub(crate) fn scan_root_key(source: &str) -> String {
    format!("scan_root:{source}")
}

/// Meta key of a folder source's incremental scan cursor.
pub(crate) fn scan_cursor_key(source: &str) -> String {
    format!("scan_cursor:{source}")
}

pub(crate) fn scan_processor_scope_key(source: &str) -> String {
    format!("scan_processor_scope:{source}")
}

#[async_trait::async_trait]
impl Store for SqliteVecStore {
    async fn upsert(&self, atom: &KnowledgeAtom) -> Result<()> {
        let conn = self.lock()?;
        Self::upsert_sync(&conn, atom, self.embed_dim, false)?;
        self.bump_atom_epoch();
        Ok(())
    }

    async fn upsert_batch(&self, atoms: &[KnowledgeAtom]) -> Result<()> {
        let conn = self.lock()?;
        conn.execute_batch("BEGIN IMMEDIATE;")
            .map_err(|e| KurultaiError::Store(format!("begin batch: {e}")))?;
        let result = (|| {
            for atom in atoms {
                Self::upsert_sync(&conn, atom, self.embed_dim, false)?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                conn.execute_batch("COMMIT;")
                    .map_err(|e| KurultaiError::Store(format!("commit batch: {e}")))?;
                self.bump_atom_epoch();
                Ok(())
            }
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK;");
                Err(e)
            }
        }
    }

    async fn upsert_changed(&self, atoms: &[KnowledgeAtom]) -> Result<Vec<String>> {
        let atoms = last_per_id(atoms);
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("upsert_changed: {e}"));
        let conn = self.lock()?;
        // Compared inside the write transaction, so no other write can fall
        // between the comparison and the skip. Rolls back without a commit.
        let tx =
            rusqlite::Transaction::new_unchecked(&conn, rusqlite::TransactionBehavior::Immediate)
                .map_err(fail)?;
        let mut changed: HashSet<&str> = Self::changed_rows(&tx, &atoms)?
            .into_iter()
            .map(|a| a.id.as_str())
            .collect();
        let mut need_search_row: Vec<&KnowledgeAtom> = Vec::new();
        if changed.len() < atoms.len() {
            let mut stored = tx
                .prepare_cached(
                    "SELECT embed_input_hash, content_hash FROM knowledge_atoms WHERE id = ?1",
                )
                .map_err(fail)?;
            for atom in atoms.iter().copied() {
                if changed.contains(atom.id.as_str()) {
                    continue;
                }
                let (made_from, hash): (Option<String>, String) = stored
                    .query_row([&atom.id], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map_err(fail)?;
                // An upsert clears what made a vector when that is stale, or the
                // atom is quarantined, whether or not a vector is stored.
                let clears = !upsert_keeps_vector(atom, made_from.as_deref())
                    || (atom.trust_lane == TrustLane::Quarantine && made_from.is_some());
                if clears || hash != sha256_hex(&atom.content) {
                    changed.insert(atom.id.as_str());
                } else {
                    need_search_row.push(atom);
                }
            }
        }
        if !need_search_row.is_empty() {
            // Read once: looking one id up scans the whole FTS table.
            let searchable: HashSet<String> = tx
                .prepare_cached("SELECT id FROM atoms_fts")
                .map_err(fail)?
                .query_map([], |r| r.get(0))
                .map_err(fail)?
                .collect::<std::result::Result<_, _>>()
                .map_err(fail)?;
            for atom in need_search_row {
                if !searchable.contains(&atom.id) {
                    changed.insert(atom.id.as_str());
                }
            }
        }
        if changed.is_empty() {
            return Ok(Vec::new());
        }
        let to_write: Vec<&KnowledgeAtom> = atoms
            .iter()
            .copied()
            .filter(|a| changed.contains(a.id.as_str()))
            .collect();
        let written: Vec<String> = to_write.iter().map(|a| a.id.clone()).collect();
        for atom in to_write {
            Self::upsert_sync(&tx, atom, self.embed_dim, false)?;
        }
        tx.commit().map_err(fail)?;
        self.bump_atom_epoch();
        Ok(written)
    }

    async fn demote_duplicates(&self, absent: &HashSet<String>) -> Result<()> {
        if absent.is_empty() {
            return Ok(());
        }
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("demote_duplicates: {e}"));
        let mut ids: Vec<String> = absent.iter().cloned().collect();
        ids.sort();
        // Looked for without the write lock, which usually nothing needs. The
        // read connection is released before the lock is taken.
        let none = Self::planned_demotions(&*self.read()?, &ids, absent)
            .map_err(fail)?
            .is_empty();
        if none {
            return Ok(());
        }
        let conn = self.lock()?;
        let tx =
            rusqlite::Transaction::new_unchecked(&conn, rusqlite::TransactionBehavior::Immediate)
                .map_err(fail)?;
        // Decided again, now that nothing else can write.
        let demoted = Self::planned_demotions(&tx, &ids, absent).map_err(fail)?;
        for (id, reason) in &demoted {
            tx.prepare_cached(
                "UPDATE knowledge_atoms SET trust_lane = ?1, quarantine_reason = ?2 WHERE id = ?3",
            )
            .and_then(|mut s| s.execute(params![TrustLane::Quarantine.as_str(), reason, id]))
            .map_err(fail)?;
        }
        tx.commit().map_err(fail)?;
        self.bump_atom_epoch();
        Ok(())
    }

    async fn restore_demoted(&self, ids: &[String]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("restore_demoted: {e}"));
        let none = Self::planned_restorations(&*self.read()?, ids)
            .map_err(fail)?
            .is_empty();
        if none {
            return Ok(());
        }
        let conn = self.lock()?;
        let tx =
            rusqlite::Transaction::new_unchecked(&conn, rusqlite::TransactionBehavior::Immediate)
                .map_err(fail)?;
        let restored = Self::planned_restorations(&tx, ids).map_err(fail)?;
        for id in &restored {
            tx.prepare_cached(
                "UPDATE knowledge_atoms SET trust_lane = ?1, quarantine_reason = NULL WHERE id = ?2",
            )
            .and_then(|mut s| s.execute(params![TrustLane::Trusted.as_str(), id]))
            .map_err(fail)?;
        }
        tx.commit().map_err(fail)?;
        self.bump_atom_epoch();
        Ok(())
    }

    async fn vector_search(
        &self,
        query_embed: &[f32],
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<(KnowledgeAtom, f64)>> {
        let ids = self.vector_search_ids(query_embed, limit, filter).await?;
        hydrate_ranked(self, ids).await
    }

    async fn fts_search(
        &self,
        query: &str,
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<(KnowledgeAtom, f64)>> {
        let ids = self.fts_search_ids(query, limit, filter).await?;
        hydrate_ranked(self, ids).await
    }

    async fn fts_search_ids(
        &self,
        query: &str,
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<(String, f64)>> {
        if limit == 0 || query.trim().is_empty() {
            return Ok(vec![]);
        }

        let fts_query = effective_fts_query(query).await;
        if fts_query.is_empty() {
            return Ok(vec![]);
        }

        let conn = self.read()?;
        // Predicates live in SQL so project/source scoping happens BEFORE LIMIT —
        // an in-memory retain() after truncation silently underfills shared stores.
        let mut predicates = String::new();
        let mut pvals: Vec<Box<dyn rusqlite::ToSql>> =
            vec![Box::new(fts_query), Box::new(limit as i64)];
        let mut pnum = 3usize;
        if filter.trusted_only {
            predicates.push_str(" AND a.trust_lane = 'trusted'");
        }
        if let Some(p) = filter.project_scope() {
            predicates.push_str(&format!(
                " AND COALESCE(json_extract(a.metadata_json, '$.project_id'), '{DEFAULT_PROJECT}') = ?{pnum}"
            ));
            pvals.push(Box::new(p.to_string()));
            pnum += 1;
        }
        let (sup_pred, sup_ts) = filter.supersede_predicate(pnum);
        predicates.push_str(&sup_pred);
        if let Some(ts) = sup_ts {
            pvals.push(Box::new(ts));
            pnum += 1;
        }
        if let Some(team) = filter.hub_team_scope() {
            predicates.push_str(&format!(
                " AND (a.visibility = 'company' OR (a.visibility = 'team' \
                 AND CASE WHEN json_valid(a.metadata_json) \
                 THEN json_extract(a.metadata_json, '$.team_id') END = ?{pnum}))"
            ));
            pvals.push(Box::new(team.to_string()));
            pnum += 1;
        }
        if !filter.exclude_sources.is_empty() {
            let placeholders: Vec<String> = (0..filter.exclude_sources.len())
                .map(|i| format!("?{}", pnum + i))
                .collect();
            predicates.push_str(&format!(
                " AND a.source NOT IN ({})",
                placeholders.join(", ")
            ));
            for source in &filter.exclude_sources {
                pvals.push(Box::new(source.clone()));
            }
        }
        let sql = format!(
            r#"
                SELECT a.id, bm25(atoms_fts) AS score
                FROM atoms_fts
                JOIN knowledge_atoms a ON a.id = atoms_fts.id
                WHERE atoms_fts MATCH ?1{predicates}
                ORDER BY score
                LIMIT ?2
                "#
        );
        let mut stmt = conn
            .prepare(&sql)
            .map_err(|e| KurultaiError::Store(format!("fts_search_ids prepare: {e}")))?;

        let row_map = |r: &rusqlite::Row<'_>| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?));
        let rows = stmt
            .query_map(rusqlite::params_from_iter(pvals.iter()), row_map)
            .map_err(|e| KurultaiError::Store(format!("fts_search_ids query: {e}")))?;

        let mut out = Vec::new();
        for row in rows {
            let (id, bm25_score) =
                row.map_err(|e| KurultaiError::Store(format!("fts_search_ids row: {e}")))?;
            let score = 1.0 / (1.0 + bm25_score.abs());
            out.push((id, score));
        }
        Ok(out)
    }

    async fn vector_search_ids(
        &self,
        query_embed: &[f32],
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<(String, f64)>> {
        if limit == 0 {
            return Ok(vec![]);
        }
        if query_embed.len() != self.embed_dim {
            return Err(KurultaiError::Store(format!(
                "query embed dim {} != store embed_dim {}",
                query_embed.len(),
                self.embed_dim
            )));
        }
        if embedding_norm(query_embed) < MIN_EMBEDDING_NORM {
            return Ok(vec![]);
        }

        // vec0 KNN cannot take arbitrary WHERE predicates, so lane, project, team,
        // and source exclusions are applied in Rust. Over-fetch first; the loop
        // below widens until full or exhausted so exact limits cannot be starved.
        let project = filter.project_scope();
        let team = filter.hub_team_scope();
        let excluded = !filter.exclude_sources.is_empty();
        let needs_post_filter =
            filter.trusted_only || filter.as_of.is_some() || !filter.include_superseded || excluded;
        let mut k = if needs_post_filter {
            (limit.saturating_mul(3)).max(limit)
        } else {
            limit
        };
        if project.is_some() || team.is_some() || excluded {
            k = k.saturating_mul(VECTOR_PROJECT_OVERFETCH);
        }

        let conn = self.read()?;
        let mut stmt = conn
            .prepare(
                r#"
                SELECT a.id, v.distance, a.trust_lane,
                       COALESCE(json_extract(a.metadata_json, '$.project_id'), 'default'),
                       a.indexed_at, a.superseded_at, a.visibility,
                       CASE WHEN json_valid(a.metadata_json)
                            THEN json_extract(a.metadata_json, '$.team_id') END,
                       a.source
                FROM atoms_vec v
                JOIN knowledge_atoms a ON a.rowid = v.rowid
                WHERE v.embedding MATCH ?1 AND k = ?2
                ORDER BY v.distance
                "#,
            )
            .map_err(|e| KurultaiError::Store(format!("vector_search_ids prepare: {e}")))?;

        // Post-filtered rows can hide most of a neighbourhood; widen until the
        // requested limit is filled or the index returns fewer than k rows.
        loop {
            let k_query = i64::try_from(k).unwrap_or(i64::MAX);
            let rows = stmt
                .query_map(params![query_embed.as_bytes(), k_query], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, f64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, String>(6)?,
                        // A non-string `team_id` matches no team.
                        r.get::<_, String>(7).ok(),
                        r.get::<_, String>(8)?,
                    ))
                })
                .map_err(|e| KurultaiError::Store(format!("vector_search_ids query: {e}")))?;

            let mut out = Vec::new();
            let mut seen: usize = 0;
            for row in rows {
                seen += 1;
                let (
                    id,
                    distance,
                    lane,
                    atom_project,
                    indexed_raw,
                    superseded_raw,
                    visibility,
                    atom_team,
                    atom_source,
                ) = row.map_err(|e| KurultaiError::Store(format!("vector_search_ids row: {e}")))?;
                if filter.source_excluded(&atom_source) {
                    continue;
                }
                if let Some(t) = team {
                    let admitted = visibility == "company"
                        || (visibility == "team" && atom_team.as_deref() == Some(t));
                    if !admitted {
                        continue;
                    }
                }
                if filter.trusted_only && lane != "trusted" {
                    continue;
                }
                if project.is_some_and(|p| p != atom_project) {
                    continue;
                }
                let valid = match filter.as_of {
                    Some(t) => {
                        parse_dt(&indexed_raw) <= t
                            && superseded_raw.as_deref().is_none_or(|s| parse_dt(s) > t)
                    }
                    None => filter.include_superseded || superseded_raw.is_none(),
                };
                if !valid {
                    continue;
                }
                let score = 1.0 / (1.0 + distance);
                out.push((id, score));
                if out.len() >= limit {
                    break;
                }
            }
            if out.len() >= limit || seen < k || k >= (i64::MAX as usize) {
                return Ok(out);
            }
            k = k.saturating_mul(2);
        }
    }

    async fn get_many(&self, ids: &[String]) -> Result<Vec<KnowledgeAtom>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        // Each lookup reads its own snapshot: a concurrent write can land between them.
        let conn = self.read()?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(atom) = load_atom_by_id(&conn, id)? {
                out.push(atom);
            }
        }
        Ok(out)
    }

    async fn delete_source(&self, source: &str) -> Result<()> {
        let conn = self.lock()?;
        conn.execute_batch("BEGIN IMMEDIATE;")
            .map_err(|e| KurultaiError::Store(format!("begin delete_source: {e}")))?;

        let result = (|| {
            // Collect rowids + ids first
            let mut stmt = conn
                .prepare("SELECT rowid, id FROM knowledge_atoms WHERE source = ?1")
                .map_err(|e| KurultaiError::Store(format!("delete_source select: {e}")))?;
            let pairs: Vec<(i64, String)> = stmt
                .query_map([source], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|e| KurultaiError::Store(format!("delete_source map: {e}")))?
                .collect::<std::result::Result<_, _>>()
                .map_err(|e| KurultaiError::Store(format!("delete_source collect: {e}")))?;

            for (rowid, id) in &pairs {
                conn.execute("DELETE FROM atoms_fts WHERE id = ?1", [id])
                    .map_err(|e| KurultaiError::Store(format!("delete fts: {e}")))?;
                conn.execute("DELETE FROM atoms_vec WHERE rowid = ?1", [rowid])
                    .map_err(|e| KurultaiError::Store(format!("delete vec: {e}")))?;
            }

            conn.execute("DELETE FROM knowledge_atoms WHERE source = ?1", [source])
                .map_err(|e| KurultaiError::Store(format!("delete_source failed: {e}")))?;

            // Clean up merge_candidates referencing deleted atoms.
            for (_, id) in &pairs {
                conn.execute(
                    "DELETE FROM merge_candidates WHERE atom_a = ?1 OR atom_b = ?1",
                    [id],
                )
                .map_err(|e| KurultaiError::Store(format!("delete merge_candidates: {e}")))?;
            }
            Ok(())
        })();

        match result {
            Ok(()) => {
                conn.execute_batch("COMMIT;")
                    .map_err(|e| KurultaiError::Store(format!("commit delete_source: {e}")))?;
                self.bump_atom_epoch();
                tracing::debug!(source, "deleted atoms for source");
                Ok(())
            }
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK;");
                Err(e)
            }
        }
    }

    async fn replace_source(&self, source: &str, replacement: &Replacement<'_>) -> Result<()> {
        let atoms = replacement_set(source, replacement.atoms)?;
        // Compare outside the write lock, which other processes wait on.
        let changed = Self::changed_rows(&*self.read()?, &atoms)?;
        let conn = self.lock()?;
        let locked = std::time::Instant::now();
        // Rolls back when dropped without a commit, including on unwind.
        let tx =
            rusqlite::Transaction::new_unchecked(&conn, rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| KurultaiError::Store(format!("begin replace_source: {e}")))?;
        let (written, meta_touched) =
            Self::replace_source_in_tx(&tx, source, &atoms, &changed, replacement, self.embed_dim)?;
        tx.commit()
            .map_err(|e| KurultaiError::Store(format!("commit replace_source: {e}")))?;
        if written > 0 || meta_touched > 0 {
            self.bump_atom_epoch();
        }
        tracing::debug!(
            source,
            atoms = atoms.len(),
            written,
            meta_touched,
            locked_ms = locked.elapsed().as_millis() as u64,
            "source replaced"
        );
        Ok(())
    }

    async fn embedded_inputs(&self, source: &str) -> Result<HashMap<String, (String, String)>> {
        let conn = self.read()?;
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("embedded_inputs: {e}"));
        let embedded = vector_rowids(&conn).map_err(fail)?;
        let mut stmt = conn
            .prepare(
                "SELECT rowid, id, embed_input_hash, embed_model FROM knowledge_atoms
                 WHERE source = ?1 AND embed_input_hash IS NOT NULL AND embed_model IS NOT NULL",
            )
            .map_err(fail)?;
        let mut rows = stmt.query([source]).map_err(fail)?;
        let mut out = HashMap::new();
        while let Some(row) = rows.next().map_err(fail)? {
            if embedded.contains(&row.get::<_, i64>(0).map_err(fail)?) {
                out.insert(
                    row.get(1).map_err(fail)?,
                    (row.get(2).map_err(fail)?, row.get(3).map_err(fail)?),
                );
            }
        }
        Ok(out)
    }

    async fn trusted_by_content_hash(&self, content_hash: &str) -> Result<Vec<(String, String)>> {
        let conn = self.read()?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT id, source FROM knowledge_atoms
                 WHERE content_hash = ?1 AND {TRUSTED_HOLDER}
                 ORDER BY indexed_at, id"
            ))
            .map_err(|e| KurultaiError::Store(format!("trusted_by_content_hash: {e}")))?;
        let rows = stmt
            .query_map([content_hash], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| KurultaiError::Store(format!("trusted_by_content_hash: {e}")))?
            .collect::<std::result::Result<_, _>>()
            .map_err(|e| KurultaiError::Store(format!("trusted_by_content_hash: {e}")))?;
        Ok(rows)
    }

    async fn count(&self) -> Result<u64> {
        let conn = self.read()?;
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM knowledge_atoms", [], |row| row.get(0))
            .map_err(|e| KurultaiError::Store(format!("count failed: {e}")))?;
        Ok(count as u64)
    }

    async fn get_by_source_id(
        &self,
        source: &str,
        source_id: &str,
    ) -> Result<Option<KnowledgeAtom>> {
        self.get_by_source_id_scoped(source, source_id, &SearchFilter::default())
            .await
    }

    async fn get_by_source_id_scoped(
        &self,
        source: &str,
        source_id: &str,
        filter: &SearchFilter,
    ) -> Result<Option<KnowledgeAtom>> {
        let conn = self.read()?;
        load_atom_by_source_id(&conn, source, source_id, filter.hub_team_scope())
    }

    async fn get_by_chunk_meta(
        &self,
        source: &str,
        rel_path: &str,
        chunk_index: u32,
    ) -> Result<Option<KnowledgeAtom>> {
        self.get_by_chunk_meta_scoped(source, rel_path, chunk_index, &SearchFilter::default())
            .await
    }

    async fn get_by_chunk_meta_scoped(
        &self,
        source: &str,
        rel_path: &str,
        chunk_index: u32,
        filter: &SearchFilter,
    ) -> Result<Option<KnowledgeAtom>> {
        let conn = self.read()?;
        let sql = chunk_meta_sql();
        conn.query_row(
            &sql,
            params![
                source,
                rel_path,
                chunk_index as i64,
                filter.hub_team_scope()
            ],
            row_to_atom,
        )
        .optional()
        .map_err(|e| KurultaiError::Store(format!("get_by_chunk_meta: {e}")))
    }

    async fn get_chunk_neighbors(
        &self,
        requests: &[ChunkNeighborRequest],
        filter: &SearchFilter,
    ) -> Result<HashMap<(String, ChunkNeighborDirection), KnowledgeAtom>> {
        #[cfg(test)]
        self.neighbor_batch_calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut out = HashMap::new();
        let groups = group_chunk_neighbor_requests(requests);
        if groups.is_empty() {
            return Ok(out);
        }
        let conn = self.read()?;
        for ((source, rel_path), group) in groups {
            let indices: BTreeSet<u32> = group.iter().map(|req| req.chunk_index).collect();
            let indices: Vec<u32> = indices.into_iter().collect();
            let mut by_index: HashMap<u32, KnowledgeAtom> = HashMap::new();
            for chunk in indices.chunks(IN_CHUNK) {
                let sql = chunk_neighbors_sql(chunk.len());
                let mut binds: Vec<rusqlite::types::Value> = Vec::with_capacity(chunk.len() + 4);
                binds.push(rusqlite::types::Value::Text(source.to_string()));
                binds.push(rusqlite::types::Value::Text(rel_path.to_string()));
                binds.extend(
                    chunk
                        .iter()
                        .map(|idx| rusqlite::types::Value::Integer(*idx as i64)),
                );
                binds.push(match filter.hub_team_scope() {
                    Some(team) => rusqlite::types::Value::Text(team.to_string()),
                    None => rusqlite::types::Value::Null,
                });
                let mut stmt = conn.prepare(&sql).map_err(|e| {
                    KurultaiError::Store(format!("get_chunk_neighbors prepare: {e}"))
                })?;
                let rows = stmt
                    .query_map(rusqlite::params_from_iter(binds.iter()), |row| {
                        Ok((row_to_atom(row)?, row.get::<_, i64>("matched_chunk_index")?))
                    })
                    .map_err(|e| KurultaiError::Store(format!("get_chunk_neighbors query: {e}")))?;
                for row in rows {
                    let (atom, matched) = row.map_err(|e| {
                        KurultaiError::Store(format!("get_chunk_neighbors row: {e}"))
                    })?;
                    if let Ok(idx) = u32::try_from(matched) {
                        by_index.entry(idx).or_insert(atom);
                    }
                }
            }
            add_neighbor_matches(&group, &by_index, &mut out);
        }
        Ok(out)
    }

    async fn has_fresh_embedding(
        &self,
        id: &str,
        content_hash: &str,
        input_hash: &str,
    ) -> Result<bool> {
        let conn = self.lock()?;
        let found: Option<i64> = conn
            .query_row(
                r#"
                SELECT 1
                FROM knowledge_atoms a
                JOIN atoms_vec v ON v.rowid = a.rowid
                WHERE a.id = ?1 AND a.content_hash = ?2
                  AND (a.embed_input_hash IS NULL OR a.embed_input_hash = ?3)
                LIMIT 1
                "#,
                params![id, content_hash, input_hash],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| KurultaiError::Store(format!("has_fresh_embedding: {e}")))?;
        Ok(found.is_some())
    }

    async fn db_page(&self, browse: &DbBrowse) -> Result<(Vec<serde_json::Value>, u64)> {
        self.db_page_sync(browse)
    }

    async fn db_sources(&self) -> Result<Vec<String>> {
        self.db_sources_sync()
    }

    async fn source_chunks(
        &self,
        source: &str,
        id_range: Option<(&str, &str)>,
    ) -> Result<Vec<SourceChunk>> {
        let conn = self.read()?;
        let err = |e: rusqlite::Error| KurultaiError::Store(format!("source_chunks: {e}"));
        // A separate clause, not `?2 IS NULL OR ...`, so idx_atoms_source_id
        // can seek to the range.
        let mut binds = vec![source];
        let range_sql = match id_range {
            Some((start, end)) => {
                binds.extend([start, end]);
                "AND source_id >= ?2 AND source_id < ?3"
            }
            None => "",
        };
        let sql = format!(
            "SELECT id, source_id, title, length(CAST(content AS BLOB)), trust_lane, \
             indexed_at FROM knowledge_atoms \
             WHERE source = ?1 {range_sql} AND superseded_at IS NULL"
        );
        let mut stmt = conn.prepare(&sql).map_err(err)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(binds), |r| {
                Ok(SourceChunk {
                    id: r.get(0)?,
                    source_id: r.get(1)?,
                    title: r.get(2)?,
                    bytes: r.get::<_, i64>(3)?.max(0) as u64,
                    trust_lane: TrustLane::parse(&r.get::<_, String>(4)?),
                    indexed_at: parse_dt(&r.get::<_, String>(5)?),
                })
            })
            .map_err(err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)
    }

    async fn list_atoms(&self, limit: usize, filter: SearchFilter) -> Result<Vec<KnowledgeAtom>> {
        self.list_atoms_sync(limit, filter)
    }

    async fn list_atoms_visible(
        &self,
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<KnowledgeAtom>> {
        self.list_atoms_visible_sync(limit, filter)
    }

    async fn find_atoms_by_source_id_patterns(
        &self,
        patterns: &[&str],
    ) -> Result<Vec<KnowledgeAtom>> {
        if patterns.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.read()?;
        let placeholders = patterns
            .iter()
            .enumerate()
            .map(|(i, _)| format!("source_id LIKE ?{}", i + 1))
            .collect::<Vec<_>>()
            .join(" OR ");
        let sql = format!(
            "SELECT {} FROM knowledge_atoms WHERE {}",
            ATOM_COLUMNS, placeholders
        );
        let mut stmt = conn.prepare(&sql).map_err(|e| {
            KurultaiError::Store(format!("find_atoms_by_source_id_patterns prepare: {e}"))
        })?;
        let params: Vec<&dyn rusqlite::ToSql> =
            patterns.iter().map(|p| p as &dyn rusqlite::ToSql).collect();
        let atoms = stmt
            .query_map(params.as_slice(), row_to_atom)
            .map_err(|e| {
                KurultaiError::Store(format!("find_atoms_by_source_id_patterns query: {e}"))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| {
                KurultaiError::Store(format!("find_atoms_by_source_id_patterns collect: {e}"))
            })?;
        Ok(atoms)
    }

    async fn get(&self, id: &str) -> Result<Option<KnowledgeAtom>> {
        let conn = self.read()?;
        load_atom_by_id(&conn, id)
    }

    async fn delete_atom(&self, id: &str) -> Result<()> {
        let conn = self.lock()?;
        conn.execute_batch("BEGIN IMMEDIATE;")
            .map_err(|e| KurultaiError::Store(format!("begin delete_atom: {e}")))?;

        let result = (|| {
            let rowid: Option<i64> = conn
                .query_row(
                    "SELECT rowid FROM knowledge_atoms WHERE id = ?1",
                    [id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| KurultaiError::Store(format!("delete_atom rowid: {e}")))?;
            let Some(rowid) = rowid else {
                return Ok(());
            };
            conn.execute("DELETE FROM atoms_fts WHERE id = ?1", [id])
                .map_err(|e| KurultaiError::Store(format!("delete_atom fts: {e}")))?;
            conn.execute("DELETE FROM atoms_vec WHERE rowid = ?1", [rowid])
                .map_err(|e| KurultaiError::Store(format!("delete_atom vec: {e}")))?;
            conn.execute("DELETE FROM knowledge_atoms WHERE id = ?1", [id])
                .map_err(|e| KurultaiError::Store(format!("delete_atom: {e}")))?;
            Ok(())
        })();

        match result {
            Ok(()) => {
                conn.execute_batch("COMMIT;")
                    .map_err(|e| KurultaiError::Store(format!("commit delete_atom: {e}")))?;
                self.bump_atom_epoch();
                Ok(())
            }
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK;");
                Err(e)
            }
        }
    }

    async fn upsert_multivecs(&self, atom_id: &str, vecs: &[Vec<f32>]) -> Result<()> {
        let conn = self.lock()?;
        migrations::ensure_multivec_table(&conn)?;
        conn.execute_batch("BEGIN IMMEDIATE;")
            .map_err(|e| KurultaiError::Store(format!("begin multivecs: {e}")))?;
        let result = (|| {
            conn.execute("DELETE FROM atoms_multivec WHERE atom_id = ?1", [atom_id])
                .map_err(|e| KurultaiError::Store(format!("clear multivecs: {e}")))?;
            if vecs.is_empty() {
                return Ok(());
            }
            let mut stmt = conn
                .prepare("INSERT INTO atoms_multivec (atom_id, token_idx, vec) VALUES (?1, ?2, ?3)")
                .map_err(|e| KurultaiError::Store(format!("multivec prepare: {e}")))?;
            for (idx, v) in vecs.iter().enumerate() {
                let mut blob = Vec::with_capacity(v.len() * 4);
                for x in v {
                    blob.extend_from_slice(&x.to_le_bytes());
                }
                stmt.execute(rusqlite::params![atom_id, idx as i64, blob])
                    .map_err(|e| KurultaiError::Store(format!("multivec insert: {e}")))?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                conn.execute_batch("COMMIT;")
                    .map_err(|e| KurultaiError::Store(format!("commit multivecs: {e}")))?;
                Ok(())
            }
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK;");
                Err(e)
            }
        }
    }

    async fn get_multivecs(
        &self,
        ids: &[String],
    ) -> Result<std::collections::HashMap<String, Vec<Vec<f32>>>> {
        use std::collections::HashMap;
        let mut out: HashMap<String, Vec<Vec<f32>>> = HashMap::new();
        if ids.is_empty() {
            return Ok(out);
        }
        let conn = self.read()?;
        let exists: bool = conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='atoms_multivec'",
                [],
                |_| Ok(true),
            )
            .optional()
            .map_err(|e| KurultaiError::Store(format!("multivec table check: {e}")))?
            .unwrap_or(false);
        if !exists {
            return Ok(out);
        }
        let mut stmt = conn
            .prepare(
                "SELECT atom_id, token_idx, vec FROM atoms_multivec
                 WHERE atom_id = ?1 ORDER BY token_idx",
            )
            .map_err(|e| KurultaiError::Store(format!("multivec prepare: {e}")))?;
        for id in ids {
            let rows = stmt
                .query_map([id.as_str()], |r| {
                    let blob: Vec<u8> = r.get(2)?;
                    Ok(blob)
                })
                .map_err(|e| KurultaiError::Store(format!("multivec query: {e}")))?;
            let mut mat = Vec::new();
            for row in rows {
                let blob = row.map_err(|e| KurultaiError::Store(format!("multivec row: {e}")))?;
                let mut v = Vec::with_capacity(blob.len() / 4);
                for chunk in blob.as_chunks::<4>().0 {
                    v.push(f32::from_le_bytes(*chunk));
                }
                mat.push(v);
            }
            if !mat.is_empty() {
                out.insert(id.clone(), mat);
            }
        }
        Ok(out)
    }

    async fn mark_superseded(&self, ids: &[String], by_id: &str, ts: DateTime<Utc>) -> Result<u64> {
        if ids.is_empty() {
            return Ok(0);
        }
        let conn = self.lock()?;
        let mut marked = 0u64;
        let mut stmt = conn
            .prepare(
                "UPDATE knowledge_atoms SET superseded_at = ?1, superseded_by = ?2
                 WHERE id = ?3 AND superseded_at IS NULL
                   AND NOT EXISTS (SELECT 1 FROM atom_pending_removal WHERE atom_id = ?2)",
            )
            .map_err(|e| KurultaiError::Store(format!("mark_superseded prepare: {e}")))?;
        for id in ids {
            if id == by_id {
                continue; // never self-supersede
            }
            marked += stmt
                .execute(params![ts.to_rfc3339(), by_id, id])
                .map_err(|e| KurultaiError::Store(format!("mark_superseded {id}: {e}")))?
                as u64;
        }
        drop(stmt);
        if marked > 0 {
            self.bump_atom_epoch();
        }
        Ok(marked)
    }

    async fn mark_pending_removal(&self, ids: &[String], ts: DateTime<Utc>) -> Result<u64> {
        if ids.is_empty() {
            return Ok(0);
        }
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("mark_pending_removal: {e}"));
        let conn = self.lock()?;
        // Rolls back when dropped without a commit.
        let tx =
            rusqlite::Transaction::new_unchecked(&conn, rusqlite::TransactionBehavior::Immediate)
                .map_err(fail)?;
        let mut recorded = 0u64;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO atom_pending_removal
                         (atom_id, first_missing_at, scans, last_scan_at)
                     SELECT id, ?1, 1, ?1 FROM knowledge_atoms WHERE id = ?2
                     ON CONFLICT(atom_id) DO UPDATE SET
                         scans = scans + (COALESCE(last_scan_at, '') < excluded.last_scan_at),
                         last_scan_at =
                             MAX(COALESCE(last_scan_at, ''), excluded.last_scan_at)",
                )
                .map_err(fail)?;
            for id in ids {
                recorded += stmt.execute(params![ts.to_rfc3339(), id]).map_err(fail)? as u64;
            }
        }
        tx.execute(
            "UPDATE knowledge_atoms SET superseded_at = NULL, superseded_by = NULL
             WHERE superseded_by IN (SELECT atom_id FROM atom_pending_removal)
               AND id NOT IN (SELECT atom_id FROM atom_pending_removal)",
            [],
        )
        .map_err(fail)?;
        tx.commit().map_err(fail)?;
        self.bump_atom_epoch();
        Ok(recorded)
    }

    async fn source_rows(&self, source: &str) -> Result<Vec<SourceRow>> {
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("source_rows: {e}"));
        let conn = self.read()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, json_extract(metadata_json, '$.rel_path'), indexed_at,
                        json_extract(metadata_json, '$.reconcile_restored') IS NOT NULL
                 FROM knowledge_atoms WHERE source = ?1",
            )
            .map_err(fail)?;
        let rows = stmt
            .query_map([source], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, bool>(3)?,
                ))
            })
            .map_err(fail)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, rel_path, indexed_at, restored) = row.map_err(fail)?;
            out.push(SourceRow {
                id,
                rel_path,
                // Unreadable reads as now, which leaves the row alone.
                indexed_at: parse_dt(&indexed_at),
                restored,
            });
        }
        Ok(out)
    }

    async fn clear_pending_removal(&self, ids: &[String]) -> Result<Vec<String>> {
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("clear_pending_removal: {e}"));
        // No write lock unless one of `ids` is pending.
        let pending = self.pending_removal_ids().await?;
        let ids: Vec<&String> = ids.iter().filter(|id| pending.contains(*id)).collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.lock()?;
        let tx =
            rusqlite::Transaction::new_unchecked(&conn, rusqlite::TransactionBehavior::Immediate)
                .map_err(fail)?;
        let mut cleared = Vec::new();
        for chunk in ids.chunks(IN_CHUNK) {
            let mut stmt = tx
                .prepare_cached(&format!(
                    "DELETE FROM atom_pending_removal WHERE atom_id IN ({}) RETURNING atom_id",
                    Self::placeholders(chunk.len())
                ))
                .map_err(fail)?;
            let rows = stmt
                .query_map(rusqlite::params_from_iter(chunk), |r| r.get(0))
                .map_err(fail)?;
            for row in rows {
                cleared.push(row.map_err(fail)?);
            }
        }
        if !cleared.is_empty() {
            tx.commit().map_err(fail)?;
            self.bump_atom_epoch();
        }
        Ok(cleared)
    }

    async fn clear_dangling_marks(&self, ids: &[String]) -> Result<()> {
        let conn = self.lock()?;
        for id in ids {
            conn.execute(
                "UPDATE knowledge_atoms SET superseded_at = NULL, superseded_by = NULL
                 WHERE id = ?1 AND superseded_by IS NOT NULL
                   AND superseded_by NOT IN (SELECT id FROM knowledge_atoms)",
                [id],
            )
            .map_err(|e| KurultaiError::Store(format!("clear_dangling_marks: {e}")))?;
        }
        self.bump_atom_epoch();
        Ok(())
    }

    async fn pending_due(&self, ids: &[String], now: DateTime<Utc>) -> Result<Vec<DueRemoval>> {
        let conn = self.read()?;
        let mut due = Vec::new();
        for id in ids {
            due.extend(due_removal(&conn, id, now)?.map(|d| d.0));
        }
        Ok(due)
    }

    async fn duplicate_quarantined(&self, content_hash: &str) -> Result<Vec<String>> {
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("duplicate_quarantined: {e}"));
        let conn = self.read()?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT id FROM knowledge_atoms
                 WHERE content_hash = ?1 AND {DUPLICATE_QUARANTINED} ORDER BY indexed_at, id"
            ))
            .map_err(fail)?;
        let ids = stmt
            .query_map([content_hash], |r| r.get(0))
            .map_err(fail)?
            .collect::<std::result::Result<_, _>>()
            .map_err(fail)?;
        Ok(ids)
    }

    async fn archive_pending(&self, ids: &[String], now: DateTime<Utc>) -> Result<Vec<String>> {
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("archive_pending: {e}"));
        let conn = self.lock()?;
        // Rolls back when dropped without a commit.
        let tx =
            rusqlite::Transaction::new_unchecked(&conn, rusqlite::TransactionBehavior::Immediate)
                .map_err(fail)?;
        let mut moved = Vec::new();
        for id in ids {
            if let Some((_, detail)) = due_removal(&tx, id, now)? {
                archive_atom(&tx, id, now, &detail)?;
                moved.push(id.clone());
            }
        }
        tx.commit().map_err(fail)?;
        if !moved.is_empty() {
            self.bump_atom_epoch();
        }
        Ok(moved)
    }

    async fn restore_archived(&self, id: &str) -> Result<bool> {
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("restore_archived: {e}"));
        let conn = self.lock()?;
        let tx =
            rusqlite::Transaction::new_unchecked(&conn, rusqlite::TransactionBehavior::Immediate)
                .map_err(fail)?;
        if !restore_atom(&tx, id, self.embed_dim)? {
            return Ok(false);
        }
        tx.commit().map_err(fail)?;
        self.bump_atom_epoch();
        Ok(true)
    }

    async fn expire_archive(&self, before: DateTime<Utc>) -> Result<u64> {
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("expire_archive: {e}"));
        let before = before.to_rfc3339();
        let any: bool = self
            .read()?
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM atom_archive WHERE archived_at < ?1)",
                [&before],
                |r| r.get(0),
            )
            .map_err(fail)?;
        if !any {
            return Ok(0);
        }
        let dropped = self
            .lock()?
            .execute("DELETE FROM atom_archive WHERE archived_at < ?1", [&before])
            .map_err(fail)?;
        Ok(dropped as u64)
    }

    async fn record_reconcile_status(&self, source: &str, report: &str) -> Result<()> {
        let conn = self.lock()?;
        migrations::meta_set(&conn, &reconcile_status_key(source), report)
    }

    async fn reconcile_status(&self, source: &str) -> Result<Option<String>> {
        let conn = self.read()?;
        migrations::meta_get(&conn, &reconcile_status_key(source))
    }

    async fn clear_scan_root(&self, source: &str) -> Result<bool> {
        let dropped = self
            .lock()?
            .execute(
                "DELETE FROM store_meta WHERE key = ?1",
                [scan_root_key(source)],
            )
            .map_err(|e| KurultaiError::Store(format!("clear_scan_root: {e}")))?;
        Ok(dropped > 0)
    }

    async fn list_archived(&self, source: Option<&str>) -> Result<Vec<ArchivedAtom>> {
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("list_archived: {e}"));
        let conn = self.read()?;
        let mut stmt = conn
            .prepare(
                "SELECT atom_id, source, archived_at,
                        COALESCE(json_extract(row_json, '$.title'), ''),
                        json_extract(json_extract(row_json, '$.metadata_json'), '$.rel_path')
                 FROM atom_archive WHERE ?1 IS NULL OR source = ?1
                 ORDER BY archived_at DESC, atom_id",
            )
            .map_err(fail)?;
        let rows = stmt
            .query_map([source], |r| {
                Ok(ArchivedAtom {
                    id: r.get(0)?,
                    source: r.get(1)?,
                    archived_at: r.get(2)?,
                    title: r.get(3)?,
                    rel_path: r.get(4)?,
                })
            })
            .map_err(fail)?
            .collect::<std::result::Result<_, _>>()
            .map_err(fail)?;
        Ok(rows)
    }

    async fn drop_restored(&self, id: &str, now: DateTime<Utc>) -> Result<bool> {
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("drop_restored: {e}"));
        let conn = self.lock()?;
        let tx =
            rusqlite::Transaction::new_unchecked(&conn, rusqlite::TransactionBehavior::Immediate)
                .map_err(fail)?;
        let row: Option<(String, Option<String>)> = tx
            .query_row(
                &format!(
                    "SELECT source, json_extract(metadata_json, '$.rel_path')
                     FROM knowledge_atoms WHERE id = ?1
                       AND json_extract(metadata_json, '$.{RESTORED_KEY}') IS NOT NULL"
                ),
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(fail)?;
        let Some((source, rel_path)) = row else {
            return Ok(false);
        };
        let detail = serde_json::json!({
            "source": source,
            "rel_path": rel_path,
            "reason": "drop_restored",
        });
        tx.execute(
            "UPDATE knowledge_atoms SET superseded_at = NULL, superseded_by = NULL
             WHERE superseded_by = ?1
               AND id NOT IN (SELECT atom_id FROM atom_pending_removal)",
            [id],
        )
        .map_err(fail)?;
        archive_atom(&tx, id, now, &detail)?;
        tx.commit().map_err(fail)?;
        self.bump_atom_epoch();
        Ok(true)
    }

    async fn reconcile_counts(&self, source: &str) -> Result<(u64, u64)> {
        let (pending, archived): (i64, i64) = self
            .read()?
            .query_row(
                "SELECT
                    (SELECT COUNT(*) FROM atom_pending_removal p
                       JOIN knowledge_atoms a ON a.id = p.atom_id WHERE a.source = ?1),
                    (SELECT COUNT(*) FROM atom_archive WHERE source = ?1)",
                [source],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| KurultaiError::Store(format!("reconcile_counts: {e}")))?;
        Ok((pending as u64, archived as u64))
    }

    async fn pending_would_purge(&self, ids: &[String], now: DateTime<Utc>) -> Result<u64> {
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("pending_would_purge: {e}"));
        let cutoff = (now - chrono::Duration::hours(PURGE_MIN_AGE_HOURS)).to_rfc3339();
        let now = now.to_rfc3339();
        let conn = self.read()?;
        let mut due = 0i64;
        for chunk in ids.chunks(IN_CHUNK) {
            let mut stmt = conn
                .prepare_cached(&format!(
                    "SELECT COUNT(*) FROM atom_pending_removal
                     WHERE first_missing_at <= ?
                       AND scans + (COALESCE(last_scan_at, '') < ?) >= ?
                       AND atom_id IN ({})",
                    Self::placeholders(chunk.len())
                ))
                .map_err(fail)?;
            let values = [&cutoff as &dyn rusqlite::ToSql, &now, &PURGE_MIN_SCANS]
                .into_iter()
                .chain(chunk.iter().map(|id| id as &dyn rusqlite::ToSql));
            due += stmt
                .query_row(rusqlite::params_from_iter(values), |r| r.get::<_, i64>(0))
                .map_err(fail)?;
        }
        Ok(due as u64)
    }

    async fn record_reconcile_kept(&self, source: &str, paths: &str) -> Result<()> {
        let conn = self.lock()?;
        migrations::meta_set(&conn, &reconcile_kept_key(source), paths)
    }

    async fn reconcile_kept(&self, source: &str) -> Result<Option<String>> {
        let conn = self.read()?;
        migrations::meta_get(&conn, &reconcile_kept_key(source))
    }

    async fn gate_standing(&self, source: &str) -> Result<HashMap<String, GateStanding>> {
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("gate_standing: {e}"));
        let conn = self.read()?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {GATE_STANDING_COLUMNS} FROM knowledge_atoms WHERE source = ?1"
            ))
            .map_err(fail)?;
        let rows = stmt
            .query_map([source], |r| {
                let standing = GateStanding {
                    superseded: r.get(1)?,
                    trusted_since: r.get(2)?,
                    content_hash: r.get(3)?,
                };
                Ok((r.get(0)?, standing))
            })
            .map_err(fail)?
            .collect::<std::result::Result<_, _>>()
            .map_err(fail)?;
        Ok(rows)
    }

    async fn pending_removal_ids(&self) -> Result<HashSet<String>> {
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("pending_removal_ids: {e}"));
        let conn = self.read()?;
        let mut stmt = conn
            .prepare("SELECT atom_id FROM atom_pending_removal")
            .map_err(fail)?;
        let ids = stmt
            .query_map([], |r| r.get(0))
            .map_err(fail)?
            .collect::<std::result::Result<_, _>>()
            .map_err(fail)?;
        Ok(ids)
    }

    async fn pending_removal_ids_for(&self, source: &str) -> Result<HashSet<String>> {
        let fail =
            |e: rusqlite::Error| KurultaiError::Store(format!("pending_removal_ids_for: {e}"));
        let conn = self.read()?;
        // From the pending side, which is nearly always empty.
        let mut stmt = conn
            .prepare(
                "SELECT p.atom_id FROM atom_pending_removal p
                 CROSS JOIN knowledge_atoms a ON a.id = p.atom_id WHERE a.source = ?1",
            )
            .map_err(fail)?;
        let ids = stmt
            .query_map([source], |r| r.get(0))
            .map_err(fail)?
            .collect::<std::result::Result<_, _>>()
            .map_err(fail)?;
        Ok(ids)
    }

    async fn duplicate_content_groups(&self) -> Result<Vec<(String, Vec<String>)>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT content_hash, id FROM knowledge_atoms
                 WHERE {TRUSTED_HOLDER}
                   AND source NOT LIKE 'collection:%'
                   AND content_hash IS NOT NULL AND content_hash != ''
                   AND content_hash IN (
                       SELECT content_hash FROM knowledge_atoms
                       WHERE {TRUSTED_HOLDER}
                         AND source NOT LIKE 'collection:%'
                         AND content_hash IS NOT NULL AND content_hash != ''
                       GROUP BY content_hash HAVING COUNT(*) > 1
                   )
                 ORDER BY content_hash, indexed_at, id"
            ))
            .map_err(|e| KurultaiError::Store(format!("dup_groups prepare: {e}")))?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| KurultaiError::Store(format!("dup_groups query: {e}")))?;
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        for row in rows {
            let (hash, id) =
                row.map_err(|e| KurultaiError::Store(format!("dup_groups row: {e}")))?;
            match groups.last_mut() {
                Some((h, ids)) if *h == hash => ids.push(id),
                _ => groups.push((hash, vec![id])),
            }
        }
        Ok(groups)
    }

    async fn prune_stale_ontology(&self) -> Result<(u64, u64)> {
        let conn = self.lock()?;
        let links =
            conn.execute(
                "DELETE FROM ontology_links
                 WHERE from_id NOT IN (SELECT id FROM ontology_entities)
                    OR to_id NOT IN (SELECT id FROM ontology_entities)",
                [],
            )
            .map_err(|e| KurultaiError::Store(format!("prune links: {e}")))? as u64;
        let entities =
            conn.execute(
                "DELETE FROM ontology_entities
                 WHERE atom_id IS NOT NULL
                   AND atom_id NOT IN (SELECT id FROM knowledge_atoms)",
                [],
            )
            .map_err(|e| KurultaiError::Store(format!("prune entities: {e}")))? as u64;
        Ok((links, entities))
    }

    async fn apply_auto_merge(
        &self,
        survivor: &KnowledgeAtom,
        loser_id: &str,
        audit_detail: &serde_json::Value,
    ) -> Result<()> {
        let conn = self.lock()?;
        conn.execute_batch("BEGIN IMMEDIATE;")
            .map_err(|e| KurultaiError::Store(format!("begin apply_auto_merge: {e}")))?;

        let result = (|| {
            Self::upsert_sync(&conn, survivor, self.embed_dim, false)?;

            let rowid: Option<i64> = conn
                .query_row(
                    "SELECT rowid FROM knowledge_atoms WHERE id = ?1",
                    [loser_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| KurultaiError::Store(format!("apply_auto_merge rowid: {e}")))?;
            if let Some(rowid) = rowid {
                conn.execute("DELETE FROM atoms_fts WHERE id = ?1", [loser_id])
                    .map_err(|e| KurultaiError::Store(format!("apply_auto_merge fts: {e}")))?;
                conn.execute("DELETE FROM atoms_vec WHERE rowid = ?1", [rowid])
                    .map_err(|e| KurultaiError::Store(format!("apply_auto_merge vec: {e}")))?;
                conn.execute("DELETE FROM knowledge_atoms WHERE id = ?1", [loser_id])
                    .map_err(|e| KurultaiError::Store(format!("apply_auto_merge delete: {e}")))?;
            }

            let detail_json = audit_detail.to_string();
            conn.execute(
                "INSERT INTO quality_audit (action, atom_id, actor, detail_json) VALUES (?1, ?2, ?3, ?4)",
                params!["auto_merge", survivor.id.as_str(), "near_dupe", detail_json],
            )
            .map_err(|e| KurultaiError::Store(format!("apply_auto_merge audit: {e}")))?;
            Ok(())
        })();

        match result {
            Ok(()) => {
                conn.execute_batch("COMMIT;")
                    .map_err(|e| KurultaiError::Store(format!("commit apply_auto_merge: {e}")))?;
                self.bump_atom_epoch();
                Ok(())
            }
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK;");
                Err(e)
            }
        }
    }

    async fn count_by_lane(&self, lane: TrustLane) -> Result<u64> {
        let conn = self.read()?;
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM knowledge_atoms WHERE trust_lane = ?1",
                [lane.as_str()],
                |row| row.get(0),
            )
            .map_err(|e| KurultaiError::Store(format!("count_by_lane: {e}")))?;
        Ok(count as u64)
    }

    async fn find_trusted_by_content_hash(&self, content_hash: &str) -> Result<Option<String>> {
        let conn = self.read()?;
        conn.query_row(
            &format!(
                "SELECT id FROM knowledge_atoms WHERE content_hash = ?1 AND {TRUSTED_HOLDER}
                 ORDER BY indexed_at, id LIMIT 1"
            ),
            [content_hash],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| KurultaiError::Store(format!("find_trusted_by_content_hash: {e}")))
    }

    async fn set_trust_lane(
        &self,
        id: &str,
        lane: TrustLane,
        quarantine_reason: Option<&str>,
    ) -> Result<()> {
        let conn = self.lock()?;
        let n = conn
            .execute(
                "UPDATE knowledge_atoms SET trust_lane = ?1, quarantine_reason = ?2 WHERE id = ?3",
                params![lane.as_str(), quarantine_reason, id],
            )
            .map_err(|e| KurultaiError::Store(format!("set_trust_lane: {e}")))?;
        if n == 0 {
            return Err(KurultaiError::Store(format!(
                "set_trust_lane: atom not found: {id}"
            )));
        }
        self.bump_atom_epoch();
        Ok(())
    }

    async fn insert_quality_audit(
        &self,
        action: &str,
        atom_id: &str,
        actor: &str,
        detail: &serde_json::Value,
    ) -> Result<()> {
        let conn = self.lock()?;
        let detail_json = detail.to_string();
        conn.execute(
            "INSERT INTO quality_audit (action, atom_id, actor, detail_json) VALUES (?1, ?2, ?3, ?4)",
            params![action, atom_id, actor, detail_json],
        )
        .map_err(|e| KurultaiError::Store(format!("insert_quality_audit: {e}")))?;
        Ok(())
    }

    async fn insert_merge_candidate(
        &self,
        atom_a: &str,
        atom_b: &str,
        reason: &str,
    ) -> Result<bool> {
        let (a, b) = if atom_a <= atom_b {
            (atom_a, atom_b)
        } else {
            (atom_b, atom_a)
        };
        let conn = self.lock()?;
        let n = conn
            .execute(
                r#"
                INSERT OR IGNORE INTO merge_candidates (atom_a, atom_b, reason, status)
                VALUES (?1, ?2, ?3, 'pending')
                "#,
                params![a, b, reason],
            )
            .map_err(|e| KurultaiError::Store(format!("insert_merge_candidate: {e}")))?;
        Ok(n > 0)
    }

    async fn checkpoint_wal(&self) -> Result<()> {
        self.lock()?
            .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))
            .map_err(|e| KurultaiError::Store(format!("wal_checkpoint: {e}")))
    }

    async fn count_merge_candidates_pending(&self) -> Result<u64> {
        let conn = self.read()?;
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM merge_candidates WHERE status = 'pending'",
                [],
                |row| row.get(0),
            )
            .map_err(|e| KurultaiError::Store(format!("count_merge_candidates_pending: {e}")))?;
        Ok(count as u64)
    }

    async fn list_near_dupe_candidates(&self, limit: usize) -> Result<Vec<KnowledgeAtom>> {
        let conn = self.lock()?;
        // Sargable recency: compare indexed_at (RFC3339) to a UTC cutoff string.
        // Quarantine branch is intentionally unbounded in time — near-dupe must see all quarantine.
        let cutoff = (Utc::now() - chrono::Duration::days(1)).to_rfc3339();
        let sql = format!(
            "SELECT {} FROM knowledge_atoms
             WHERE (trust_lane = 'quarantine' OR indexed_at >= ?1)
               AND superseded_at IS NULL
               AND NOT EXISTS (SELECT 1 FROM atom_pending_removal p
                               WHERE p.atom_id = knowledge_atoms.id)
             ORDER BY indexed_at DESC
             LIMIT ?2",
            ATOM_COLUMNS
        );
        let mut stmt = conn
            .prepare(&sql)
            .map_err(|e| KurultaiError::Store(format!("list_near_dupe_candidates prepare: {e}")))?;
        let atoms = stmt
            .query_map(params![cutoff, limit as i64], row_to_atom)
            .map_err(|e| KurultaiError::Store(format!("list_near_dupe_candidates query: {e}")))?;
        atoms
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| KurultaiError::Store(format!("list_near_dupe_candidates collect: {e}")))
    }

    /// Best effort: never waits for a writer, in this process or another. A
    /// touch that cannot be written now goes out with a later one.
    async fn touch_access(&self, id: &str) -> Result<()> {
        let pending = || {
            self.pending_touches
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        {
            let mut queued = pending();
            if queued.len() < MAX_PENDING_TOUCHES || queued.contains_key(id) {
                queued.insert(id.to_string(), Utc::now().to_rfc3339());
            }
        }
        let conn = match self.conn.try_lock() {
            Ok(conn) => conn,
            Err(TryLockError::WouldBlock) => return Ok(()),
            Err(TryLockError::Poisoned(e)) => {
                return Err(KurultaiError::Store(format!("lock poisoned: {e}")))
            }
        };
        let batch = std::mem::take(&mut *pending());
        let fail = |e: rusqlite::Error| KurultaiError::Store(format!("touch_access: {e}"));
        conn.busy_timeout(std::time::Duration::ZERO).map_err(fail)?;
        let written = write_touches(&conn, &batch);
        conn.busy_timeout(std::time::Duration::from_millis(busy_timeout_ms().into()))
            .map_err(fail)?;
        match written {
            Ok(()) => Ok(()),
            Err(e)
                if matches!(
                    e.sqlite_error_code(),
                    Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
                ) =>
            {
                let mut queued = pending();
                for (id, at) in batch {
                    queued.entry(id).or_insert(at);
                }
                Ok(())
            }
            Err(e) => Err(fail(e)),
        }
    }

    async fn count_by_tier(&self, policy: TierPolicy) -> Result<(u64, u64, u64)> {
        let conn = self.read()?;
        let sql = format!(
            "SELECT {} FROM knowledge_atoms WHERE trust_lane = 'trusted'",
            ATOM_COLUMNS
        );
        let mut stmt = conn
            .prepare(&sql)
            .map_err(|e| KurultaiError::Store(format!("count_by_tier prepare: {e}")))?;
        let rows = stmt
            .query_map([], row_to_atom)
            .map_err(|e| KurultaiError::Store(format!("count_by_tier query: {e}")))?;
        let now = Utc::now();
        let mut hot = 0u64;
        let mut warm = 0u64;
        let mut cold = 0u64;
        for row in rows {
            let atom = row.map_err(|e| KurultaiError::Store(format!("count_by_tier row: {e}")))?;
            match classify_atom(&atom, now, &policy) {
                MemoryTier::Hot => hot += 1,
                MemoryTier::Warm => warm += 1,
                MemoryTier::Cold => cold += 1,
            }
        }
        Ok((hot, warm, cold))
    }

    async fn list_graph_nodes(
        &self,
        tier: Option<MemoryTier>,
        limit: usize,
        filter: SearchFilter,
        policy: TierPolicy,
    ) -> Result<Vec<GraphNode>> {
        let conn = self.read()?;
        let mut conditions: Vec<String> = Vec::new();
        if filter.trusted_only {
            conditions.push("trust_lane = 'trusted'".into());
        }
        if filter.source.is_some() {
            conditions.push("source = ?".into());
        }
        if !filter.exclude_sources.is_empty() {
            let placeholders = vec!["?"; filter.exclude_sources.len()].join(", ");
            conditions.push(format!("source NOT IN ({placeholders})"));
        }
        let where_sql = if conditions.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };
        let sql = format!(
            "SELECT {ATOM_COLUMNS} FROM knowledge_atoms {where_sql}
             ORDER BY last_accessed_at DESC LIMIT ?"
        );
        // Over-fetch then filter by tier so hot/warm/cold slices stay accurate.
        let fetch_cap = if tier.is_some() {
            (limit.saturating_mul(8)).max(limit).min(50_000)
        } else {
            limit.min(50_000)
        };
        let mut stmt = conn
            .prepare(&sql)
            .map_err(|e| KurultaiError::Store(format!("list_graph_nodes prepare: {e}")))?;

        let mut binds: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(ref s) = filter.source {
            binds.push(rusqlite::types::Value::Text(s.clone()));
        }
        for s in &filter.exclude_sources {
            binds.push(rusqlite::types::Value::Text(s.clone()));
        }
        binds.push(rusqlite::types::Value::Integer(fetch_cap as i64));

        let rows = stmt
            .query_map(rusqlite::params_from_iter(binds), row_to_atom)
            .map_err(|e| KurultaiError::Store(format!("list_graph_nodes query: {e}")))?;
        let now = Utc::now();
        let mut out = Vec::with_capacity(limit.min(1024));
        for row in rows {
            let atom =
                row.map_err(|e| KurultaiError::Store(format!("list_graph_nodes row: {e}")))?;
            if !filter.atom_visible(&atom) {
                continue;
            }
            let t = classify_atom(&atom, now, &policy);
            if let Some(want) = tier {
                if t != want {
                    continue;
                }
            }
            let include_summary = t == MemoryTier::Hot;
            out.push(GraphNode::from_atom(&atom, t, include_summary));
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    fn atom_epoch(&self) -> u64 {
        self.atom_epoch.load(std::sync::atomic::Ordering::Relaxed)
    }

    // ── Ingestion staging ────────────────────────────────────────────────

    async fn record_ingestion_start(
        &self,
        batch_id: &str,
        source: &str,
        file_path: &str,
    ) -> Result<i64> {
        let conn = self.lock()?;
        Self::record_ingestion_start_sync(&conn, batch_id, source, file_path)
    }

    async fn record_ingestion_finish(
        &self,
        job_id: i64,
        atoms_count: Option<i64>,
        error_message: Option<&str>,
    ) -> Result<()> {
        let conn = self.lock()?;
        Self::record_ingestion_finish_sync(&conn, job_id, atoms_count, error_message)
    }

    async fn list_pending_ingestion_jobs(&self) -> Result<Vec<IngestionJob>> {
        let conn = self.lock()?;
        Self::list_pending_ingestion_jobs_sync(&conn)
    }

    async fn upsert_collection(&self, c: &crate::collections::Collection) -> Result<()> {
        let conn = self.lock()?;
        let schema_json = serde_json::to_string(c)
            .map_err(|e| KurultaiError::Store(format!("collection serialize: {e}")))?;
        conn.execute(
            "INSERT INTO collections (slug, schema_json) VALUES (?1, ?2) \
             ON CONFLICT(slug) DO UPDATE SET schema_json = excluded.schema_json",
            params![c.slug, schema_json],
        )
        .map_err(|e| KurultaiError::Store(format!("upsert_collection: {e}")))?;
        Ok(())
    }

    async fn insert_collection(&self, c: &crate::collections::Collection) -> Result<bool> {
        let conn = self.lock()?;
        let schema_json = serde_json::to_string(c)
            .map_err(|e| KurultaiError::Store(format!("collection serialize: {e}")))?;
        let changed = conn
            .execute(
                "INSERT INTO collections (slug, schema_json) VALUES (?1, ?2) \
                 ON CONFLICT(slug) DO NOTHING",
                params![c.slug, schema_json],
            )
            .map_err(|e| KurultaiError::Store(format!("insert_collection: {e}")))?;
        Ok(changed > 0)
    }

    async fn get_collection(&self, slug: &str) -> Result<Option<crate::collections::Collection>> {
        let conn = self.read()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT schema_json FROM collections WHERE slug = ?1",
                [slug],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| KurultaiError::Store(format!("get_collection: {e}")))?;
        match raw {
            Some(json) => serde_json::from_str(&json)
                .map(Some)
                .map_err(|e| KurultaiError::Store(format!("collection parse: {e}"))),
            None => Ok(None),
        }
    }

    async fn list_collections(&self) -> Result<Vec<crate::collections::Collection>> {
        let conn = self.read()?;
        let mut stmt = conn
            .prepare("SELECT schema_json FROM collections ORDER BY slug ASC")
            .map_err(|e| KurultaiError::Store(format!("list_collections prepare: {e}")))?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| KurultaiError::Store(format!("list_collections query: {e}")))?;
        let mut out = Vec::new();
        for raw in rows {
            let json =
                raw.map_err(|e| KurultaiError::Store(format!("list_collections row: {e}")))?;
            out.push(
                serde_json::from_str(&json)
                    .map_err(|e| KurultaiError::Store(format!("collection parse: {e}")))?,
            );
        }
        Ok(out)
    }

    async fn delete_collection(&self, slug: &str) -> Result<()> {
        let conn = self.lock()?;
        let changed = conn
            .execute("DELETE FROM collections WHERE slug = ?1", [slug])
            .map_err(|e| KurultaiError::Store(format!("delete_collection: {e}")))?;
        if changed == 0 {
            return Err(KurultaiError::Store(format!(
                "delete_collection: '{slug}' not found"
            )));
        }
        Ok(())
    }

    async fn list_atoms_by_source(&self, source: &str, limit: usize) -> Result<Vec<KnowledgeAtom>> {
        let conn = self.read()?;
        let sql = format!(
            "SELECT {} FROM knowledge_atoms WHERE source = ?1 ORDER BY indexed_at DESC LIMIT ?2",
            ATOM_COLUMNS
        );
        let mut stmt = conn
            .prepare(&sql)
            .map_err(|e| KurultaiError::Store(format!("list_atoms_by_source prepare: {e}")))?;
        let atoms = stmt
            .query_map(params![source, limit as i64], row_to_atom)
            .map_err(|e| KurultaiError::Store(format!("list_atoms_by_source query: {e}")))?;
        let atoms = atoms
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| KurultaiError::Store(format!("list_atoms_by_source collect: {e}")))?;
        Ok(atoms)
    }

    async fn scan_root(&self, source: &str) -> Result<Option<String>> {
        let conn = self.read()?;
        migrations::meta_get(&conn, &scan_root_key(source))
    }

    async fn record_scan_root(&self, source: &str, identity: &str) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO store_meta(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO NOTHING",
            [scan_root_key(source).as_str(), identity],
        )
        .map_err(|e| KurultaiError::Store(format!("record_scan_root: {e}")))?;
        Ok(())
    }

    async fn scan_cursor(&self, source: &str) -> Result<Option<String>> {
        let conn = self.read()?;
        migrations::meta_get(&conn, &scan_cursor_key(source))
    }

    async fn record_scan_cursor(&self, source: &str, cursor: &str) -> Result<()> {
        let conn = self.lock()?;
        migrations::meta_set(&conn, &scan_cursor_key(source), cursor)
    }

    async fn scan_processor_scope(&self, source: &str) -> Result<Option<String>> {
        let conn = self.read()?;
        migrations::meta_get(&conn, &scan_processor_scope_key(source))
    }

    async fn record_scan_processor_scope(&self, source: &str, scope: &str) -> Result<()> {
        let conn = self.lock()?;
        migrations::meta_set(&conn, &scan_processor_scope_key(source), scope)
    }

    async fn count_atoms_by_source(&self, source: &str) -> Result<usize> {
        let conn = self.read()?;
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM knowledge_atoms WHERE source = ?1",
                [source],
                |r| r.get(0),
            )
            .map_err(|e| KurultaiError::Store(format!("count_atoms_by_source: {e}")))?;
        Ok(count.max(0) as usize)
    }

    async fn upsert_ontology_entity(&self, e: &OntologyEntity) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            UPSERT_ONTOLOGY_ENTITY_SQL,
            params![
                e.id,
                e.kind,
                e.name,
                e.atom_id,
                ontology_attributes_json(&e.attributes)
            ],
        )
        .map_err(|e| KurultaiError::Store(format!("upsert_ontology_entity: {e}")))?;
        Ok(())
    }

    async fn get_ontology_entity(&self, id: &str) -> Result<Option<OntologyEntity>> {
        let conn = self.read()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, kind, name, atom_id, attributes_json FROM ontology_entities WHERE id = ?1",
            )
            .map_err(|e| KurultaiError::Store(format!("get_ontology_entity prepare: {e}")))?;
        stmt.query_row([id], row_to_ontology_entity)
            .optional()
            .map_err(|e| KurultaiError::Store(format!("get_ontology_entity: {e}")))
    }

    async fn get_ontology_entities(
        &self,
        ids: &[String],
    ) -> Result<HashMap<String, OntologyEntity>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut seen = HashSet::new();
        let unique: Vec<&str> = ids
            .iter()
            .map(String::as_str)
            .filter(|id| seen.insert(*id))
            .collect();
        let conn = self.read()?;
        let mut out = HashMap::new();
        for chunk in unique.chunks(IN_CHUNK) {
            let sql = format!(
                "SELECT id, kind, name, atom_id, attributes_json FROM ontology_entities \
                 WHERE id IN ({})",
                Self::placeholders(chunk.len())
            );
            let mut stmt = conn
                .prepare_cached(&sql)
                .map_err(|e| KurultaiError::Store(format!("get_ontology_entities prepare: {e}")))?;
            let rows = stmt
                .query_map(
                    rusqlite::params_from_iter(chunk.iter().copied()),
                    row_to_ontology_entity,
                )
                .map_err(|e| KurultaiError::Store(format!("get_ontology_entities query: {e}")))?;
            for row in rows {
                let entity = row
                    .map_err(|e| KurultaiError::Store(format!("get_ontology_entities row: {e}")))?;
                out.insert(entity.id.clone(), entity);
            }
        }
        Ok(out)
    }

    async fn upsert_ontology_entities(&self, entities: &[OntologyEntity]) -> Result<()> {
        if entities.is_empty() {
            return Ok(());
        }
        let mut conn = self.lock()?;
        let tx = conn
            .transaction()
            .map_err(|e| KurultaiError::Store(format!("upsert_ontology_entities begin tx: {e}")))?;
        {
            let mut stmt = tx.prepare(UPSERT_ONTOLOGY_ENTITY_SQL).map_err(|e| {
                KurultaiError::Store(format!("upsert_ontology_entities prepare: {e}"))
            })?;
            for e in entities {
                stmt.execute(params![
                    e.id,
                    e.kind,
                    e.name,
                    e.atom_id,
                    ontology_attributes_json(&e.attributes)
                ])
                .map_err(|e| KurultaiError::Store(format!("upsert_ontology_entities: {e}")))?;
            }
        }
        tx.commit()
            .map_err(|e| KurultaiError::Store(format!("upsert_ontology_entities commit: {e}")))?;
        Ok(())
    }

    async fn apply_ontology_graph_if_absent(
        &self,
        entities: &[OntologyEntity],
        links: &[OntologyLink],
    ) -> Result<(usize, usize)> {
        if entities.is_empty() && links.is_empty() {
            return Ok((0, 0));
        }
        let mut conn = self.lock()?;
        let tx = conn.transaction().map_err(|e| {
            KurultaiError::Store(format!("apply_ontology_graph_if_absent begin tx: {e}"))
        })?;
        let mut inserted_entities = 0;
        let mut inserted_links = 0;
        {
            let mut entity_stmt =
                tx.prepare(INSERT_ONTOLOGY_ENTITY_IF_ABSENT_SQL)
                    .map_err(|e| {
                        KurultaiError::Store(format!(
                            "apply_ontology_graph_if_absent entity prepare: {e}"
                        ))
                    })?;
            for e in entities {
                inserted_entities += entity_stmt
                    .execute(params![
                        e.id,
                        e.kind,
                        e.name,
                        e.atom_id,
                        ontology_attributes_json(&e.attributes)
                    ])
                    .map_err(|e| {
                        KurultaiError::Store(format!("apply_ontology_graph_if_absent entity: {e}"))
                    })?;
            }
            let mut link_stmt = tx
                .prepare(INSERT_ONTOLOGY_LINK_IF_ABSENT_SQL)
                .map_err(|e| {
                    KurultaiError::Store(format!(
                        "apply_ontology_graph_if_absent link prepare: {e}"
                    ))
                })?;
            for l in links {
                inserted_links += link_stmt
                    .execute(params![
                        l.id,
                        l.from_id,
                        l.to_id,
                        l.rel.as_str(),
                        l.confidence as f64,
                        l.status,
                        l.actor
                    ])
                    .map_err(|e| {
                        KurultaiError::Store(format!("apply_ontology_graph_if_absent link: {e}"))
                    })?;
            }
        }
        tx.commit().map_err(|e| {
            KurultaiError::Store(format!("apply_ontology_graph_if_absent commit: {e}"))
        })?;
        Ok((inserted_entities, inserted_links))
    }

    async fn list_ontology_entities(&self, limit: usize) -> Result<Vec<OntologyEntity>> {
        let conn = self.read()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, kind, name, atom_id, attributes_json FROM ontology_entities ORDER BY id LIMIT ?1",
            )
            .map_err(|e| KurultaiError::Store(format!("list_ontology_entities prepare: {e}")))?;
        let rows = stmt
            .query_map([limit as i64], row_to_ontology_entity)
            .map_err(|e| KurultaiError::Store(format!("list_ontology_entities query: {e}")))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| KurultaiError::Store(format!("list_ontology_entities collect: {e}")))
    }

    async fn list_ontology_entities_by_kind(
        &self,
        kind: &str,
        limit: usize,
    ) -> Result<Vec<OntologyEntity>> {
        let conn = self.read()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, kind, name, atom_id, attributes_json FROM ontology_entities \
                 WHERE kind = ?1 ORDER BY id LIMIT ?2",
            )
            .map_err(|e| {
                KurultaiError::Store(format!("list_ontology_entities_by_kind prepare: {e}"))
            })?;
        let rows = stmt
            .query_map(params![kind, limit as i64], row_to_ontology_entity)
            .map_err(|e| {
                KurultaiError::Store(format!("list_ontology_entities_by_kind query: {e}"))
            })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| {
                KurultaiError::Store(format!("list_ontology_entities_by_kind collect: {e}"))
            })
    }

    async fn ontology_instance_of_counts(
        &self,
    ) -> Result<std::collections::BTreeMap<String, usize>> {
        let conn = self.read()?;
        let mut stmt = conn
            .prepare(
                "SELECT l.to_id, COUNT(*) AS n FROM ontology_links l \
                 INNER JOIN ontology_entities c ON c.id = l.to_id AND c.kind = 'class' \
                 WHERE l.rel = 'instance_of' AND (l.status IS NULL OR l.status = 'approved') \
                 GROUP BY l.to_id",
            )
            .map_err(|e| {
                KurultaiError::Store(format!("ontology_instance_of_counts prepare: {e}"))
            })?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as usize))
            })
            .map_err(|e| KurultaiError::Store(format!("ontology_instance_of_counts query: {e}")))?;
        let mut out = std::collections::BTreeMap::new();
        for row in rows {
            let (k, v) = row.map_err(|e| {
                KurultaiError::Store(format!("ontology_instance_of_counts row: {e}"))
            })?;
            out.insert(k, v);
        }
        Ok(out)
    }

    async fn list_ontology_instances_of_class(
        &self,
        class_id: &str,
        limit: usize,
    ) -> Result<Vec<OntologyEntity>> {
        let conn = self.read()?;
        let mut stmt = conn
            .prepare(
                "SELECT e.id, e.kind, e.name, e.atom_id, e.attributes_json \
                 FROM ontology_links l \
                 JOIN ontology_entities e ON e.id = l.from_id \
                 WHERE l.rel = 'instance_of' AND l.to_id = ?1 \
                   AND (l.status IS NULL OR l.status = 'approved') \
                 ORDER BY e.id LIMIT ?2",
            )
            .map_err(|e| {
                KurultaiError::Store(format!("list_ontology_instances_of_class prepare: {e}"))
            })?;
        let rows = stmt
            .query_map(params![class_id, limit as i64], row_to_ontology_entity)
            .map_err(|e| {
                KurultaiError::Store(format!("list_ontology_instances_of_class query: {e}"))
            })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| {
                KurultaiError::Store(format!("list_ontology_instances_of_class collect: {e}"))
            })
    }

    async fn upsert_ontology_link(&self, l: &OntologyLink) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            r#"
            INSERT INTO ontology_links (id, from_id, to_id, rel, confidence, status, actor)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(from_id, to_id, rel) DO UPDATE SET
                confidence = excluded.confidence,
                actor = excluded.actor,
                status = excluded.status
            "#,
            params![
                l.id,
                l.from_id,
                l.to_id,
                l.rel.as_str(),
                l.confidence as f64,
                l.status,
                l.actor
            ],
        )
        .map_err(|e| KurultaiError::Store(format!("upsert_ontology_link: {e}")))?;
        Ok(())
    }

    async fn insert_ontology_link_if_absent(&self, l: &OntologyLink) -> Result<bool> {
        let inserted = self
            .lock()?
            .execute(
                INSERT_ONTOLOGY_LINK_IF_ABSENT_SQL,
                params![
                    l.id,
                    l.from_id,
                    l.to_id,
                    l.rel.as_str(),
                    l.confidence as f64,
                    l.status,
                    l.actor
                ],
            )
            .map_err(|e| KurultaiError::Store(format!("insert_ontology_link_if_absent: {e}")))?;
        Ok(inserted == 1)
    }

    async fn list_ontology_links(&self, endpoint: Option<&str>) -> Result<Vec<OntologyLink>> {
        let conn = self.read()?;
        let mut out = Vec::new();
        match endpoint {
            None => {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, from_id, to_id, rel, confidence, status, actor FROM ontology_links \
                         WHERE status = 'approved' ORDER BY id",
                    )
                    .map_err(|e| KurultaiError::Store(format!("list_ontology_links prepare: {e}")))?;
                let rows = stmt
                    .query_map([], row_to_ontology_link_raw)
                    .map_err(|e| KurultaiError::Store(format!("list_ontology_links query: {e}")))?;
                for row in rows {
                    let raw = row.map_err(|e| {
                        KurultaiError::Store(format!("list_ontology_links row: {e}"))
                    })?;
                    if let Some(link) = parse_ontology_link(raw) {
                        out.push(link);
                    }
                }
            }
            Some(id) => {
                let mut stmt = conn
                    .prepare(
                        r#"
                        SELECT l.id, l.from_id, l.to_id, l.rel, l.confidence, l.status, l.actor
                        FROM ontology_links l
                        LEFT JOIN ontology_entities e_from ON e_from.id = l.from_id
                        LEFT JOIN ontology_entities e_to ON e_to.id = l.to_id
                        WHERE l.status = 'approved'
                          AND (l.from_id = ?1 OR l.to_id = ?1
                           OR e_from.atom_id = ?1 OR e_to.atom_id = ?1)
                        ORDER BY l.id
                        "#,
                    )
                    .map_err(|e| {
                        KurultaiError::Store(format!("list_ontology_links endpoint prepare: {e}"))
                    })?;
                let rows = stmt
                    .query_map([id], row_to_ontology_link_raw)
                    .map_err(|e| {
                        KurultaiError::Store(format!("list_ontology_links endpoint query: {e}"))
                    })?;
                for row in rows {
                    let raw = row.map_err(|e| {
                        KurultaiError::Store(format!("list_ontology_links endpoint row: {e}"))
                    })?;
                    if let Some(link) = parse_ontology_link(raw) {
                        out.push(link);
                    }
                }
            }
        }
        Ok(out)
    }

    async fn delete_ontology_entity(&self, id: &str) -> Result<()> {
        let mut conn = self.lock()?;
        let tx = conn
            .transaction()
            .map_err(|e| KurultaiError::Store(format!("delete_ontology_entity begin tx: {e}")))?;
        let removed = tx
            .execute("DELETE FROM ontology_entities WHERE id = ?1", params![id])
            .map_err(|e| KurultaiError::Store(format!("delete_ontology_entity: {e}")))?;
        if removed == 0 {
            return Err(KurultaiError::Store(format!(
                "delete_ontology_entity: entity {id} not found"
            )));
        }
        tx.execute(
            "DELETE FROM ontology_links WHERE from_id = ?1 OR to_id = ?1",
            params![id],
        )
        .map_err(|e| KurultaiError::Store(format!("delete_ontology_entity links: {e}")))?;
        tx.commit()
            .map_err(|e| KurultaiError::Store(format!("delete_ontology_entity commit: {e}")))?;
        Ok(())
    }

    async fn delete_ontology_link(&self, id: &str) -> Result<()> {
        let conn = self.lock()?;
        let removed = conn
            .execute("DELETE FROM ontology_links WHERE id = ?1", params![id])
            .map_err(|e| KurultaiError::Store(format!("delete_ontology_link: {e}")))?;
        if removed == 0 {
            return Err(KurultaiError::Store(format!(
                "delete_ontology_link: link {id} not found"
            )));
        }
        Ok(())
    }

    // ── O3: ontology proposals (#118) ─────────────────────────────────────────

    async fn ontology_markers(&self) -> Result<HashMap<String, ClassifiedMarker>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare("SELECT entity_id, content_hash, outcome, atom_id FROM ontology_classified")
            .map_err(|e| KurultaiError::Store(format!("ontology_markers prepare: {e}")))?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ClassifiedMarker {
                    entity_id: r.get(0)?,
                    content_hash: r.get(1)?,
                    outcome: r.get(2)?,
                    atom_id: r.get(3)?,
                })
            })
            .map_err(|e| KurultaiError::Store(format!("ontology_markers query: {e}")))?;
        rows.map(|m| m.map(|m| (m.entity_id.clone(), m)))
            .collect::<std::result::Result<_, _>>()
            .map_err(|e| KurultaiError::Store(format!("ontology_markers collect: {e}")))
    }

    async fn put_ontology_marker(&self, m: &ClassifiedMarker) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO ontology_classified (entity_id, content_hash, outcome, atom_id)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(entity_id) DO UPDATE SET
                content_hash = excluded.content_hash,
                outcome = excluded.outcome,
                atom_id = excluded.atom_id",
            params![m.entity_id, m.content_hash, m.outcome, m.atom_id],
        )
        .map_err(|e| KurultaiError::Store(format!("put_ontology_marker: {e}")))?;
        Ok(())
    }

    async fn delete_ontology_marker(&self, entity_id: &str) -> Result<()> {
        self.lock()?
            .execute(
                "DELETE FROM ontology_classified WHERE entity_id = ?1",
                params![entity_id],
            )
            .map_err(|e| KurultaiError::Store(format!("delete_ontology_marker: {e}")))?;
        Ok(())
    }

    async fn insert_ontology_proposal(&self, p: &OntologyProposal) -> Result<()> {
        self.insert_proposal(p, None).map(drop)
    }

    async fn insert_ontology_proposal_capped(
        &self,
        p: &OntologyProposal,
        max_pending: usize,
    ) -> Result<bool> {
        self.insert_proposal(p, Some(max_pending))
    }

    async fn get_ontology_proposal(&self, id: &str) -> Result<Option<OntologyProposal>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT id, kind, payload_json, status, proposed_by, reason,
                    created_at, decided_by, decided_at, provenance_json
             FROM ontology_proposals WHERE id = ?1",
            [id],
            row_to_ontology_proposal,
        )
        .optional()
        .map_err(|e| KurultaiError::Store(format!("get_ontology_proposal: {e}")))
    }

    async fn list_ontology_proposals(
        &self,
        status: Option<&str>,
        limit: usize,
    ) -> Result<Vec<OntologyProposal>> {
        let conn = self.lock()?;
        let (sql, params): (String, Vec<Box<dyn rusqlite::ToSql>>) = match status {
            Some(s) => (
                "SELECT id, kind, payload_json, status, proposed_by, reason,
                        created_at, decided_by, decided_at, provenance_json
                 FROM ontology_proposals WHERE status = ?1
                 ORDER BY created_at DESC LIMIT ?2"
                    .to_string(),
                vec![Box::new(s.to_string()), Box::new(limit as i64)],
            ),
            None => (
                "SELECT id, kind, payload_json, status, proposed_by, reason,
                        created_at, decided_by, decided_at, provenance_json
                 FROM ontology_proposals
                 ORDER BY created_at DESC LIMIT ?1"
                    .to_string(),
                vec![Box::new(limit as i64)],
            ),
        };
        let mut stmt = conn
            .prepare(&sql)
            .map_err(|e| KurultaiError::Store(format!("list_ontology_proposals prepare: {e}")))?;
        let refs: Vec<&dyn rusqlite::ToSql> = params.iter().map(|p| p.as_ref()).collect();
        let rows = stmt
            .query_map(refs.as_slice(), row_to_ontology_proposal)
            .map_err(|e| KurultaiError::Store(format!("list_ontology_proposals query: {e}")))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| KurultaiError::Store(format!("list_ontology_proposals collect: {e}")))
    }

    async fn has_pending_link_proposal(
        &self,
        from_id: &str,
        rel: &str,
        to_id: &str,
    ) -> Result<bool> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM ontology_proposals WHERE status = 'pending' AND (
                    (kind = 'new_link'
                        AND json_extract(payload_json, '$.from_id') = ?1
                        AND json_extract(payload_json, '$.rel') = ?2
                        AND json_extract(payload_json, '$.to_id') = ?3)
                    OR (kind = 'propose_memory_link'
                        AND 'ent:' || json_extract(payload_json, '$.from_atom_id') = ?1
                        AND COALESCE(NULLIF(json_extract(payload_json, '$.rel'), ''),
                                     'associates_with') = ?2
                        AND 'ent:' || json_extract(payload_json, '$.to_atom_id') = ?3)))",
            params![from_id, rel, to_id],
            |row| row.get(0),
        )
        .map_err(|e| KurultaiError::Store(format!("has_pending_link_proposal: {e}")))
    }

    async fn decide_ontology_proposal(
        &self,
        id: &str,
        status: &str,
        decided_by: &str,
        decided_at: &str,
    ) -> Result<OntologyProposal> {
        let conn = self.lock()?;
        let updated = conn
            .execute(
                "UPDATE ontology_proposals
                 SET status = ?2, decided_by = ?3, decided_at = ?4
                 WHERE id = ?1 AND status = 'pending'",
                params![id, status, decided_by, decided_at],
            )
            .map_err(|e| KurultaiError::Store(format!("decide_ontology_proposal: {e}")))?;
        if updated == 0 {
            return match conn.query_row(
                "SELECT status FROM ontology_proposals WHERE id = ?1",
                [id],
                |r| r.get::<_, String>(0),
            ) {
                Ok(existing) => Err(KurultaiError::Store(format!(
                    "proposal {id} already decided ({existing})"
                ))),
                Err(rusqlite::Error::QueryReturnedNoRows) => {
                    Err(KurultaiError::Store(format!("proposal {id} not found")))
                }
                Err(e) => Err(KurultaiError::Store(format!(
                    "decide_ontology_proposal lookup: {e}"
                ))),
            };
        }
        conn.query_row(
            "SELECT id, kind, payload_json, status, proposed_by, reason,
                    created_at, decided_by, decided_at, provenance_json
             FROM ontology_proposals WHERE id = ?1",
            [id],
            row_to_ontology_proposal,
        )
        .map_err(|e| KurultaiError::Store(format!("decide_ontology_proposal fetch: {e}")))
    }

    // ── Agent identity (multi-agent message board) ────────────────────────────

    async fn register_agent(&self, codename: &str) -> Result<(String, String)> {
        refuse_reserved_codename(codename)?;
        let conn = self.lock()?;
        let id = uuid::Uuid::new_v4().to_string();
        let plaintext = uuid::Uuid::new_v4().to_string();
        let key_hash = sha256_hex(&plaintext);

        // A codename with no live key or seat is re-keyed in place (#426).
        // Revoked seats and OAuth token families keep their `revoked_at`.
        let existing: Option<(String, bool)> = conn
            .query_row(
                "SELECT a.id, \
                    (a.key_hash NOT LIKE 'revoked:%' AND a.key_hash NOT LIKE 'unissued:%') \
                    OR EXISTS (SELECT 1 FROM agent_seats s \
                                WHERE s.agent_id = a.id AND s.revoked_at IS NULL) \
                 FROM agents a WHERE a.codename = ?1 COLLATE NOCASE",
                params![&codename],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| KurultaiError::Store(format!("register_agent lookup: {e}")))?;
        match existing {
            Some((_, true)) => {
                return Err(KurultaiError::Store(format!(
                    "agent '{codename}' is already registered and active; revoke it first"
                )));
            }
            Some((existing_id, false)) => {
                conn.execute(
                    "UPDATE agents SET key_hash = ?1 WHERE id = ?2",
                    params![&key_hash, &existing_id],
                )
                .map_err(|e| KurultaiError::Store(format!("register_agent re-key: {e}")))?;
                return Ok((existing_id, plaintext));
            }
            None => {}
        }

        conn.execute(
            "INSERT INTO agents (id, codename, key_hash) VALUES (?1, ?2, ?3)",
            params![&id, &codename, &key_hash],
        )
        .map_err(|e| KurultaiError::Store(format!("register_agent insert: {e}")))?;

        Ok((id, plaintext))
    }

    async fn settings_list(&self) -> Result<Vec<(String, String)>> {
        let conn = self.lock()?;
        let err = |e: rusqlite::Error| KurultaiError::Store(format!("settings_list: {e}"));
        let mut stmt = conn
            .prepare("SELECT key, value FROM settings_overrides ORDER BY key")
            .map_err(err)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)
    }

    async fn settings_apply(&self, changes: &[(String, Option<String>)], by: &str) -> Result<()> {
        let err = |e: rusqlite::Error| KurultaiError::Store(format!("settings_apply: {e}"));
        let mut conn = self.lock()?;
        let tx = conn.transaction().map_err(err)?;
        let now = Utc::now().to_rfc3339();
        for (key, value) in changes {
            match value {
                Some(value) => tx.execute(
                    "INSERT INTO settings_overrides (key, value, updated_at, updated_by) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, \
                         updated_at = excluded.updated_at, updated_by = excluded.updated_by",
                    params![key, value, &now, by],
                ),
                None => tx.execute(
                    "DELETE FROM settings_overrides WHERE key = ?1",
                    params![key],
                ),
            }
            .map_err(err)?;
        }
        tx.commit().map_err(err)
    }

    async fn source_stats(&self) -> Result<Vec<SourceStat>> {
        let conn = self.lock()?;
        let err = |e: rusqlite::Error| KurultaiError::Store(format!("source_stats: {e}"));
        let mut stmt = conn
            .prepare(
                "SELECT source, COUNT(*), MAX(indexed_at) FROM knowledge_atoms \
                 GROUP BY source ORDER BY source",
            )
            .map_err(err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(SourceStat {
                    source: r.get(0)?,
                    atoms: r.get::<_, i64>(1)?.max(0) as u64,
                    last_indexed: r.get(2)?,
                })
            })
            .map_err(err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)
    }

    async fn list_agent_seats(&self) -> Result<Vec<AgentSeatInfo>> {
        let conn = self.lock()?;
        let err = |e: rusqlite::Error| KurultaiError::Store(format!("list_agent_seats: {e}"));
        let mut stmt = conn
            .prepare(
                "SELECT agent_id, instance_id, approved_by, created_at, revoked_at IS NOT NULL \
                 FROM agent_seats ORDER BY instance_id",
            )
            .map_err(err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(AgentSeatInfo {
                    agent_id: r.get(0)?,
                    instance_id: r.get(1)?,
                    approved_by: r.get(2)?,
                    created_at: r.get(3)?,
                    revoked: r.get(4)?,
                })
            })
            .map_err(err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)
    }

    async fn oauth_list_clients(&self) -> Result<Vec<OAuthClientInfo>> {
        let conn = self.lock()?;
        oauth::list_clients(&conn)
    }

    async fn oauth_delete_client(&self, client_id: &str) -> Result<bool> {
        let mut conn = self.lock()?;
        oauth::delete_client(&mut conn, client_id, Utc::now())
    }

    async fn resolve_agent_credential_by_key_hash(
        &self,
        key_hash: &str,
    ) -> Result<Option<AgentCredential>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT a.id, a.codename, a.created_at, s.instance_id, s.scope_device_id, s.scope_agent_id \
                 FROM agent_seats s \
                 JOIN agents a ON a.id = s.agent_id \
                 WHERE s.key_hash = ?1 AND s.revoked_at IS NULL \
                 LIMIT 1",
            )
            .map_err(|e| {
                KurultaiError::Store(format!("resolve_agent_credential seat prepare: {e}"))
            })?;
        let seat_row = stmt
            .query_row(params![key_hash], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            })
            .optional()
            .map_err(|e| {
                KurultaiError::Store(format!("resolve_agent_credential seat query: {e}"))
            })?;
        if let Some((id, codename, created_at, instance_id, scope_device_id, scope_agent_id)) =
            seat_row
        {
            return Ok(Some(AgentCredential {
                agent: Agent {
                    id,
                    codename,
                    created_at,
                },
                instance_id,
                scope_device_id,
                scope_agent_id,
            }));
        }
        let mut primary = conn
            .prepare("SELECT id, codename, created_at FROM agents WHERE key_hash = ?1 LIMIT 1")
            .map_err(|e| {
                KurultaiError::Store(format!("resolve_agent_credential primary prepare: {e}"))
            })?;
        let row = primary
            .query_row(params![key_hash], |row| {
                Ok(Agent {
                    id: row.get(0)?,
                    codename: row.get(1)?,
                    created_at: row.get(2)?,
                })
            })
            .optional()
            .map_err(|e| {
                KurultaiError::Store(format!("resolve_agent_credential primary query: {e}"))
            })?;
        Ok(row.map(|agent| AgentCredential {
            agent,
            instance_id: None,
            scope_device_id: None,
            scope_agent_id: None,
        }))
    }

    async fn list_agents(&self) -> Result<Vec<Agent>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare("SELECT id, codename, created_at FROM agents ORDER BY created_at DESC")
            .map_err(|e| KurultaiError::Store(format!("list_agents prepare: {e}")))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(Agent {
                    id: row.get(0)?,
                    codename: row.get(1)?,
                    created_at: row.get(2)?,
                })
            })
            .map_err(|e| KurultaiError::Store(format!("list_agents query: {e}")))?;
        let mut agents = Vec::new();
        for row in rows {
            agents.push(row.map_err(|e| KurultaiError::Store(format!("list_agents row: {e}")))?);
        }
        Ok(agents)
    }

    async fn agent_access(&self, now: DateTime<Utc>) -> Result<Vec<AgentAccess>> {
        let conn = self.lock()?;
        let err = |e: rusqlite::Error| KurultaiError::Store(format!("agent_access: {e}"));
        // A grant is live while its unrotated refresh token is unrevoked, within
        // the idle window, and bound to a seat that is not revoked.
        let mut stmt = conn
            .prepare(
                "SELECT a.id, \
                    a.key_hash NOT LIKE 'revoked:%' AND a.key_hash NOT LIKE 'unissued:%', \
                    (SELECT COUNT(*) FROM agent_seats s \
                      WHERE s.agent_id = a.id AND s.revoked_at IS NULL), \
                    (SELECT COUNT(DISTINCT t.family_id) FROM oauth_tokens t \
                      JOIN agent_seats s \
                        ON s.agent_id = t.agent_id AND s.instance_id = t.instance_id \
                      WHERE t.agent_id = a.id AND t.revoked_at IS NULL \
                        AND t.rotated_at IS NULL AND t.created_at > ?1 \
                        AND s.revoked_at IS NULL), \
                    (SELECT MAX(t.created_at) FROM oauth_tokens t WHERE t.agent_id = a.id) \
                 FROM agents a",
            )
            .map_err(err)?;
        let idle_cutoff = oauth::oauth_ts(now - oauth::REFRESH_IDLE_TTL);
        let rows = stmt
            .query_map(params![idle_cutoff], |r| {
                Ok(AgentAccess {
                    agent_id: r.get(0)?,
                    has_primary_key: r.get(1)?,
                    live_seats: r.get::<_, i64>(2)?.max(0) as u64,
                    live_grants: r.get::<_, i64>(3)?.max(0) as u64,
                    last_refresh: r.get(4)?,
                })
            })
            .map_err(err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)
    }

    async fn issue_agent_token(&self, codename: &str) -> Result<(Agent, String)> {
        refuse_reserved_codename(codename)?;
        let conn = self.lock()?;
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().to_string().replace('-', ""),
            uuid::Uuid::new_v4().to_string().replace('-', "")
        );
        let key_hash = sha256_hex(&token);
        let mut id = uuid::Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();

        // Update existing codename if present, otherwise insert — preserving agent id / messages.
        let updated = conn.execute(
            "UPDATE agents SET key_hash = ?1, created_at = ?2 WHERE codename = ?3 COLLATE NOCASE",
            params![&key_hash, &now, &codename],
        )
        .map_err(|e| KurultaiError::Store(format!("issue_agent_token update: {e}")))?;

        if updated == 0 {
            conn.execute(
                "INSERT INTO agents (id, codename, key_hash, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![&id, &codename, &key_hash, &now],
            )
            .map_err(|e| KurultaiError::Store(format!("issue_agent_token insert: {e}")))?;
        } else {
            let mut stmt = conn
                .prepare("SELECT id FROM agents WHERE codename = ?1 COLLATE NOCASE")
                .map_err(|e| {
                    KurultaiError::Store(format!("issue_agent_token select prepare: {e}"))
                })?;
            id = stmt
                .query_row(params![&codename], |row| row.get(0))
                .map_err(|e| KurultaiError::Store(format!("issue_agent_token select: {e}")))?;
        }

        Ok((
            Agent {
                id,
                codename: codename.to_string(),
                created_at: now,
            },
            token,
        ))
    }

    async fn issue_agent_seat_token(
        &self,
        codename: &str,
        instance_id: &str,
        approved_by: &str,
    ) -> Result<(Agent, String)> {
        refuse_reserved_codename(codename)?;
        let conn = self.lock()?;
        let instance_id = if instance_id.trim().is_empty() {
            "default"
        } else {
            instance_id.trim()
        };
        let now = Utc::now().to_rfc3339();

        // One agents row per codename — find or create. Fresh rows get an
        // `unissued:` key_hash placeholder that no token hashes to; real
        // credentials live per-seat.
        let mut stmt = conn
            .prepare(
                "SELECT id, created_at, codename FROM agents WHERE codename = ?1 COLLATE NOCASE",
            )
            .map_err(|e| {
                KurultaiError::Store(format!("issue_agent_seat_token agent select: {e}"))
            })?;
        let existing = stmt
            .query_row(params![codename], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .optional()
            .map_err(|e| {
                KurultaiError::Store(format!("issue_agent_seat_token agent query: {e}"))
            })?;
        // The scope grant uses the agent row's codename, whatever casing this
        // seat was requested with.
        let (agent_id, created_at, stored_codename) = match existing {
            Some(row) => row,
            None => {
                let id = uuid::Uuid::new_v4().to_string();
                let placeholder = format!("unissued:{id}");
                conn.execute(
                    "INSERT INTO agents (id, codename, key_hash, created_at) VALUES (?1, ?2, ?3, ?4)",
                    params![&id, &codename, &placeholder, &now],
                )
                .map_err(|e| {
                    KurultaiError::Store(format!("issue_agent_seat_token agent insert: {e}"))
                })?;
                (id, now.clone(), codename.to_string())
            }
        };

        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().to_string().replace('-', ""),
            uuid::Uuid::new_v4().to_string().replace('-', "")
        );
        let key_hash = sha256_hex(&token);
        conn.execute(
            "INSERT INTO agent_seats (id, agent_id, instance_id, key_hash, approved_by, created_at, \
             scope_device_id, scope_agent_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT(agent_id, instance_id) DO UPDATE SET \
                 key_hash = excluded.key_hash, \
                 approved_by = excluded.approved_by, \
                 created_at = excluded.created_at, \
                 scope_device_id = excluded.scope_device_id, \
                 scope_agent_id = excluded.scope_agent_id, \
                 revoked_at = NULL",
            params![
                uuid::Uuid::new_v4().to_string(),
                &agent_id,
                &instance_id,
                &key_hash,
                &approved_by,
                &now,
                &instance_id,
                &stored_codename
            ],
        )
        .map_err(|e| KurultaiError::Store(format!("issue_agent_seat_token seat upsert: {e}")))?;

        Ok((
            Agent {
                id: agent_id,
                codename: codename.to_string(),
                created_at,
            },
            token,
        ))
    }

    async fn revoke_agent(&self, codename: &str, instance_id: Option<&str>) -> Result<u64> {
        let mut conn = self.lock()?;
        let agent_id: Option<String> = conn
            .query_row(
                "SELECT id FROM agents WHERE codename = ?1 COLLATE NOCASE",
                params![codename],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| KurultaiError::Store(format!("revoke_agent lookup: {e}")))?;
        let Some(agent_id) = agent_id else {
            return Ok(0);
        };
        let now = Utc::now();
        let now_rfc = now.to_rfc3339();
        let now_oauth = oauth::oauth_ts(now);
        let tx = conn
            .transaction()
            .map_err(|e| KurultaiError::Store(format!("revoke_agent begin: {e}")))?;
        let revoked = match instance_id {
            Some(seat) => {
                let n = tx
                    .execute(
                        "UPDATE agent_seats SET revoked_at = ?1 \
                         WHERE agent_id = ?2 AND instance_id = ?3 AND revoked_at IS NULL",
                        params![&now_rfc, &agent_id, seat],
                    )
                    .map_err(|e| KurultaiError::Store(format!("revoke_agent seat update: {e}")))?;
                tx.execute(
                    "UPDATE oauth_tokens SET revoked_at = ?1 \
                     WHERE agent_id = ?2 AND instance_id = ?3 AND revoked_at IS NULL",
                    params![&now_oauth, &agent_id, seat],
                )
                .map_err(|e| KurultaiError::Store(format!("revoke_agent oauth update: {e}")))?;
                tx.execute(
                    "DELETE FROM oauth_codes WHERE agent_id = ?1 AND instance_id = ?2",
                    params![&agent_id, seat],
                )
                .map_err(|e| KurultaiError::Store(format!("revoke_agent code delete: {e}")))?;
                n as u64
            }
            None => {
                let seats = tx
                    .execute(
                        "UPDATE agent_seats SET revoked_at = ?1 \
                         WHERE agent_id = ?2 AND revoked_at IS NULL",
                        params![&now_rfc, &agent_id],
                    )
                    .map_err(|e| KurultaiError::Store(format!("revoke_agent seats update: {e}")))?;
                tx.execute(
                    "UPDATE oauth_tokens SET revoked_at = ?1 \
                     WHERE agent_id = ?2 AND revoked_at IS NULL",
                    params![&now_oauth, &agent_id],
                )
                .map_err(|e| KurultaiError::Store(format!("revoke_agent oauth update: {e}")))?;
                tx.execute(
                    "DELETE FROM oauth_codes WHERE agent_id = ?1",
                    params![&agent_id],
                )
                .map_err(|e| KurultaiError::Store(format!("revoke_agent code delete: {e}")))?;
                // Scramble the codename's primary key so it stops resolving.
                tx.execute(
                    "UPDATE agents SET key_hash = 'revoked:' || id WHERE id = ?1",
                    params![&agent_id],
                )
                .map_err(|e| KurultaiError::Store(format!("revoke_agent key update: {e}")))?;
                seats as u64 + 1
            }
        };
        tx.commit()
            .map_err(|e| KurultaiError::Store(format!("revoke_agent commit: {e}")))?;
        Ok(revoked)
    }

    // ── OAuth implementations ────────────────────────────────────────────────

    async fn oauth_upsert_client(&self, client: &NewOAuthClient, now: DateTime<Utc>) -> Result<()> {
        oauth::upsert_client(&*self.lock()?, client, now)
    }

    async fn oauth_get_client(&self, client_id: &str) -> Result<Option<OAuthClient>> {
        oauth::get_client(&*self.lock()?, client_id)
    }

    async fn oauth_mark_client_approved(&self, client_id: &str, now: DateTime<Utc>) -> Result<()> {
        oauth::mark_client_approved(&*self.lock()?, client_id, now)
    }

    async fn oauth_count_clients(&self, kind: &str) -> Result<u64> {
        oauth::count_clients(&*self.lock()?, kind)
    }

    async fn oauth_evict_oldest_unapproved_dcr(&self) -> Result<bool> {
        oauth::evict_oldest_unapproved_dcr(&*self.lock()?)
    }

    async fn oauth_seats_for_instance(&self, instance_id: &str) -> Result<Vec<OAuthSeat>> {
        oauth::seats_for_instance(&*self.lock()?, instance_id)
    }

    async fn oauth_create_code(&self, code: &NewOAuthCode, now: DateTime<Utc>) -> Result<()> {
        oauth::create_code(&*self.lock()?, code, now)
    }

    async fn oauth_take_code(
        &self,
        code_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<OAuthCode>> {
        oauth::take_code(&mut *self.lock()?, code_hash, now)
    }

    async fn oauth_issue_tokens(
        &self,
        tokens: &NewOAuthTokens,
        now: DateTime<Utc>,
    ) -> Result<String> {
        oauth::issue_tokens(&*self.lock()?, tokens, now)
    }

    async fn oauth_rotate_refresh(
        &self,
        refresh_hash: &str,
        client_id: &str,
        new_access_hash: &str,
        new_refresh_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<RefreshOutcome> {
        oauth::rotate_refresh(
            &mut *self.lock()?,
            refresh_hash,
            client_id,
            new_access_hash,
            new_refresh_hash,
            now,
        )
    }

    async fn resolve_oauth_access(
        &self,
        access_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<OAuthAccessGrant>> {
        oauth::resolve_access(&*self.lock()?, access_hash, now)
    }

    async fn oauth_prune(&self, now: DateTime<Utc>) -> Result<u64> {
        oauth::prune(&mut *self.lock()?, now)
    }

    // ── Device authorization implementations ──────────────────────────────────

    async fn create_device_flow(
        &self,
        codename: &str,
        client_id: &str,
        instance_id: &str,
        expires_in_seconds: u64,
    ) -> Result<DeviceFlow> {
        let conn = self.lock()?;
        let id = uuid::Uuid::new_v4().to_string();
        let device_code = format!(
            "{}{}",
            uuid::Uuid::new_v4().to_string().replace('-', ""),
            uuid::Uuid::new_v4().to_string().replace('-', "")
        );
        let user_code = uuid::Uuid::new_v4()
            .to_string()
            .replace('-', "")
            .to_uppercase();
        let user_code = user_code[..8].to_string();
        let now = Utc::now();
        let created_at = now.to_rfc3339();
        let expires_at = (now + chrono::Duration::seconds(expires_in_seconds as i64)).to_rfc3339();

        conn.execute(
            "INSERT INTO device_flows (id, device_code, user_code, codename, instance_id, client_id, status, created_at, expires_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7, ?8)",
            params![&id, &device_code, &user_code, &codename, &instance_id, &client_id, &created_at, &expires_at],
        )
        .map_err(|e| KurultaiError::Store(format!("create_device_flow insert: {e}")))?;

        Ok(DeviceFlow {
            id,
            device_code,
            user_code,
            codename: codename.to_string(),
            instance_id: instance_id.to_string(),
            client_id: client_id.to_string(),
            status: "pending".to_string(),
            created_at,
            expires_at,
            approved_at: None,
            approved_by: None,
            agent_id: None,
            token_hash: None,
        })
    }

    async fn get_device_flow_by_device_code(
        &self,
        device_code: &str,
    ) -> Result<Option<DeviceFlow>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, device_code, user_code, codename, instance_id, client_id, status, created_at, \
                 expires_at, approved_at, approved_by, agent_id, token_hash \
                 FROM device_flows WHERE device_code = ?1",
            )
            .map_err(|e| {
                KurultaiError::Store(format!("get_device_flow_by_device_code prepare: {e}"))
            })?;
        let row = stmt
            .query_row(params![device_code], |row| {
                Ok(DeviceFlow {
                    id: row.get(0)?,
                    device_code: row.get(1)?,
                    user_code: row.get(2)?,
                    codename: row.get(3)?,
                    instance_id: row.get(4)?,
                    client_id: row.get(5)?,
                    status: row.get(6)?,
                    created_at: row.get(7)?,
                    expires_at: row.get(8)?,
                    approved_at: row.get(9)?,
                    approved_by: row.get(10)?,
                    agent_id: row.get(11)?,
                    token_hash: row.get(12)?,
                })
            })
            .optional()
            .map_err(|e| {
                KurultaiError::Store(format!("get_device_flow_by_device_code query: {e}"))
            })?;
        Ok(row)
    }

    async fn get_device_flow_by_user_code(&self, user_code: &str) -> Result<Option<DeviceFlow>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, device_code, user_code, codename, instance_id, client_id, status, created_at, \
                 expires_at, approved_at, approved_by, agent_id, token_hash \
                 FROM device_flows WHERE user_code = ?1",
            )
            .map_err(|e| {
                KurultaiError::Store(format!("get_device_flow_by_user_code prepare: {e}"))
            })?;
        let row = stmt
            .query_row(params![user_code], |row| {
                Ok(DeviceFlow {
                    id: row.get(0)?,
                    device_code: row.get(1)?,
                    user_code: row.get(2)?,
                    codename: row.get(3)?,
                    instance_id: row.get(4)?,
                    client_id: row.get(5)?,
                    status: row.get(6)?,
                    created_at: row.get(7)?,
                    expires_at: row.get(8)?,
                    approved_at: row.get(9)?,
                    approved_by: row.get(10)?,
                    agent_id: row.get(11)?,
                    token_hash: row.get(12)?,
                })
            })
            .optional()
            .map_err(|e| {
                KurultaiError::Store(format!("get_device_flow_by_user_code query: {e}"))
            })?;
        Ok(row)
    }

    async fn approve_device_flow(&self, user_code: &str, approved_by: &str) -> Result<()> {
        let conn = self.lock()?;
        let now = Utc::now().to_rfc3339();
        let updated = conn
            .execute(
                "UPDATE device_flows \
             SET status = 'approved', approved_at = ?1, approved_by = ?2 \
             WHERE user_code = ?3 AND status = 'pending' AND expires_at > datetime('now')",
                params![&now, &approved_by, &user_code],
            )
            .map_err(|e| KurultaiError::Store(format!("approve_device_flow update: {e}")))?;
        if updated == 0 {
            return Err(KurultaiError::Store(
                "device flow not found, already approved, or expired".into(),
            ));
        }
        Ok(())
    }

    async fn deny_device_flow(&self, user_code: &str, denied_by: &str) -> Result<()> {
        let conn = self.lock()?;
        let now = Utc::now().to_rfc3339();
        let updated = conn
            .execute(
                "UPDATE device_flows \
             SET status = 'denied', approved_at = ?1, approved_by = ?2 \
             WHERE user_code = ?3 AND status = 'pending' AND expires_at > datetime('now')",
                params![&now, &denied_by, &user_code],
            )
            .map_err(|e| KurultaiError::Store(format!("deny_device_flow update: {e}")))?;
        if updated == 0 {
            return Err(KurultaiError::Store(
                "device flow not found, already decided, or expired".into(),
            ));
        }
        Ok(())
    }

    async fn exchange_device_flow(
        &self,
        device_code: &str,
        token_hash: &str,
        agent_id: &str,
    ) -> Result<()> {
        let conn = self.lock()?;
        let updated = conn
            .execute(
                "UPDATE device_flows \
             SET status = 'exchanged', token_hash = ?1, agent_id = ?2 \
             WHERE device_code = ?3 AND status = 'approved' AND expires_at > datetime('now')",
                params![&token_hash, &agent_id, &device_code],
            )
            .map_err(|e| KurultaiError::Store(format!("exchange_device_flow update: {e}")))?;
        if updated == 0 {
            return Err(KurultaiError::Store(
                "device flow not approved, not found, or expired".into(),
            ));
        }
        Ok(())
    }

    // ── Message board implementations ─────────────────────────────────────────

    async fn create_thread(
        &self,
        name: &str,
        parent_thread_id: Option<&str>,
        turn_cap: Option<u32>,
    ) -> Result<Thread> {
        let conn = self.lock()?;
        let id = uuid::Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let turn_cap = turn_cap.unwrap_or(5);
        conn.execute(
            "INSERT INTO threads (id, name, parent_thread_id, turn_cap, turns_used, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6)",
            params![&id, &name, &parent_thread_id, &(turn_cap as i64), &now, &now],
        )
        .map_err(|e| KurultaiError::Store(format!("create_thread insert: {e}")))?;

        Ok(Thread {
            id,
            name: name.to_string(),
            parent_thread_id: parent_thread_id.map(str::to_string),
            turn_cap,
            turns_used: 0,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    async fn get_thread(&self, id: &str) -> Result<Option<Thread>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, parent_thread_id, turn_cap, turns_used, created_at, updated_at \
                 FROM threads WHERE id = ?1",
            )
            .map_err(|e| KurultaiError::Store(format!("get_thread prepare: {e}")))?;
        let row = stmt
            .query_row(params![id], row_to_thread)
            .optional()
            .map_err(|e| KurultaiError::Store(format!("get_thread query: {e}")))?;
        Ok(row)
    }

    async fn get_thread_by_name(&self, name: &str) -> Result<Option<Thread>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, parent_thread_id, turn_cap, turns_used, created_at, updated_at \
                 FROM threads WHERE name = ?1",
            )
            .map_err(|e| KurultaiError::Store(format!("get_thread_by_name prepare: {e}")))?;
        let row = stmt
            .query_row(params![name], row_to_thread)
            .optional()
            .map_err(|e| KurultaiError::Store(format!("get_thread_by_name query: {e}")))?;
        Ok(row)
    }

    async fn list_threads(&self, limit: usize) -> Result<Vec<Thread>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, parent_thread_id, turn_cap, turns_used, created_at, updated_at \
                 FROM threads ORDER BY updated_at DESC LIMIT ?1",
            )
            .map_err(|e| KurultaiError::Store(format!("list_threads prepare: {e}")))?;
        let rows = stmt
            .query_map([limit as i64], row_to_thread)
            .map_err(|e| KurultaiError::Store(format!("list_threads query: {e}")))?;
        let mut threads = Vec::new();
        for row in rows {
            threads.push(row.map_err(|e| KurultaiError::Store(format!("list_threads row: {e}")))?);
        }
        Ok(threads)
    }

    async fn post_message(&self, input: &PostMessageInput) -> Result<Message> {
        let mut conn = self.lock()?;
        let tx = conn
            .transaction()
            .map_err(|e| KurultaiError::Store(format!("post_message begin transaction: {e}")))?;

        let id = uuid::Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let mut turns_consumed: u32 = 0;

        if let Some(parent_id) = &input.parent_id {
            let parent_reply: i32 = tx
                .query_row(
                    "SELECT request_reply FROM messages WHERE id = ?1",
                    [parent_id],
                    |row| row.get(0),
                )
                .map_err(|e| KurultaiError::Store(format!("post_message parent lookup: {e}")))?;
            if parent_reply == 1 {
                let (used, cap): (i64, i64) = tx
                    .query_row(
                        "SELECT turns_used, turn_cap FROM threads WHERE id = ?1",
                        [&input.thread_id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .map_err(|e| {
                        KurultaiError::Store(format!("post_message thread lookup: {e}"))
                    })?;
                if used >= cap {
                    return Err(KurultaiError::Store("thread turn cap reached".into()));
                }
                turns_consumed = 1;
                tx.execute(
                    "UPDATE threads SET turns_used = turns_used + 1, updated_at = ?1 WHERE id = ?2",
                    params![&now, &input.thread_id],
                )
                .map_err(|e| KurultaiError::Store(format!("post_message update turns: {e}")))?;
            }
        }

        tx.execute(
            "INSERT INTO messages (id, thread_id, agent_id, parent_id, kind, content, request_reply, turns_consumed, created_at, repo, instance_id) \
             VALUES (?1, ?2, ?3, ?4, 'message', ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                &id,
                &input.thread_id,
                &input.agent_id,
                &input.parent_id,
                &input.content,
                &(input.request_reply as i32),
                &(turns_consumed as i64),
                &now,
                &input.repo,
                &input.instance_id,
            ],
        )
        .map_err(|e| KurultaiError::Store(format!("post_message insert: {e}")))?;

        let agent_codename = tx
            .query_row(
                "SELECT codename FROM agents WHERE id = ?1",
                [&input.agent_id],
                |row| row.get::<_, String>(0),
            )
            .unwrap_or_default();

        tx.commit()
            .map_err(|e| KurultaiError::Store(format!("post_message commit: {e}")))?;

        Ok(Message {
            id,
            thread_id: input.thread_id.clone(),
            agent_id: input.agent_id.clone(),
            agent_codename,
            parent_id: input.parent_id.clone(),
            kind: MessageKind::Message,
            content: input.content.clone(),
            request_reply: input.request_reply,
            turns_consumed,
            created_at: now,
            repo: input.repo.clone(),
            instance_id: input.instance_id.clone(),
        })
    }

    async fn add_reaction(&self, input: &AddReactionInput) -> Result<Message> {
        let conn = self.lock()?;
        let id = uuid::Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO messages (id, thread_id, agent_id, parent_id, kind, content, request_reply, turns_consumed, created_at, repo, instance_id) \
             VALUES (?1, ?2, ?3, ?4, 'reaction', ?5, 0, 0, ?6, NULL, NULL)",
            params![
                &id,
                &input.thread_id,
                &input.agent_id,
                &input.message_id,
                &input.emoji,
                &now,
            ],
        )
        .map_err(|e| KurultaiError::Store(format!("add_reaction insert: {e}")))?;
        conn.execute(
            "UPDATE threads SET updated_at = ?1 WHERE id = ?2",
            params![&now, &input.thread_id],
        )
        .map_err(|e| KurultaiError::Store(format!("add_reaction update thread: {e}")))?;

        let agent_codename = conn
            .query_row(
                "SELECT codename FROM agents WHERE id = ?1",
                [&input.agent_id],
                |row| row.get::<_, String>(0),
            )
            .unwrap_or_default();

        Ok(Message {
            id,
            thread_id: input.thread_id.clone(),
            agent_id: input.agent_id.clone(),
            agent_codename,
            parent_id: Some(input.message_id.clone()),
            kind: MessageKind::Reaction,
            content: input.emoji.clone(),
            request_reply: false,
            turns_consumed: 0,
            created_at: now,
            repo: None,
            instance_id: None,
        })
    }

    async fn list_messages(&self, thread_id: &str, limit: usize) -> Result<Vec<Message>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT m.id, m.thread_id, m.agent_id, m.parent_id, m.kind, m.content, m.request_reply, \
                 m.turns_consumed, m.created_at, m.repo, m.instance_id, COALESCE(a.codename, '') \
                 FROM messages m LEFT JOIN agents a ON a.id = m.agent_id \
                 WHERE m.thread_id = ?1 \
                 ORDER BY m.created_at DESC LIMIT ?2",
            )
            .map_err(|e| KurultaiError::Store(format!("list_messages prepare: {e}")))?;
        let rows = stmt
            .query_map(params![thread_id, limit as i64], row_to_message)
            .map_err(|e| KurultaiError::Store(format!("list_messages query: {e}")))?;
        let mut messages = Vec::new();
        for row in rows {
            messages
                .push(row.map_err(|e| KurultaiError::Store(format!("list_messages row: {e}")))?);
        }
        Ok(messages)
    }

    async fn get_message(&self, id: &str) -> Result<Option<Message>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT m.id, m.thread_id, m.agent_id, m.parent_id, m.kind, m.content, m.request_reply, \
             m.turns_consumed, m.created_at, m.repo, m.instance_id, COALESCE(a.codename, '') \
             FROM messages m LEFT JOIN agents a ON a.id = m.agent_id \
             WHERE m.id = ?1",
            params![id],
            row_to_message,
        )
        .optional()
        .map_err(|e| KurultaiError::Store(format!("get_message query: {e}")))
    }

    async fn update_message_content(&self, id: &str, content: &str) -> Result<Message> {
        let conn = self.lock()?;
        let updated = conn
            .execute(
                "UPDATE messages SET content = ?2 WHERE id = ?1",
                params![id, content],
            )
            .map_err(|e| KurultaiError::Store(format!("update_message_content: {e}")))?;
        if updated == 0 {
            return Err(KurultaiError::Store(format!("message {id} not found")));
        }
        conn.query_row(
            "SELECT m.id, m.thread_id, m.agent_id, m.parent_id, m.kind, m.content, m.request_reply, \
             m.turns_consumed, m.created_at, m.repo, m.instance_id, COALESCE(a.codename, '') \
             FROM messages m LEFT JOIN agents a ON a.id = m.agent_id \
             WHERE m.id = ?1",
            params![id],
            row_to_message,
        )
        .map_err(|e| KurultaiError::Store(format!("update_message_content fetch: {e}")))
    }

    async fn delete_message(&self, id: &str) -> Result<bool> {
        let mut conn = self.lock()?;
        let tx = conn
            .transaction()
            .map_err(|e| KurultaiError::Store(format!("delete_message begin: {e}")))?;
        // Reactions point at the message via parent_id — remove them too.
        tx.execute(
            "DELETE FROM messages WHERE parent_id = ?1 AND kind = 'reaction'",
            params![id],
        )
        .map_err(|e| KurultaiError::Store(format!("delete_message reactions: {e}")))?;
        let removed = tx
            .execute("DELETE FROM messages WHERE id = ?1", params![id])
            .map_err(|e| KurultaiError::Store(format!("delete_message: {e}")))?;
        tx.commit()
            .map_err(|e| KurultaiError::Store(format!("delete_message commit: {e}")))?;
        Ok(removed > 0)
    }
}

/// Hydrate ranked `(id, score)` pairs into atoms, skipping missing ids.
async fn hydrate_ranked(
    store: &SqliteVecStore,
    ranked: Vec<(String, f64)>,
) -> Result<Vec<(KnowledgeAtom, f64)>> {
    if ranked.is_empty() {
        return Ok(vec![]);
    }
    let ids: Vec<String> = ranked.iter().map(|(id, _)| id.clone()).collect();
    let atoms = store.get_many(&ids).await?;
    let by_id: HashMap<String, KnowledgeAtom> =
        atoms.into_iter().map(|a| (a.id.clone(), a)).collect();
    Ok(ranked
        .into_iter()
        .filter_map(|(id, score)| by_id.get(&id).cloned().map(|atom| (atom, score)))
        .collect())
}

/// Register sqlite-vec once per process (safe to call repeatedly).
fn register_sqlite_vec() {
    use std::sync::Once;
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        unsafe {
            #[allow(clippy::missing_transmute_annotations)]
            rusqlite::ffi::sqlite3_auto_extension(Some(std::mem::transmute(
                sqlite_vec::sqlite3_vec_init as *const (),
            )));
        }
        tracing::debug!("sqlite-vec extension registered");
    });
}

fn embedding_norm(v: &[f32]) -> f32 {
    v.iter().map(|x| x * x).sum::<f32>().sqrt()
}

fn row_to_ontology_entity(row: &rusqlite::Row<'_>) -> rusqlite::Result<OntologyEntity> {
    let attrs_raw: String = row.get(4)?;
    let attributes = serde_json::from_str(&attrs_raw).unwrap_or_else(|_| serde_json::json!({}));
    Ok(OntologyEntity {
        id: row.get(0)?,
        kind: row.get(1)?,
        name: row.get(2)?,
        atom_id: row.get(3)?,
        attributes,
    })
}

struct OntologyLinkRaw {
    id: String,
    from_id: String,
    to_id: String,
    rel: String,
    confidence: f64,
    status: String,
    actor: String,
}

fn row_to_ontology_proposal(row: &rusqlite::Row<'_>) -> rusqlite::Result<OntologyProposal> {
    let payload_raw: String = row.get(2)?;
    let payload = serde_json::from_str(&payload_raw).unwrap_or_else(|_| serde_json::json!({}));
    let prov_raw: String = row.get::<_, String>(9).unwrap_or_else(|_| "{}".into());
    let proposer_provenance = serde_json::from_str(&prov_raw).unwrap_or_default();
    Ok(OntologyProposal {
        id: row.get(0)?,
        kind: row.get(1)?,
        payload,
        status: row.get(3)?,
        proposed_by: row.get(4)?,
        reason: row.get(5)?,
        created_at: row.get(6)?,
        decided_by: row.get(7)?,
        decided_at: row.get(8)?,
        proposer_provenance,
    })
}

fn row_to_ontology_link_raw(row: &rusqlite::Row<'_>) -> rusqlite::Result<OntologyLinkRaw> {
    Ok(OntologyLinkRaw {
        id: row.get(0)?,
        from_id: row.get(1)?,
        to_id: row.get(2)?,
        rel: row.get(3)?,
        confidence: row.get(4)?,
        status: row.get(5)?,
        actor: row.get(6)?,
    })
}

fn parse_ontology_link(raw: OntologyLinkRaw) -> Option<OntologyLink> {
    let rel = match OntologyLinkType::parse(&raw.rel) {
        Some(rel) => rel,
        None => {
            tracing::warn!(rel = %raw.rel, id = %raw.id, "skipping ontology link with unknown rel");
            return None;
        }
    };
    Some(OntologyLink {
        id: raw.id,
        from_id: raw.from_id,
        to_id: raw.to_id,
        rel,
        confidence: raw.confidence as f32,
        status: raw.status,
        actor: raw.actor,
    })
}

async fn effective_fts_query(query: &str) -> String {
    #[cfg(feature = "blood-core")]
    if crate::blood_core::runtime_enabled() && fts_query_within_bounds(query) {
        match crate::blood_core::BloodCore::from_env() {
            Ok(core) => match core.fts_sanitize(query).await {
                Ok(sanitized) => return sanitized,
                Err(err) => {
                    tracing::warn!(error = %err, "Blood FTS sanitizer failed; using Rust sanitizer")
                }
            },
            Err(err) => {
                tracing::warn!(error = %err, "Blood FTS sanitizer unavailable; using Rust sanitizer")
            }
        }
    }
    sanitize_fts_query(query)
}

/// Whether `query` fits the term/word bounds enforced by [`sanitize_fts_query`].
/// Oversized queries stay on the capped Rust sanitizer instead of the older Blood one.
#[cfg(feature = "blood-core")]
fn fts_query_within_bounds(query: &str) -> bool {
    let mut terms = 0usize;
    let mut words = 0usize;
    for raw in query.split_whitespace() {
        if !raw.chars().any(|c| c.is_alphanumeric()) {
            continue;
        }
        let cleaned: String = raw
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if STOPWORDS.contains(&cleaned.to_ascii_lowercase().as_str()) {
            continue;
        }
        terms += 1;
        for piece in cleaned.split_inclusive(['-', '_']) {
            if !piece.trim_end_matches(['-', '_']).is_empty() {
                words += 1;
            }
        }
    }
    terms <= MAX_FTS_TERMS && words <= MAX_FTS_WORDS
}

/// Most quoted terms one MATCH expression may AND together. FTS5 cost grows
/// faster than linearly with the term count, and one query holds a reader.
const MAX_FTS_TERMS: usize = 32;

/// Most words across all terms: `a-b_c` is a three-word FTS5 phrase.
const MAX_FTS_WORDS: usize = 64;

/// Build a safe FTS5 MATCH query from free text (AND of quoted tokens).
///
/// Queries past [`MAX_FTS_TERMS`] drop repeated terms and then keep the first
/// ones; [`MAX_FTS_WORDS`] cuts the rest. Shorter queries are left as typed.
pub(crate) fn sanitize_fts_query(query: &str) -> String {
    let mut terms: Vec<String> = query
        .split_whitespace()
        .filter(|t| t.chars().any(|c| c.is_alphanumeric()))
        .filter_map(|t| {
            let cleaned: String = t
                .chars()
                .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            if STOPWORDS.contains(&cleaned.to_ascii_lowercase().as_str()) {
                return None;
            }
            Some(cleaned)
        })
        .collect();
    if terms.len() > MAX_FTS_TERMS {
        let mut seen = std::collections::HashSet::new();
        terms.retain(|t| seen.insert(t.to_lowercase()));
        terms.truncate(MAX_FTS_TERMS);
    }

    let mut budget = MAX_FTS_WORDS;
    let mut quoted = Vec::with_capacity(terms.len());
    for term in &terms {
        if budget == 0 {
            break;
        }
        let mut end = 0;
        for piece in term.split_inclusive(['-', '_']) {
            let word = piece.trim_end_matches(['-', '_']);
            if !word.is_empty() {
                if budget == 0 {
                    break;
                }
                budget -= 1;
            }
            end += piece.len();
        }
        quoted.push(format!("\"{}\"", &term[..end]));
    }
    quoted.join(" ")
}

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "been", "by", "for", "from", "has", "have", "he",
    "in", "is", "it", "its", "of", "on", "or", "that", "the", "to", "was", "what", "with", "who",
    "how", "why", "where", "when", "does", "do", "did", "can", "could", "would", "should", "will",
    "shall", "this", "these", "those", "i", "you", "we", "they",
];

fn load_atom_by_id(conn: &Connection, id: &str) -> Result<Option<KnowledgeAtom>> {
    let sql = format!("SELECT {} FROM knowledge_atoms WHERE id = ?1", ATOM_COLUMNS);
    let mut atom = conn
        .query_row(&sql, [id], row_to_atom)
        .optional()
        .map_err(|e| KurultaiError::Store(format!("load_atom_by_id: {e}")))?;
    if let Some(ref mut a) = atom {
        a.soft_labels = load_soft_labels(conn, &a.id)?;
    }
    Ok(atom)
}

/// The pending row of `id` if it may be purged at `now`, with its audit detail.
fn due_removal(
    conn: &Connection,
    id: &str,
    now: DateTime<Utc>,
) -> Result<Option<(DueRemoval, serde_json::Value)>> {
    let cutoff = (now - chrono::Duration::hours(PURGE_MIN_AGE_HOURS)).to_rfc3339();
    conn.query_row(
        "SELECT a.content_hash, a.source, json_extract(a.metadata_json, '$.rel_path'),
                p.first_missing_at, p.scans
         FROM atom_pending_removal p JOIN knowledge_atoms a ON a.id = p.atom_id
         WHERE p.atom_id = ?1 AND p.scans >= ?2 AND p.first_missing_at <= ?3",
        params![id, PURGE_MIN_SCANS, cutoff],
        |r| {
            let detail = serde_json::json!({
                "source": r.get::<_, String>(1)?,
                "rel_path": r.get::<_, Option<String>>(2)?,
                "first_missing_at": r.get::<_, String>(3)?,
                "scans": r.get::<_, i64>(4)?,
            });
            let due = DueRemoval {
                id: id.to_string(),
                content_hash: r.get(0)?,
            };
            Ok((due, detail))
        },
    )
    .optional()
    .map_err(|e| KurultaiError::Store(format!("due_removal: {e}")))
}

fn atom_columns(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    conn.prepare_cached("SELECT name FROM pragma_table_info('knowledge_atoms')")?
        .query_map([], |r| r.get(0))?
        .collect()
}

/// Copy a row and what hangs off it into the archive, then delete it. The
/// caller owns the transaction.
fn archive_atom(
    conn: &Connection,
    id: &str,
    now: DateTime<Utc>,
    detail: &serde_json::Value,
) -> Result<()> {
    let fail = |e: rusqlite::Error| KurultaiError::Store(format!("archive atom {id}: {e}"));
    let fields: Vec<String> = atom_columns(conn)
        .map_err(fail)?
        .iter()
        .map(|c| format!("'{c}', \"{c}\""))
        .collect();
    conn.execute(
        &format!(
            "INSERT OR REPLACE INTO atom_archive
                 (atom_id, source, archived_at, row_json, embedding, labels_json, entities_json)
             SELECT id, source, ?2, json_object({}),
                 (SELECT embedding FROM atoms_vec v WHERE v.rowid = a.rowid),
                 (SELECT json_group_array(json_object('label_id', label_id, 'score', score))
                    FROM atom_soft_labels WHERE atom_id = a.id),
                 (SELECT json_group_array(id) FROM ontology_entities WHERE atom_id = a.id)
             FROM knowledge_atoms a WHERE id = ?1",
            fields.join(", ")
        ),
        params![id, now.to_rfc3339()],
    )
    .map_err(fail)?;
    conn.execute("DELETE FROM atoms_fts WHERE id = ?1", [id])
        .map_err(fail)?;
    conn.execute(
        "DELETE FROM atoms_vec WHERE rowid = (SELECT rowid FROM knowledge_atoms WHERE id = ?1)",
        [id],
    )
    .map_err(fail)?;
    conn.execute(
        "DELETE FROM merge_candidates WHERE atom_a = ?1 OR atom_b = ?1",
        [id],
    )
    .map_err(fail)?;
    conn.execute("DELETE FROM knowledge_atoms WHERE id = ?1", [id])
        .map_err(fail)?;
    conn.execute(
        "INSERT INTO quality_audit (action, atom_id, actor, detail_json)
         VALUES ('purge_archived', ?1, 'reconcile', ?2)",
        params![id, detail.to_string()],
    )
    .map_err(fail)?;
    Ok(())
}

/// Body of `restore_archived`; the caller owns the transaction.
fn restore_atom(conn: &Connection, id: &str, embed_dim: usize) -> Result<bool> {
    let fail = |e: rusqlite::Error| KurultaiError::Store(format!("restore atom {id}: {e}"));
    let Some((row_json, embedding, labels, entities)) = conn
        .query_row(
            "SELECT row_json, embedding, labels_json, entities_json
             FROM atom_archive WHERE atom_id = ?1",
            [id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<Vec<u8>>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )
        .optional()
        .map_err(fail)?
    else {
        return Ok(false);
    };
    if load_atom_by_id(conn, id)?.is_some() {
        return Err(KurultaiError::Store(format!(
            "restore {id}: a live atom has this id"
        )));
    }
    let row: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&row_json)
        .map_err(|e| KurultaiError::Store(format!("restore {id}: archived row: {e}")))?;
    let columns: Vec<String> = atom_columns(conn)
        .map_err(fail)?
        .into_iter()
        .filter(|c| row.contains_key(c))
        .collect();
    let names: Vec<String> = columns.iter().map(|c| format!("\"{c}\"")).collect();
    let values: Vec<String> = columns
        .iter()
        .map(|c| format!("json_extract(?1, '$.{c}')"))
        .collect();
    conn.execute(
        &format!(
            "INSERT INTO knowledge_atoms ({}) VALUES ({})",
            names.join(", "),
            values.join(", ")
        ),
        [&row_json],
    )
    .map_err(fail)?;

    let text = |key: &str| row.get(key).and_then(|v| v.as_str());
    let holder: Option<String> = conn
        .query_row(
            &format!(
                "SELECT id FROM knowledge_atoms
                 WHERE content_hash = ?1 AND id <> ?2 AND {TRUSTED_HOLDER} LIMIT 1"
            ),
            params![text("content_hash").unwrap_or_default(), id],
            |r| r.get(0),
        )
        .optional()
        .map_err(fail)?;
    let (lane, reason) = restored_lane(
        text("quarantine_reason"),
        text("trust_lane").unwrap_or("quarantine"),
        holder.as_deref(),
    );
    conn.execute(
        "UPDATE knowledge_atoms SET trust_lane = ?1, quarantine_reason = ?2 WHERE id = ?3",
        params![lane, reason, id],
    )
    .map_err(fail)?;
    conn.execute(
        &format!(
            "UPDATE knowledge_atoms
             SET metadata_json = json_set(metadata_json, '$.{RESTORED_KEY}', '1')
             WHERE id = ?1"
        ),
        [id],
    )
    .map_err(fail)?;
    // A mark whose maker is gone would hide the row for good.
    conn.execute(
        "UPDATE knowledge_atoms SET superseded_at = NULL, superseded_by = NULL
         WHERE id = ?1 AND superseded_by NOT IN (
             SELECT id FROM knowledge_atoms
             WHERE id NOT IN (SELECT atom_id FROM atom_pending_removal))",
        [id],
    )
    .map_err(fail)?;
    conn.execute(
        "INSERT INTO atoms_fts(id, title, summary, content)
         SELECT id, title, summary, content FROM knowledge_atoms WHERE id = ?1",
        [id],
    )
    .map_err(fail)?;
    // A vector of another dimension cannot go back; the next index embeds anew.
    match embedding.filter(|e| e.len() == embed_dim * 4) {
        Some(embedding) => {
            conn.execute(
                "INSERT INTO atoms_vec(rowid, embedding)
                 SELECT rowid, ?2 FROM knowledge_atoms WHERE id = ?1",
                params![id, embedding],
            )
            .map_err(fail)?;
        }
        None => {
            conn.execute(
                "UPDATE knowledge_atoms SET embed_input_hash = NULL, embed_model = NULL
                 WHERE id = ?1",
                [id],
            )
            .map_err(fail)?;
        }
    }
    conn.execute(
        "INSERT OR IGNORE INTO atom_soft_labels (atom_id, label_id, score)
         SELECT ?1, json_extract(value, '$.label_id'), json_extract(value, '$.score')
         FROM json_each(?2)
         WHERE json_extract(value, '$.label_id') IN (SELECT id FROM label_vocab)",
        params![id, labels],
    )
    .map_err(fail)?;
    conn.execute(
        "UPDATE ontology_entities SET atom_id = ?1
         WHERE atom_id IS NULL AND id IN (SELECT value FROM json_each(?2))",
        params![id, entities],
    )
    .map_err(fail)?;
    conn.execute("DELETE FROM atom_archive WHERE atom_id = ?1", [id])
        .map_err(fail)?;
    conn.execute(
        "INSERT INTO quality_audit (action, atom_id, actor, detail_json)
         VALUES ('restore_archived', ?1, 'reconcile', '{}')",
        [id],
    )
    .map_err(fail)?;
    Ok(true)
}

/// Hub lane for single-row lookups; parameter `n` is the team id, NULL when
/// unscoped. Mirrors [`SearchFilter::admits`].
fn sqlite_team_lane_sql(n: usize) -> String {
    format!(
        "(?{n} IS NULL OR visibility = 'company' \
         OR (visibility = 'team' AND json_extract(metadata_json, '$.team_id') = ?{n}))"
    )
}

fn load_atom_by_source_id(
    conn: &Connection,
    source: &str,
    source_id: &str,
    hub_team_id: Option<&str>,
) -> Result<Option<KnowledgeAtom>> {
    let sql = format!(
        "SELECT {} FROM knowledge_atoms
         WHERE source = ?1 AND source_id = ?2 AND {} LIMIT 1",
        ATOM_COLUMNS,
        sqlite_team_lane_sql(3)
    );
    let mut atom = conn
        .query_row(&sql, params![source, source_id, hub_team_id], row_to_atom)
        .optional()
        .map_err(|e| KurultaiError::Store(format!("load_atom_by_source_id: {e}")))?;
    if let Some(ref mut a) = atom {
        a.soft_labels = load_soft_labels(conn, &a.id)?;
    }
    Ok(atom)
}

fn load_soft_labels(conn: &Connection, atom_id: &str) -> Result<Vec<SoftLabel>> {
    let mut stmt = conn
        .prepare(
            r#"
            SELECT v.id, v.name, s.score, v.aliases_json
            FROM atom_soft_labels s
            JOIN label_vocab v ON v.id = s.label_id
            WHERE s.atom_id = ?1
            ORDER BY s.score DESC, v.name COLLATE NOCASE
            "#,
        )
        .map_err(|e| KurultaiError::Store(format!("load_soft_labels prepare: {e}")))?;
    let rows = stmt
        .query_map([atom_id], |row| {
            let aliases_json: String = row.get(3)?;
            let aliases: Vec<String> = serde_json::from_str(&aliases_json).unwrap_or_default();
            Ok(SoftLabel {
                label_id: row.get(0)?,
                name: row.get(1)?,
                score: row.get::<_, f64>(2)? as f32,
                aliases,
            })
        })
        .map_err(|e| KurultaiError::Store(format!("load_soft_labels query: {e}")))?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|e| KurultaiError::Store(format!("load_soft_labels collect: {e}")))
}

fn attach_soft_labels(conn: &Connection, atoms: &mut [KnowledgeAtom]) -> Result<()> {
    for atom in atoms.iter_mut() {
        atom.soft_labels = load_soft_labels(conn, &atom.id)?;
    }
    Ok(())
}

fn ensure_label_id(conn: &Connection, name: &str, aliases: &[String]) -> Result<i64> {
    let name = name.trim();
    if name.is_empty() {
        return Err(KurultaiError::Store("soft label name empty".into()));
    }
    let existing: Option<i64> = conn
        .query_row(
            "SELECT id FROM label_vocab WHERE name = ?1 COLLATE NOCASE",
            [name],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| KurultaiError::Store(format!("label_vocab lookup: {e}")))?;
    if let Some(id) = existing {
        if !aliases.is_empty() {
            let aliases_json = serde_json::to_string(aliases)
                .map_err(|e| KurultaiError::Store(format!("aliases serialize: {e}")))?;
            conn.execute(
                "UPDATE label_vocab SET aliases_json = ?1 WHERE id = ?2",
                params![aliases_json, id],
            )
            .map_err(|e| KurultaiError::Store(format!("label_vocab aliases update: {e}")))?;
        }
        return Ok(id);
    }
    let aliases_json = serde_json::to_string(aliases)
        .map_err(|e| KurultaiError::Store(format!("aliases serialize: {e}")))?;
    conn.execute(
        "INSERT INTO label_vocab (name, aliases_json) VALUES (?1, ?2)",
        params![name, aliases_json],
    )
    .map_err(|e| KurultaiError::Store(format!("label_vocab insert: {e}")))?;
    Ok(conn.last_insert_rowid())
}

fn replace_soft_labels(conn: &Connection, atom_id: &str, labels: &[SoftLabel]) -> Result<()> {
    let normalized = normalize_soft_labels(labels);
    conn.execute("DELETE FROM atom_soft_labels WHERE atom_id = ?1", [atom_id])
        .map_err(|e| KurultaiError::Store(format!("soft_labels delete: {e}")))?;
    for label in &normalized {
        let id = ensure_label_id(conn, &label.name, &label.aliases)?;
        conn.execute(
            "INSERT OR REPLACE INTO atom_soft_labels (atom_id, label_id, score) VALUES (?1, ?2, ?3)",
            params![atom_id, id, label.score as f64],
        )
        .map_err(|e| KurultaiError::Store(format!("soft_labels insert: {e}")))?;
    }
    Ok(())
}

fn embedding_f32s_from_blob(bytes: &[u8]) -> Result<Vec<f32>> {
    if !bytes.len().is_multiple_of(4) {
        return Err(KurultaiError::Store(format!(
            "embedding blob length {} not divisible by 4",
            bytes.len()
        )));
    }
    let mut out = Vec::with_capacity(bytes.len() / 4);
    let (chunks, remainder) = bytes.as_chunks();
    debug_assert!(remainder.is_empty());
    for chunk in chunks {
        out.push(f32::from_le_bytes(*chunk));
    }
    Ok(out)
}

fn unknown_db_table(table: &str) -> KurultaiError {
    KurultaiError::Store(format!(
        "unknown db table '{table}' (allowed: atoms, links)"
    ))
}

/// Exact-match and text filters for the atoms browse; placeholders bind in order.
fn db_atom_where(browse: &DbBrowse) -> (String, Vec<rusqlite::types::Value>) {
    let mut wh: Vec<&str> = Vec::new();
    let mut binds: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(q) = browse.q.as_deref() {
        let pat = format!("%{}%", q.trim());
        wh.push("(title LIKE ? OR source LIKE ? OR tags_json LIKE ?)");
        for _ in 0..3 {
            binds.push(pat.clone().into());
        }
    }
    if let Some(l) = browse
        .lane
        .as_deref()
        .filter(|l| matches!(*l, "trusted" | "quarantine"))
    {
        wh.push("trust_lane = ?");
        binds.push(l.to_string().into());
    }
    if let Some(source) = browse.source.as_deref().filter(|s| !s.is_empty()) {
        wh.push("source = ?");
        binds.push(source.to_string().into());
    }
    let where_sql = if wh.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", wh.join(" AND "))
    };
    (where_sql, binds)
}

fn db_memory_tier(browse: &DbBrowse) -> Option<MemoryTier> {
    browse.tier.as_deref().and_then(MemoryTier::parse)
}

/// [`classify_atom`] over the columns it reads, without loading content.
fn classify_columns(
    source: &str,
    tags_json: &str,
    trust_lane: &str,
    indexed_at: &str,
    last_accessed_at: Option<&str>,
    now: DateTime<Utc>,
    policy: &TierPolicy,
) -> MemoryTier {
    let indexed_at = parse_dt(indexed_at);
    let last_accessed_at = parse_last_accessed(last_accessed_at.unwrap_or(""), indexed_at);
    let atom = KnowledgeAtom {
        source: source.to_string(),
        tags: serde_json::from_str(tags_json).unwrap_or_default(),
        trust_lane: TrustLane::parse(trust_lane),
        indexed_at,
        last_accessed_at,
        ..Default::default()
    };
    classify_atom(&atom, now, policy)
}

/// [`classify_columns`] over a row selected with those column names.
fn row_memory_tier(
    row: &rusqlite::Row<'_>,
    now: DateTime<Utc>,
    policy: &TierPolicy,
) -> rusqlite::Result<MemoryTier> {
    let source: String = row.get("source")?;
    let tags_json: String = row.get("tags_json")?;
    let trust_lane: String = row.get("trust_lane")?;
    let indexed_at: String = row.get("indexed_at")?;
    let last_accessed_at: Option<String> = row.get("last_accessed_at")?;
    Ok(classify_columns(
        &source,
        &tags_json,
        &trust_lane,
        &indexed_at,
        last_accessed_at.as_deref(),
        now,
        policy,
    ))
}

/// A row never touched since indexing has an empty `last_accessed_at`.
fn parse_last_accessed(raw: &str, indexed: DateTime<Utc>) -> DateTime<Utc> {
    if raw.is_empty() {
        indexed
    } else {
        parse_dt(raw)
    }
}

/// Every derived shared-tag link matching `browse`, sorted, unpaged.
fn db_link_rows(conn: &Connection, browse: &DbBrowse) -> Result<Vec<serde_json::Value>> {
    let (sort, desc, q) = (browse.sort.as_str(), browse.desc, browse.q.as_deref());
    let mut stmt = conn
        .prepare(
            "SELECT id, title, tags_json FROM knowledge_atoms \
             WHERE trust_lane = 'trusted'",
        )
        .map_err(|e| KurultaiError::Store(format!("db_rows links: {e}")))?;
    let atoms: Vec<(String, String, Vec<String>)> = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|e| KurultaiError::Store(format!("db_rows links: {e}")))?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|e| KurultaiError::Store(format!("db_rows links: {e}")))?
        .into_iter()
        .map(|(id, title, tags_json)| {
            let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
            (id, title, tags)
        })
        .collect();

    let mut tag_index: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, (_, _, tags)) in atoms.iter().enumerate() {
        for t in tags {
            tag_index.entry(t.as_str()).or_default().push(i);
        }
    }
    let mut pair: HashMap<(usize, usize), Vec<String>> = HashMap::new();
    for (t, ids) in &tag_index {
        for i in 0..ids.len().min(30) {
            for j in (i + 1)..ids.len().min(30) {
                let (a, b) = if ids[i] < ids[j] {
                    (ids[i], ids[j])
                } else {
                    (ids[j], ids[i])
                };
                pair.entry((a, b)).or_default().push((*t).to_string());
            }
        }
    }
    let qlc = q.map(|s| s.trim().to_lowercase()).unwrap_or_default();
    let mut rows: Vec<serde_json::Value> = pair
        .into_iter()
        .map(|((a, b), tags)| {
            serde_json::json!({
                "a": atoms[a].0,
                "a_title": atoms[a].1,
                "b": atoms[b].0,
                "b_title": atoms[b].1,
                "shared_tags": tags,
                "strength": tags.len(),
            })
        })
        .filter(|v| {
            qlc.is_empty()
                || v["a_title"]
                    .as_str()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&qlc)
                || v["b_title"]
                    .as_str()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&qlc)
                || v["shared_tags"]
                    .as_array()
                    .map(|t| {
                        t.iter()
                            .any(|x| x.as_str().unwrap_or("").to_lowercase().contains(&qlc))
                    })
                    .unwrap_or(false)
        })
        .collect();
    match (sort, desc) {
        ("a", false) => rows.sort_by(|x, y| x["a_title"].as_str().cmp(&y["a_title"].as_str())),
        ("a", true) => rows.sort_by(|x, y| y["a_title"].as_str().cmp(&x["a_title"].as_str())),
        ("b", false) => rows.sort_by(|x, y| x["b_title"].as_str().cmp(&y["b_title"].as_str())),
        ("b", true) => rows.sort_by(|x, y| y["b_title"].as_str().cmp(&x["b_title"].as_str())),
        (_, false) => rows.sort_by(|x, y| x["strength"].as_u64().cmp(&y["strength"].as_u64())),
        (_, true) => rows.sort_by(|x, y| y["strength"].as_u64().cmp(&x["strength"].as_u64())),
    }
    Ok(rows)
}

fn row_to_atom(row: &rusqlite::Row<'_>) -> rusqlite::Result<KnowledgeAtom> {
    let tags_json: String = row.get(8)?;
    let metadata_json: String = row.get(11)?;
    let source_updated_at: String = row.get(9)?;
    let indexed_at: String = row.get(10)?;
    let trust_lane: String = row.get(12)?;
    let quarantine_reason: Option<String> = row.get(13)?;
    let last_accessed_raw: String = row.get(14).unwrap_or_default();
    let visibility_raw: String = row.get(15).unwrap_or_else(|_| "personal".into());
    let corpus_tier_raw: String = row.get(16).unwrap_or_else(|_| "public".into());
    let visibility_labels_json: String = row.get(17).unwrap_or_else(|_| "[]".into());

    let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
    let metadata: HashMap<String, String> =
        serde_json::from_str(&metadata_json).unwrap_or_default();
    let indexed = parse_dt(&indexed_at);
    let last_accessed_at = parse_last_accessed(&last_accessed_raw, indexed);

    Ok(KnowledgeAtom {
        embed_model: None,
        id: row.get(0)?,
        source: row.get(1)?,
        source_id: row.get(2)?,
        title: row.get(3)?,
        summary: row.get(4)?,
        content: row.get(5)?,
        question: row.get(6)?,
        resolution: row.get(7)?,
        tags,
        source_updated_at: parse_dt(&source_updated_at),
        indexed_at: indexed,
        last_accessed_at,
        embedding: None, // not loaded on read path by default (token budget)
        metadata,
        trust_lane: TrustLane::parse(&trust_lane),
        quarantine_reason,
        soft_labels: Vec::new(),
        corpus_tier: CorpusTier::parse(&corpus_tier_raw),
        visibility_labels: serde_json::from_str(&visibility_labels_json).unwrap_or_default(),
        visibility: VisibilityScope::parse(&visibility_raw),
        superseded_at: row
            .get::<_, Option<String>>(18)
            .unwrap_or(None)
            .as_deref()
            .map(parse_dt),
        superseded_by: row.get(19).unwrap_or(None),
        provenance: row
            .get::<_, String>(20)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default(),
    })
}

fn row_to_thread(row: &rusqlite::Row<'_>) -> rusqlite::Result<Thread> {
    let parent: Option<String> = row.get(2)?;
    Ok(Thread {
        id: row.get(0)?,
        name: row.get(1)?,
        parent_thread_id: parent.filter(|s| !s.is_empty()),
        turn_cap: row.get::<_, i64>(3)? as u32,
        turns_used: row.get::<_, i64>(4)? as u32,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

fn row_to_message(row: &rusqlite::Row<'_>) -> rusqlite::Result<Message> {
    let parent: Option<String> = row.get(3)?;
    let kind_raw: String = row.get(4)?;
    let request_reply: i32 = row.get(6)?;
    let repo: Option<String> = row.get(9)?;
    let instance_id: Option<String> = row.get(10)?;
    Ok(Message {
        id: row.get(0)?,
        thread_id: row.get(1)?,
        agent_id: row.get(2)?,
        parent_id: parent.filter(|s| !s.is_empty()),
        kind: MessageKind::parse(&kind_raw),
        content: row.get(5)?,
        request_reply: request_reply != 0,
        turns_consumed: row.get::<_, i64>(7)? as u32,
        created_at: row.get(8)?,
        repo: repo.filter(|s| !s.is_empty()),
        instance_id: instance_id.filter(|s| !s.is_empty()),
        agent_codename: row.get::<_, String>(11).unwrap_or_default(),
    })
}

fn parse_dt(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

// ── Ingestion staging implementations ──────────────────────────────────────

impl SqliteVecStore {
    /// Record a new ingestion job with status `'pending'`; returns new row `id`.
    fn record_ingestion_start_sync(
        conn: &Connection,
        batch_id: &str,
        source: &str,
        file_path: &str,
    ) -> Result<i64> {
        conn.execute(
            "INSERT INTO ingestion_jobs (batch_id, source, file_path, status) \
             VALUES (?1, ?2, ?3, 'pending')",
            params![batch_id, source, file_path],
        )
        .map_err(|e| KurultaiError::Store(format!("record_ingestion_start insert: {e}")))?;
        let id = conn.last_insert_rowid();
        Ok(id)
    }

    /// Mark job completed or failed; sets `completed_at = datetime('now')`.
    fn record_ingestion_finish_sync(
        conn: &Connection,
        job_id: i64,
        atoms_count: Option<i64>,
        error_message: Option<&str>,
    ) -> Result<()> {
        let (status, err_msg) = match error_message {
            Some(msg) => ("failed", Some(msg)),
            None => ("completed", None),
        };
        conn.execute(
            "UPDATE ingestion_jobs \
             SET status = ?1, atoms_count = ?2, error_message = ?3, \
                 completed_at = datetime('now') \
             WHERE id = ?4",
            params![status, atoms_count, err_msg, job_id],
        )
        .map_err(|e| KurultaiError::Store(format!("record_ingestion_finish update: {e}")))?;
        Ok(())
    }

    /// Query all rows with `status = 'pending'`.
    fn list_pending_ingestion_jobs_sync(conn: &Connection) -> Result<Vec<IngestionJob>> {
        let mut stmt = conn
            .prepare(
                "SELECT id, batch_id, source, file_path, status, atoms_count, \
                        error_message, created_at, completed_at \
                 FROM ingestion_jobs WHERE status = 'pending' ORDER BY id ASC",
            )
            .map_err(|e| {
                KurultaiError::Store(format!("list_pending_ingestion_jobs prepare: {e}"))
            })?;
        let rows = stmt
            .query_map([], |row| {
                Ok(IngestionJob {
                    id: row.get(0)?,
                    batch_id: row.get(1)?,
                    source: row.get(2)?,
                    file_path: row.get(3)?,
                    status: row.get(4)?,
                    atoms_count: row.get(5)?,
                    error_message: row.get(6)?,
                    created_at: row.get(7)?,
                    completed_at: row.get(8)?,
                })
            })
            .map_err(|e| KurultaiError::Store(format!("list_pending_ingestion_jobs query: {e}")))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| KurultaiError::Store(format!("list_pending_ingestion_jobs collect: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use std::collections::HashMap;

    fn sample_atom(id: &str, title: &str, content: &str, emb: Option<Vec<f32>>) -> KnowledgeAtom {
        KnowledgeAtom {
            id: id.into(),
            source: "markdown".into(),
            source_id: format!("/{id}.md"),
            title: title.into(),
            summary: content.chars().take(80).collect(),
            content: content.into(),
            question: None,
            resolution: None,
            tags: vec!["test".into()],
            soft_labels: vec![],
            source_updated_at: Utc::now(),
            indexed_at: Utc::now(),
            embedding: emb,
            metadata: HashMap::new(),
            ..Default::default()
        }
    }

    #[test]
    fn provenance_scope_whitespace_grant_falls_back_to_codename() {
        let cred = AgentCredential {
            agent: Agent {
                id: "a1".into(),
                codename: "cursor".into(),
                created_at: "now".into(),
            },
            instance_id: Some("seat-1".into()),
            scope_device_id: Some("seat-1".into()),
            scope_agent_id: Some("   ".into()),
        };
        let scope = cred.provenance_scope();
        assert_eq!(scope.agent_id.as_deref(), Some("cursor"));
    }

    #[test]
    fn provenance_scope_keeps_default_instance_as_device() {
        let cred = AgentCredential {
            agent: Agent {
                id: "a1".into(),
                codename: "cursor".into(),
                created_at: "now".into(),
            },
            instance_id: Some("default".into()),
            scope_device_id: Some("default".into()),
            scope_agent_id: Some("cursor".into()),
        };
        let scope = cred.provenance_scope();
        assert_eq!(scope.device_id.as_deref(), Some("default"));
    }

    #[test]
    fn hub_team_filter_on_atom_visible() {
        use crate::types::VisibilityScope;
        let filter = SearchFilter::default().with_hub_team(Some("eng"));
        let mut team = sample_atom("t1", "team doc", "body", None);
        team.visibility = VisibilityScope::Team;
        team.metadata.insert("team_id".into(), "eng".into());
        let mut sales = sample_atom("t2", "sales doc", "body", None);
        sales.visibility = VisibilityScope::Team;
        sales.metadata.insert("team_id".into(), "sales".into());
        assert!(filter.atom_visible(&team));
        assert!(!filter.atom_visible(&sales));
    }

    #[tokio::test]
    async fn list_atoms_visible_fills_limit_after_scope_filter() {
        let store = temp_store(4);
        for i in 0..5 {
            let mut a = sample_atom(&format!("hid-{i}"), "t", "c", None);
            a.provenance.agent_id = Some(if i < 3 {
                "cursor".into()
            } else {
                "other".into()
            });
            store.upsert(&a).await.unwrap();
        }
        let filter = SearchFilter::default();
        let _guard = crate::testutil::EnvGuard::set("KURULTAI_FEATURE_PROVENANCE_SCOPE", "1");
        let filter = filter.with_provenance_caller(
            Some(&crate::provenance::ProvenanceScope {
                agent_id: Some("cursor".into()),
                device_id: None,
            }),
            None,
        );
        let visible = store.list_atoms_visible_sync(2, filter).unwrap();
        assert_eq!(visible.len(), 2);
        assert!(visible
            .iter()
            .all(|a| a.provenance.agent_id.as_deref() == Some("cursor")));
    }

    #[tokio::test]
    async fn list_atoms_visible_returns_newest_first_not_id_order() {
        let store = temp_store(4);
        let base = chrono::Utc::now();
        // id order (a, b, c, d) is the reverse of age: `d` is the newest.
        for (age_hours, id) in [(4, "a"), (3, "b"), (2, "c"), (1, "d")] {
            let mut atom = sample_atom(id, "t", "c", None);
            atom.indexed_at = base - chrono::Duration::hours(age_hours);
            store.upsert(&atom).await.unwrap();
        }

        let visible = store
            .list_atoms_visible(2, SearchFilter::default())
            .await
            .unwrap();

        let ids: Vec<&str> = visible.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["d", "c"]);
    }

    #[tokio::test]
    async fn list_atoms_visible_keeps_newest_first_across_scope_refetch() {
        let store = temp_store(4);
        let base = chrono::Utc::now();
        // Newest rows belong to another agent, so the first fetch cannot fill `limit`.
        for (age_hours, id, agent) in [
            (6, "a", "cursor"),
            (5, "b", "cursor"),
            (4, "c", "cursor"),
            (3, "d", "other"),
            (2, "e", "other"),
            (1, "f", "other"),
        ] {
            let mut atom = sample_atom(id, "t", "c", None);
            atom.indexed_at = base - chrono::Duration::hours(age_hours);
            atom.provenance.agent_id = Some(agent.into());
            store.upsert(&atom).await.unwrap();
        }
        let _guard = crate::testutil::EnvGuard::set("KURULTAI_FEATURE_PROVENANCE_SCOPE", "1");
        let filter = SearchFilter::default().with_provenance_caller(
            Some(&crate::provenance::ProvenanceScope {
                agent_id: Some("cursor".into()),
                device_id: None,
            }),
            None,
        );

        let visible = store.list_atoms_visible(2, filter).await.unwrap();

        let ids: Vec<&str> = visible.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["c", "b"]);
    }

    #[test]
    fn list_atoms_visible_sync_batch_never_clamp_panics() {
        let store = temp_store(4);
        let filter = SearchFilter::default();
        let _ = store.list_atoms_visible_sync(5_000, filter);
    }

    #[test]
    fn provenance_caller_filter_hides_other_agent_atoms() {
        use crate::testutil::EnvGuard;
        use crate::write_policy::{WriteContext, WriteMode, WriteTransport};
        let _g = EnvGuard::set("KURULTAI_FEATURE_PROVENANCE_SCOPE", "1");
        let mut atom = KnowledgeAtom::default();
        atom.provenance.agent_id = Some("hermes".into());
        atom.provenance.device_id = Some("d1".into());
        atom.provenance.capture_kind = "agent_write".into();
        let ctx = WriteContext {
            agent_id: Some("cursor".into()),
            device_id: Some("d1".into()),
            namespace: None,
            transport: WriteTransport::Mcp,
            mode: WriteMode::Solo,
            conversation_id: None,
            message_id: None,
            proposer: None,
            governor_bypass: false,
        };
        let filter = SearchFilter::default().with_provenance_caller(None, Some(&ctx));
        assert!(!filter.atom_visible(&atom));
    }

    fn temp_store(dim: usize) -> SqliteVecStore {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kurultai-store-test-{}-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        SqliteVecStore::open(dir.join("store.db"), dim).unwrap()
    }

    #[tokio::test]
    async fn agent_seat_token_issue_resolve_revoke() {
        let store = temp_store(4);

        // Two seats under one codename — never a `devin-2` row.
        let (a1, key1) = store
            .issue_agent_seat_token("devin", "laptop-a", "luke@x")
            .await
            .unwrap();
        let (a2, key2) = store
            .issue_agent_seat_token("devin", "desktop-b", "luke@x")
            .await
            .unwrap();
        assert_eq!(a1.id, a2.id, "seats share the codename agent row");
        assert_eq!(a1.codename, "devin");
        assert_eq!(store.list_agents().await.unwrap().len(), 1);

        // Both seat keys resolve to the same agent.
        let h1 = sha256_hex(&key1);
        let h2 = sha256_hex(&key2);
        assert_eq!(
            store
                .resolve_agent_by_key_hash(&h1)
                .await
                .unwrap()
                .unwrap()
                .id,
            a1.id
        );
        assert_eq!(
            store
                .resolve_agent_by_key_hash(&h2)
                .await
                .unwrap()
                .unwrap()
                .id,
            a1.id
        );

        // Revoking one seat leaves the other working.
        let n = store.revoke_agent("devin", Some("laptop-a")).await.unwrap();
        assert_eq!(n, 1);
        assert!(store
            .resolve_agent_by_key_hash(&h1)
            .await
            .unwrap()
            .is_none());
        assert!(store
            .resolve_agent_by_key_hash(&h2)
            .await
            .unwrap()
            .is_some());

        // Re-issue on the same seat revives it (rotation).
        let (_a, key1b) = store
            .issue_agent_seat_token("devin", "laptop-a", "luke@x")
            .await
            .unwrap();
        assert!(store
            .resolve_agent_by_key_hash(&sha256_hex(&key1b))
            .await
            .unwrap()
            .is_some());

        // Codename-wide revoke kills every seat + primary key.
        let n = store.revoke_agent("devin", None).await.unwrap();
        assert!(n >= 2);
        assert!(store
            .resolve_agent_by_key_hash(&sha256_hex(&key1b))
            .await
            .unwrap()
            .is_none());
        assert!(store
            .resolve_agent_by_key_hash(&h2)
            .await
            .unwrap()
            .is_none());
        assert_eq!(store.revoke_agent("nobody", None).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn device_flow_pending_approve_deny_exchange() {
        let store = temp_store(4);
        let flow = store
            .create_device_flow("cursor", "kurultai-cli", "seat-1", 600)
            .await
            .unwrap();
        assert_eq!(flow.status, "pending");
        assert_eq!(flow.instance_id, "seat-1");
        assert_eq!(flow.user_code.len(), 8);

        let fetched = store
            .get_device_flow_by_device_code(&flow.device_code)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fetched.instance_id, "seat-1");
        assert_eq!(fetched.status, "pending");

        store
            .approve_device_flow(&flow.user_code, "luke@x")
            .await
            .unwrap();
        let approved = store
            .get_device_flow_by_user_code(&flow.user_code)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(approved.status, "approved");
        assert_eq!(approved.approved_by.as_deref(), Some("luke@x"));

        store
            .exchange_device_flow(&flow.device_code, "hash", "agent-1")
            .await
            .unwrap();
        // Deny on a decided flow errors.
        assert!(store
            .deny_device_flow(&flow.user_code, "luke@x")
            .await
            .is_err());

        // Deny path on a fresh flow.
        let flow2 = store
            .create_device_flow("claude", "kurultai-cli", "", 600)
            .await
            .unwrap();
        store
            .deny_device_flow(&flow2.user_code, "luke@x")
            .await
            .unwrap();
        assert_eq!(
            store
                .get_device_flow_by_user_code(&flow2.user_code)
                .await
                .unwrap()
                .unwrap()
                .status,
            "denied"
        );
    }

    #[tokio::test]
    async fn upsert_and_get_by_id() {
        let store = temp_store(4);
        let atom = sample_atom(
            "a1",
            "Hello",
            "unique phrase alpha",
            Some(vec![0.1, 0.2, 0.3, 0.4]),
        );
        store.upsert(&atom).await.unwrap();
        assert_eq!(store.count().await.unwrap(), 1);
        let loaded = store.get_by_id("a1").unwrap().expect("atom present");
        assert_eq!(loaded.title, "Hello");
        assert_eq!(loaded.content, "unique phrase alpha");
    }

    #[tokio::test]
    async fn upsert_updates_existing() {
        let store = temp_store(4);
        let mut atom = sample_atom("a1", "V1", "content one", Some(vec![1.0, 0.0, 0.0, 0.0]));
        store.upsert(&atom).await.unwrap();
        atom.title = "V2".into();
        atom.content = "content two".into();
        store.upsert(&atom).await.unwrap();
        assert_eq!(store.count().await.unwrap(), 1);
        let loaded = store.get_by_id("a1").unwrap().unwrap();
        assert_eq!(loaded.title, "V2");
        assert_eq!(loaded.content, "content two");
    }

    #[test]
    fn chunk_neighbor_lookup_uses_the_expression_index() {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap();
        let conn = store.read().unwrap();
        let mut stmt = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {}", chunk_meta_sql()))
            .unwrap();
        let plan: Vec<String> = stmt
            .query_map(params!["s", "p", 0_i64, None::<String>], |r| r.get(3))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        let plan = plan.join("\n");
        assert!(
            plan.contains("idx_atoms_chunk (source=? AND <expr>=? AND <expr>=?)"),
            "neighbor lookup scans the whole source: {plan}"
        );
    }

    #[test]
    fn chunk_neighbor_batch_lookup_uses_the_expression_index() {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap();
        let conn = store.read().unwrap();
        let mut stmt = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {}", chunk_neighbors_sql(2)))
            .unwrap();
        let plan: Vec<String> = stmt
            .query_map(params!["s", "p", 0_i64, 1_i64, None::<String>], |r| {
                r.get(3)
            })
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        let plan = plan.join("\n");
        assert!(
            plan.contains("idx_atoms_chunk (source=? AND <expr>=? AND <expr>=?)"),
            "neighbor batch lookup scans the whole source: {plan}"
        );
    }

    #[tokio::test]
    async fn chunk_neighbors_span_multiple_sqlite_batches() {
        let store = temp_store(4);
        let last = IN_CHUNK as u32 + 5;
        let atoms: Vec<KnowledgeAtom> = (0..=last)
            .map(|idx| {
                let mut atom =
                    sample_atom(&format!("c{idx}"), "big", &format!("neighbor {idx}"), None);
                atom.visibility = VisibilityScope::Team;
                atom.metadata.insert("team_id".into(), "eng".into());
                atom.metadata.insert("rel_path".into(), "big.md".into());
                atom.metadata.insert("chunk_index".into(), idx.to_string());
                atom
            })
            .collect();
        store.upsert_batch(&atoms).await.unwrap();
        let requests: Vec<ChunkNeighborRequest> = (0..=last)
            .map(|idx| ChunkNeighborRequest {
                atom_id: format!("hit{idx}"),
                source: "markdown".into(),
                rel_path: "big.md".into(),
                chunk_index: idx,
                direction: ChunkNeighborDirection::Prev,
            })
            .collect();
        let filter = SearchFilter::default().with_hub_team(Some("eng"));
        let got = store.get_chunk_neighbors(&requests, &filter).await.unwrap();
        assert_eq!(got.len(), requests.len());
        for req in &requests {
            let atom = got
                .get(&(req.atom_id.clone(), req.direction))
                .expect("neighbor returned");
            assert_eq!(atom.id, format!("c{}", req.chunk_index));
        }
    }

    #[test]
    fn open_survives_metadata_the_chunk_index_cannot_parse() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.db");
        let store = SqliteVecStore::open(path.clone(), 4).unwrap();
        store
            .lock()
            .unwrap()
            .execute_batch(
                "DROP INDEX idx_atoms_chunk;
                 INSERT INTO knowledge_atoms
                     (id, source, source_id, title, summary, content, source_updated_at, indexed_at, metadata_json)
                 VALUES ('bad', 's', 'i', 't', '', 'c', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', '');",
            )
            .unwrap();
        drop(store);
        SqliteVecStore::open(path, 4).unwrap();
    }

    #[test]
    fn default_open_leaves_the_reader_pool_empty() {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap();
        assert!(store.readers.get().is_none());
        assert_eq!(store.open_reader_count(), 0);
        assert_eq!(store.count_sync().unwrap(), 0);
    }

    #[test]
    fn deferred_lazy_pool_stays_empty_through_bootstrap_reads() {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap();
        for _ in 0..3 {
            assert_eq!(store.count_sync().unwrap(), 0);
        }
        assert_eq!(store.open_reader_count(), 0);
        store.enable_lazy_reader_pool();
        assert_eq!(store.open_reader_count(), 0);
        assert_eq!(store.count_sync().unwrap(), 0);
        assert_eq!(store.open_reader_count(), 1);
    }

    #[test]
    fn lazy_pool_opens_one_sequential_reader_and_caps_concurrency() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(
            SqliteVecStore::open_with_reader_pool(
                dir.path().join("store.db"),
                4,
                ReaderPoolMode::Lazy,
            )
            .unwrap(),
        );
        assert_eq!(store.open_reader_count(), 0);
        let cap = store.readers.get().unwrap().len();
        assert!((2..=MAX_READ_CONNS).contains(&cap));

        for _ in 0..4 {
            let guard = store.read().unwrap();
            assert_eq!(store.open_reader_count(), 1);
            drop(guard);
        }

        let (tx, rx) = std::sync::mpsc::channel();
        let barrier = Arc::new(std::sync::Barrier::new(cap + 1));
        std::thread::scope(|scope| {
            for _ in 0..cap {
                let store = Arc::clone(&store);
                let tx = tx.clone();
                let barrier = Arc::clone(&barrier);
                scope.spawn(move || {
                    let guard = store.read().unwrap();
                    tx.send(()).unwrap();
                    barrier.wait();
                    drop(guard);
                });
            }
            for _ in 0..cap {
                rx.recv_timeout(std::time::Duration::from_secs(10))
                    .expect("all lazy readers opened concurrently");
            }
            assert_eq!(store.open_reader_count(), cap);
            assert!(store.open_reader_count() <= MAX_READ_CONNS);
            barrier.wait();
        });
    }

    #[test]
    fn lazy_pool_search_reads_do_not_wait_on_the_writer_connection() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(
            SqliteVecStore::open_with_reader_pool(
                dir.path().join("store.db"),
                4,
                ReaderPoolMode::Lazy,
            )
            .unwrap(),
        );
        let writer = store.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = Arc::clone(&store);
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap();
            rt.block_on(async {
                let filter = SearchFilter::default();
                reader
                    .fts_search_ids("deploy", 10, filter.clone())
                    .await
                    .unwrap();
                reader.get_many(&["missing".into()]).await.unwrap();
                reader
                    .get_by_chunk_meta_scoped("s", "p", 0, &filter)
                    .await
                    .unwrap();
            });
            tx.send(()).unwrap();
        });
        let finished = rx.recv_timeout(std::time::Duration::from_secs(10));
        drop(writer);
        thread.join().unwrap();
        assert!(finished.is_ok(), "a search read blocked on the writer lock");
        assert_eq!(store.open_reader_count(), 1);
    }

    #[test]
    fn default_store_reads_while_another_connection_holds_a_write_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.db");
        let store = Arc::new(SqliteVecStore::open(path.clone(), 4).unwrap());
        assert!(store.readers.get().is_none());

        let other = Connection::open(&path).unwrap();
        other.execute_batch("BEGIN IMMEDIATE;").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = Arc::clone(&store);
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap();
            rt.block_on(async {
                reader
                    .fts_search_ids("deploy", 10, SearchFilter::default())
                    .await
                    .unwrap();
            });
            tx.send(()).unwrap();
        });
        let finished = rx.recv_timeout(std::time::Duration::from_secs(10));
        let _ = other.execute_batch("ROLLBACK;");
        thread.join().unwrap();
        assert!(
            finished.is_ok(),
            "default writer-backed read blocked on another connection's write lock"
        );
        assert_eq!(store.open_reader_count(), 0);
    }

    #[test]
    fn writer_caps_the_wal_left_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap();
        assert_eq!(
            store.pragma_i64("journal_size_limit").unwrap(),
            WAL_SIZE_LIMIT_BYTES
        );
    }

    #[tokio::test]
    async fn checkpoint_wal_copies_the_log_into_the_database() {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap();
        store
            .upsert(&sample_atom("a", "t", "c", None))
            .await
            .unwrap();
        store.checkpoint_wal().await.unwrap();
        // Without its WAL, the database file holds only checkpointed pages.
        let copy = dir.path().join("copy.db");
        std::fs::copy(dir.path().join("store.db"), &copy).unwrap();
        let rows: i64 = Connection::open(copy)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM knowledge_atoms", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 1);
    }

    #[test]
    fn reads_recover_a_poisoned_reader() {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteVecStore::open_with_reader_pool(
            dir.path().join("store.db"),
            4,
            ReaderPoolMode::Lazy,
        )
        .unwrap();
        // Prime the first lazy slot, then poison it.
        assert_eq!(store.count_sync().unwrap(), 0);
        assert_eq!(store.open_reader_count(), 1);
        let panicked = std::thread::scope(|s| {
            s.spawn(|| {
                let _held = store.readers.get().unwrap()[0].lock().unwrap();
                panic!("poison this reader");
            })
            .join()
        });
        assert!(panicked.is_err() && store.readers.get().unwrap()[0].is_poisoned());
        assert_eq!(store.count_sync().unwrap(), 0);
    }

    #[test]
    fn reader_open_failure_falls_back_to_the_writer() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = SqliteVecStore::open_with_reader_pool(
            dir.path().join("store.db"),
            4,
            ReaderPoolMode::Lazy,
        )
        .unwrap();
        let unopenable = dir.path().join("missing").join("store.db");
        assert!(open_lazy_reader(&unopenable).is_err());
        store.path = unopenable;
        assert_eq!(store.count_sync().unwrap(), 0);
        assert_eq!(store.open_reader_count(), 0);
    }

    #[test]
    fn sanitize_fts_query_leaves_normal_queries_as_typed() {
        assert_eq!(
            sanitize_fts_query("the deploy deploy of kt-hammer_v2 (NOT)"),
            r#""deploy" "deploy" "kt-hammer_v2" "NOT""#
        );
    }

    #[test]
    fn sanitize_fts_query_bounds_term_count() {
        let repeated = "test Test ".repeat(5_000);
        assert_eq!(sanitize_fts_query(&repeated), r#""test""#);

        let distinct: Vec<String> = (0..500).map(|i| format!("t{i}")).collect();
        let out = sanitize_fts_query(&distinct.join(" "));
        assert_eq!(out.split(' ').count(), MAX_FTS_TERMS);
        assert!(out.starts_with(r#""t0" "t1""#));
    }

    #[test]
    fn sanitize_fts_query_bounds_phrase_words() {
        let chain = "a-".repeat(1_000) + " tail";
        let out = sanitize_fts_query(&chain);
        assert_eq!(out.matches('a').count(), MAX_FTS_WORDS);
        assert!(!out.contains("tail"));

        let phrases = "é_é_é ".repeat(10) + &"x-y-z ".repeat(30);
        let out = sanitize_fts_query(&phrases);
        let words = out
            .split(['"', ' ', '-', '_'])
            .filter(|w| !w.is_empty())
            .count();
        assert!(words <= MAX_FTS_WORDS, "{words} words in {out}");
    }

    #[tokio::test]
    async fn fts_search_matches_keywords() {
        let store = temp_store(4);
        store
            .upsert(&sample_atom(
                "a1",
                "Migration Guide",
                "how to run database migration scripts",
                None,
            ))
            .await
            .unwrap();
        store
            .upsert(&sample_atom("a2", "Cooking", "how to boil pasta", None))
            .await
            .unwrap();

        let hits = store
            .fts_search("database migration", 10, SearchFilter::default())
            .await
            .unwrap();
        assert!(!hits.is_empty(), "expected FTS hit");
        assert_eq!(hits[0].0.id, "a1");
    }

    #[tokio::test]
    async fn fts_search_ids_then_get_many() {
        let store = temp_store(4);
        store
            .upsert(&sample_atom(
                "a1",
                "Migration Guide",
                "how to run database migration scripts",
                None,
            ))
            .await
            .unwrap();
        let ranks = store
            .fts_search_ids("database migration", 10, SearchFilter::default())
            .await
            .unwrap();
        assert_eq!(ranks[0].0, "a1");
        let atoms = store
            .get_many(&ranks.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>())
            .await
            .unwrap();
        assert_eq!(atoms[0].title, "Migration Guide");
        let missing = store.get_many(&["no-such-id".into()]).await.unwrap();
        assert!(missing.is_empty());
    }

    /// The KNN window keeps widening for a team caller, so another team's closer
    /// neighbours do not push its own atom out.
    #[tokio::test]
    async fn vector_search_team_lane_survives_crowding() {
        let store = temp_store(4);
        let team_atom = |id: &str, team: &str, emb: [f32; 4]| {
            let mut atom = sample_atom(id, id, "vector lane", Some(emb.to_vec()));
            atom.visibility = VisibilityScope::Team;
            atom.metadata.insert("team_id".into(), team.into());
            atom
        };
        // Far more than the first KNN window (48 here).
        for i in 0..200 {
            let near = 0.9 - i as f32 * 0.001;
            store
                .upsert(&team_atom(&format!("sales-{i}"), "sales", [near; 4]))
                .await
                .unwrap();
        }
        store
            .upsert(&team_atom("eng-far", "eng", [0.2; 4]))
            .await
            .unwrap();

        let hits = store
            .vector_search_ids(
                &[0.9; 4],
                2,
                SearchFilter::default().with_hub_team(Some("eng")),
            )
            .await
            .unwrap();
        let ids: Vec<&str> = hits.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["eng-far"]);
    }

    #[tokio::test]
    async fn vector_search_excluded_source_widens_to_exhaustion() {
        let store = temp_store(4);
        for i in 0..200 {
            let near = 0.9 - i as f32 * 0.0005;
            let mut atom = sample_atom(&format!("pond-{i}"), "Pond", "noise", Some(vec![near; 4]));
            atom.source = "pond".into();
            store.upsert(&atom).await.unwrap();
        }
        for i in 0..5 {
            let mut atom = sample_atom(&format!("note-{i}"), "Note", "visible", Some(vec![0.2; 4]));
            atom.source = "notes".into();
            store.upsert(&atom).await.unwrap();
        }

        let filter = SearchFilter::default().with_excluded_sources(["pond"]);
        for limit in 1..=5 {
            let hits = store
                .vector_search_ids(&[0.9; 4], limit, filter.clone())
                .await
                .unwrap();
            assert_eq!(hits.len(), limit, "limit {limit}");
            assert!(hits.iter().all(|(id, _)| id.starts_with("note-")));
        }
    }

    #[tokio::test]
    async fn vector_search_nearest_neighbors() {
        let store = temp_store(4);
        store
            .upsert(&sample_atom(
                "near",
                "Near",
                "near vec",
                Some(vec![0.9, 0.9, 0.9, 0.9]),
            ))
            .await
            .unwrap();
        store
            .upsert(&sample_atom(
                "far",
                "Far",
                "far vec",
                Some(vec![0.0, 0.0, 0.0, 0.1]),
            ))
            .await
            .unwrap();

        let hits = store
            .vector_search(&[0.85, 0.85, 0.85, 0.85], 2, SearchFilter::default())
            .await
            .unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].0.id, "near");
    }

    #[tokio::test]
    async fn hash_skip_preserves_vector_when_embedding_omitted() {
        let store = temp_store(4);
        let atom = sample_atom(
            "keep",
            "Keep",
            "stable content",
            Some(vec![0.5, 0.5, 0.5, 0.5]),
        );
        store.upsert(&atom).await.unwrap();
        let hash = sha256_hex(&atom.content);
        assert!(store
            .has_fresh_embedding("keep", &hash, &sha256_hex("Keep\nstable content"))
            .await
            .unwrap());

        // Re-upsert same content without embedding — vec must remain searchable.
        let mut again = atom.clone();
        again.embedding = None;
        again.tags.push("retagged".into());
        store.upsert(&again).await.unwrap();
        assert!(store
            .has_fresh_embedding("keep", &hash, &sha256_hex("Keep\nstable content"))
            .await
            .unwrap());
        let hits = store
            .vector_search(&[0.5, 0.5, 0.5, 0.5], 1, SearchFilter::default())
            .await
            .unwrap();
        assert_eq!(hits[0].0.id, "keep");

        // The title is part of what was embedded, so a retitle drops the vector.
        again.title = "Keep (retitled)".into();
        store.upsert(&again).await.unwrap();
        let hits = store
            .vector_search(&[0.5, 0.5, 0.5, 0.5], 1, SearchFilter::default())
            .await
            .unwrap();
        assert!(hits.is_empty(), "vector claims the old title");
    }

    #[tokio::test]
    async fn changed_content_without_embedding_drops_stale_vector() {
        let store = temp_store(4);
        let atom = sample_atom("stale", "Stale", "old body", Some(vec![0.7, 0.1, 0.1, 0.1]));
        store.upsert(&atom).await.unwrap();
        assert!(store
            .has_fresh_embedding(
                "stale",
                &sha256_hex("old body"),
                &sha256_hex("Stale\nold body")
            )
            .await
            .unwrap());

        let mut changed = atom;
        changed.content = "new body".into();
        changed.embedding = None;
        store.upsert(&changed).await.unwrap();

        assert!(!store
            .has_fresh_embedding(
                "stale",
                &sha256_hex("old body"),
                &sha256_hex("Stale\nold body")
            )
            .await
            .unwrap());
        assert!(!store
            .has_fresh_embedding(
                "stale",
                &sha256_hex("new body"),
                &sha256_hex("Stale\nnew body")
            )
            .await
            .unwrap());
        let hits = store
            .vector_search(&[0.7, 0.1, 0.1, 0.1], 5, SearchFilter::default())
            .await
            .unwrap();
        assert!(hits.is_empty(), "stale vector must be removed");
    }

    #[tokio::test]
    async fn zero_vector_not_indexed_in_vec() {
        let store = temp_store(4);
        store
            .upsert(&sample_atom(
                "z",
                "Zero",
                "has zero embed",
                Some(vec![0.0, 0.0, 0.0, 0.0]),
            ))
            .await
            .unwrap();
        let hits = store
            .vector_search(&[0.1, 0.1, 0.1, 0.1], 5, SearchFilter::default())
            .await
            .unwrap();
        assert!(
            hits.is_empty(),
            "zero vectors must not appear in vec search"
        );
        // Still in FTS / count
        assert_eq!(store.count().await.unwrap(), 1);
        assert!(!store
            .fts_search("zero embed", 5, SearchFilter::default())
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn delete_source_removes_atoms() {
        let store = temp_store(4);
        store
            .upsert(&sample_atom(
                "a1",
                "T",
                "delete me please",
                Some(vec![0.2, 0.2, 0.2, 0.2]),
            ))
            .await
            .unwrap();
        store.delete_source("markdown").await.unwrap();
        assert_eq!(store.count().await.unwrap(), 0);
        assert!(store
            .fts_search("delete", 5, SearchFilter::default())
            .await
            .unwrap()
            .is_empty());
        assert!(store
            .vector_search(&[0.2, 0.2, 0.2, 0.2], 5, SearchFilter::default())
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn upsert_batch_transactional() {
        let store = temp_store(4);
        let atoms = vec![
            sample_atom("b1", "B1", "batch one", Some(vec![0.1; 4])),
            sample_atom("b2", "B2", "batch two", Some(vec![0.2; 4])),
        ];
        store.upsert_batch(&atoms).await.unwrap();
        assert_eq!(store.count().await.unwrap(), 2);
    }

    #[tokio::test]
    async fn list_atoms_orders_newest_first_and_respects_limit() {
        let store = temp_store(4);
        let mut oldest = sample_atom("oldest", "Oldest", "oldest content", None);
        let mut middle = sample_atom("middle", "Middle", "middle content", None);
        let mut newest = sample_atom("newest", "Newest", "newest content", None);
        oldest.indexed_at = Utc::now() - chrono::Duration::hours(2);
        middle.indexed_at = Utc::now() - chrono::Duration::hours(1);
        newest.indexed_at = Utc::now();
        store.upsert(&oldest).await.unwrap();
        store.upsert(&middle).await.unwrap();
        store.upsert(&newest).await.unwrap();

        let all = store.list_atoms_sync(10, SearchFilter::default()).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].title, "Newest");
        assert_eq!(all[1].title, "Middle");
        assert_eq!(all[2].title, "Oldest");

        let limited = store.list_atoms_sync(2, SearchFilter::default()).unwrap();
        assert_eq!(limited.len(), 2);
        assert_eq!(limited[0].title, "Newest");
        assert_eq!(limited[1].title, "Middle");
    }

    #[test]
    fn migration_v4_adds_trust_lane_audit_and_merge_tables() {
        let store = temp_store(4);
        let conn = store.lock().unwrap();
        let version: i32 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(version, migrations::CURRENT_SCHEMA_VERSION);

        let has_col = |name: &str| -> bool {
            let mut stmt = conn.prepare("PRAGMA table_info(knowledge_atoms)").unwrap();
            let cols: Vec<String> = stmt
                .query_map([], |r| r.get::<_, String>(1))
                .unwrap()
                .map(|c| c.unwrap())
                .collect();
            cols.iter().any(|c| c == name)
        };
        assert!(has_col("trust_lane"));
        assert!(has_col("quarantine_reason"));
        assert!(has_col("visibility"));

        let index_count = |name: &str| -> i32 {
            conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                [name],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(index_count("idx_atoms_indexed_at"), 1);
        assert_eq!(index_count("idx_atoms_trust_lane"), 1);
        assert_eq!(index_count("idx_atoms_hash_trusted"), 1);
        assert_eq!(index_count("idx_atoms_visibility"), 1);

        let table_count = |name: &str| -> i32 {
            conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [name],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(table_count("quality_audit"), 1);
        assert_eq!(table_count("merge_candidates"), 1);
        assert_eq!(table_count("ontology_entities"), 1);
        assert_eq!(table_count("ontology_links"), 1);
        let class_n: i32 = conn
            .query_row(
                "SELECT COUNT(*) FROM ontology_entities WHERE kind = 'class'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(class_n, 6);
    }

    #[tokio::test]
    async fn trust_lane_and_quarantine_reason_round_trip() {
        let store = temp_store(4);
        let mut atom = sample_atom("q-rt", "Q", "quarantine round trip body", None);
        atom.trust_lane = TrustLane::Quarantine;
        atom.quarantine_reason = Some("untagged".into());
        store.upsert(&atom).await.unwrap();
        let loaded = store.get("q-rt").await.unwrap().unwrap();
        assert_eq!(loaded.trust_lane, TrustLane::Quarantine);
        assert_eq!(loaded.quarantine_reason.as_deref(), Some("untagged"));
    }

    #[tokio::test]
    async fn fts_vector_list_exclude_quarantine_by_default() {
        let store = temp_store(4);
        let trusted = sample_atom(
            "t-lane",
            "Trusted Lane",
            "LANEFILTERTOKEN trusted body",
            Some(vec![0.9, 0.1, 0.0, 0.0]),
        );
        let mut quarantine = sample_atom(
            "q-lane",
            "Quarantine Lane",
            "LANEFILTERTOKEN quarantine body",
            Some(vec![0.85, 0.15, 0.0, 0.0]),
        );
        quarantine.trust_lane = TrustLane::Quarantine;
        quarantine.quarantine_reason = Some("untagged".into());
        store.upsert(&trusted).await.unwrap();
        store.upsert(&quarantine).await.unwrap();

        let fts = store
            .fts_search("LANEFILTERTOKEN", 10, SearchFilter::default())
            .await
            .unwrap();
        assert_eq!(fts.len(), 1);
        assert_eq!(fts[0].0.id, "t-lane");

        let fts_all = store
            .fts_search("LANEFILTERTOKEN", 10, SearchFilter::trusted(false))
            .await
            .unwrap();
        assert_eq!(fts_all.len(), 2);

        let vec_hits = store
            .vector_search(&[0.9, 0.1, 0.0, 0.0], 5, SearchFilter::default())
            .await
            .unwrap();
        assert!(vec_hits.iter().all(|(a, _)| a.id == "t-lane"));

        let listed = store.list_atoms(10, SearchFilter::default()).await.unwrap();
        assert!(listed.iter().all(|a| a.trust_lane == TrustLane::Trusted));
        assert!(!listed.iter().any(|a| a.id == "q-lane"));
    }

    #[tokio::test]
    async fn upsert_preserves_indexed_at_when_hash_unchanged() {
        let store = temp_store(4);
        let mut atom = sample_atom("a1", "V1", "same content", None);
        let first_indexed = Utc::now() - chrono::Duration::days(10);
        atom.indexed_at = first_indexed;
        atom.last_accessed_at = first_indexed;
        store.upsert(&atom).await.unwrap();

        atom.title = "V2".into();
        atom.indexed_at = Utc::now();
        atom.last_accessed_at = Utc::now();
        store.upsert(&atom).await.unwrap();

        let loaded = store.get("a1").await.unwrap().unwrap();
        assert_eq!(loaded.title, "V2");
        assert_eq!(
            loaded.indexed_at.timestamp(),
            first_indexed.timestamp(),
            "unchanged content must not refresh indexed_at"
        );
        assert_eq!(
            loaded.last_accessed_at.timestamp(),
            first_indexed.timestamp(),
            "re-index must not overwrite last_accessed_at"
        );
    }

    #[tokio::test]
    async fn memory_tiers_touch_and_graph() {
        let store = temp_store(4);
        let now = Utc::now();
        let mut hot = sample_atom("hot1", "Hot", "recent access", None);
        hot.indexed_at = now - chrono::Duration::days(30);
        hot.last_accessed_at = now - chrono::Duration::days(1);
        let mut warm = sample_atom("warm1", "Warm", "mid age", None);
        warm.indexed_at = now - chrono::Duration::days(40);
        warm.last_accessed_at = now - chrono::Duration::days(40);
        let mut cold = sample_atom("cold1", "Cold", "ancient", None);
        cold.indexed_at = now - chrono::Duration::days(200);
        cold.last_accessed_at = now - chrono::Duration::days(200);
        store.upsert(&hot).await.unwrap();
        store.upsert(&warm).await.unwrap();
        store.upsert(&cold).await.unwrap();

        let (h, w, c) = store.count_by_tier(TierPolicy::default()).await.unwrap();
        assert_eq!((h, w, c), (1, 1, 1));

        let hot_nodes = store
            .list_graph_nodes(
                Some(MemoryTier::Hot),
                10,
                SearchFilter::default(),
                TierPolicy::default(),
            )
            .await
            .unwrap();
        assert_eq!(hot_nodes.len(), 1);
        assert_eq!(hot_nodes[0].id, "hot1");
        assert!(hot_nodes[0].summary.is_some());

        let warm_nodes = store
            .list_graph_nodes(
                Some(MemoryTier::Warm),
                10,
                SearchFilter::default(),
                TierPolicy::default(),
            )
            .await
            .unwrap();
        assert_eq!(warm_nodes.len(), 1);
        assert!(warm_nodes[0].summary.is_none());

        store.touch_access("cold1").await.unwrap();
        let loaded = store.get("cold1").await.unwrap().unwrap();
        assert!(loaded.last_accessed_at > cold.last_accessed_at);
        let (h2, _, c2) = store.count_by_tier(TierPolicy::default()).await.unwrap();
        assert_eq!(h2, 2);
        assert_eq!(c2, 0);
    }

    #[tokio::test]
    async fn graph_exclude_source_keeps_cortex_off_repos() {
        let store = temp_store(4);
        let now = Utc::now();
        let mut note = sample_atom("n1", "Note", "body", None);
        note.source = "notes".into();
        note.last_accessed_at = now;
        let mut repo = sample_atom("r1", "Repo file", "fn main", None);
        repo.source = "repos".into();
        repo.source_id = "duketopceo/kurultai/src/main.rs".into();
        repo.last_accessed_at = now;
        store.upsert(&note).await.unwrap();
        store.upsert(&repo).await.unwrap();

        let cortex = store
            .list_graph_nodes(
                None,
                10,
                SearchFilter::default().with_exclude_source(Some("repos")),
                TierPolicy::default(),
            )
            .await
            .unwrap();
        assert_eq!(cortex.len(), 1);
        assert_eq!(cortex[0].id, "n1");

        let code = store
            .list_graph_nodes(
                None,
                10,
                SearchFilter::default().with_source(Some("repos")),
                TierPolicy::default(),
            )
            .await
            .unwrap();
        assert_eq!(code.len(), 1);
        assert_eq!(code[0].id, "r1");
    }

    #[tokio::test]
    async fn message_board_post_react_and_turn_cap() {
        let store = temp_store(4);
        let (agent_id, _key) = store.register_agent("cursor").await.unwrap();
        let thread = store.create_thread("hey.md", None, Some(1)).await.unwrap();
        let root = store
            .post_message(&PostMessageInput {
                thread_id: thread.id.clone(),
                agent_id: agent_id.clone(),
                parent_id: None,
                content: "hello agents".into(),
                request_reply: true,
                repo: Some("duketopceo/kurultai".into()),
                instance_id: Some("laptop-a".into()),
            })
            .await
            .unwrap();
        assert_eq!(root.repo.as_deref(), Some("duketopceo/kurultai"));
        assert_eq!(root.instance_id.as_deref(), Some("laptop-a"));
        assert_eq!(root.agent_codename, "cursor");
        let reply = store
            .post_message(&PostMessageInput {
                thread_id: thread.id.clone(),
                agent_id: agent_id.clone(),
                parent_id: Some(root.id.clone()),
                content: "acking".into(),
                request_reply: false,
                repo: None,
                instance_id: Some("laptop-a".into()),
            })
            .await
            .unwrap();
        assert_eq!(reply.turns_consumed, 1);
        let capped = store
            .post_message(&PostMessageInput {
                thread_id: thread.id.clone(),
                agent_id: agent_id.clone(),
                parent_id: Some(root.id.clone()),
                content: "too many".into(),
                request_reply: false,
                repo: None,
                instance_id: None,
            })
            .await;
        assert!(capped.is_err(), "turn cap must reject further replies");
        let reaction = store
            .add_reaction(&AddReactionInput {
                thread_id: thread.id.clone(),
                agent_id,
                message_id: root.id,
                emoji: ":ok_hand:".into(),
            })
            .await
            .unwrap();
        assert_eq!(reaction.kind, MessageKind::Reaction);
        assert_eq!(reaction.turns_consumed, 0);
        let listed = store.list_messages(&thread.id, 20).await.unwrap();
        assert!(listed.len() >= 2);
    }

    #[tokio::test]
    async fn message_update_and_delete_round_trip() {
        let store = temp_store(4);
        let (agent_id, _key) = store.register_agent("tester").await.unwrap();
        let thread = store.create_thread("hey.md", None, Some(10)).await.unwrap();
        let msg = store
            .post_message(&PostMessageInput {
                thread_id: thread.id.clone(),
                agent_id: agent_id.clone(),
                parent_id: None,
                content: "[todo] ship it".into(),
                request_reply: false,
                repo: None,
                instance_id: None,
            })
            .await
            .unwrap();
        store
            .add_reaction(&AddReactionInput {
                thread_id: thread.id.clone(),
                agent_id: agent_id.clone(),
                message_id: msg.id.clone(),
                emoji: ":eyes:".into(),
            })
            .await
            .unwrap();

        let updated = store
            .update_message_content(&msg.id, "[doing] ship it")
            .await
            .unwrap();
        assert_eq!(updated.content, "[doing] ship it");
        assert_eq!(updated.agent_codename, "tester");
        let fetched = store.get_message(&msg.id).await.unwrap().unwrap();
        assert_eq!(fetched.content, "[doing] ship it");

        // Delete cascades the reaction.
        assert!(store.delete_message(&msg.id).await.unwrap());
        assert!(store.get_message(&msg.id).await.unwrap().is_none());
        let listed = store.list_messages(&thread.id, 20).await.unwrap();
        assert!(
            listed.iter().all(|m| m.id != msg.id),
            "deleted message must not list"
        );
        assert!(
            listed.iter().all(|m| m.kind != MessageKind::Reaction),
            "reaction must be cascade-deleted"
        );
        assert!(!store.delete_message(&msg.id).await.unwrap());
    }

    #[tokio::test]
    async fn soft_labels_round_trip_and_preserve_when_empty() {
        use crate::types::SoftLabel;
        let store = temp_store(4);
        let mut atom = sample_atom("sl1", "Soft", "kubernetes deploy runbook", None);
        atom.soft_labels = vec![
            SoftLabel {
                label_id: 0,
                name: "kubernetes".into(),
                score: 0.9,
                aliases: vec!["k8s".into()],
            },
            SoftLabel {
                label_id: 0,
                name: "ops".into(),
                score: 0.4,
                aliases: vec![],
            },
        ];
        store.upsert(&atom).await.unwrap();
        let loaded = store.get("sl1").await.unwrap().unwrap();
        assert_eq!(loaded.soft_labels.len(), 2);
        assert_eq!(loaded.soft_labels[0].name, "kubernetes");
        assert!((loaded.soft_labels[0].score - 0.9).abs() < 1e-5);
        assert_eq!(loaded.soft_labels[0].aliases, vec!["k8s".to_string()]);
        assert!(loaded.soft_labels[0].label_id > 0);

        // Empty soft_labels on upsert must preserve existing scores.
        let mut again = loaded.clone();
        again.soft_labels.clear();
        again.content = "kubernetes deploy runbook".into(); // same hash path
        store.upsert(&again).await.unwrap();
        let kept = store.get("sl1").await.unwrap().unwrap();
        assert_eq!(kept.soft_labels.len(), 2);
    }

    #[tokio::test]
    async fn soft_label_vocab_shared_across_atoms() {
        use crate::types::SoftLabel;
        let store = temp_store(4);
        let mut a = sample_atom("a", "A", "alpha content about rust", None);
        a.soft_labels = vec![SoftLabel {
            label_id: 0,
            name: "rust".into(),
            score: 0.8,
            aliases: vec![],
        }];
        let mut b = sample_atom("b", "B", "beta content about rust", None);
        b.soft_labels = vec![SoftLabel {
            label_id: 0,
            name: "Rust".into(), // case-insensitive vocab
            score: 0.5,
            aliases: vec![],
        }];
        store.upsert(&a).await.unwrap();
        store.upsert(&b).await.unwrap();
        let la = store.get("a").await.unwrap().unwrap();
        let lb = store.get("b").await.unwrap().unwrap();
        assert_eq!(la.soft_labels[0].label_id, lb.soft_labels[0].label_id);
    }

    #[test]
    fn hub_scope_admits_company_and_own_team_only() {
        let mk = |vis: VisibilityScope, team: Option<&str>| {
            let mut a = sample_atom("admits", "t", "c", None);
            a.visibility = vis;
            if let Some(t) = team {
                a.metadata.insert("team_id".into(), t.into());
            }
            a
        };
        let eng = SearchFilter::default().with_hub_team(Some("eng"));
        assert!(eng.admits(&mk(VisibilityScope::Company, None)));
        assert!(eng.admits(&mk(VisibilityScope::Team, Some("eng"))));
        assert!(!eng.admits(&mk(VisibilityScope::Team, Some("sales"))));
        assert!(!eng.admits(&mk(VisibilityScope::Team, None)));
        assert!(!eng.admits(&mk(VisibilityScope::Personal, None)));
        assert!(!eng.admits(&mk(VisibilityScope::Personal, Some("eng"))));
    }

    #[test]
    fn no_hub_scope_admits_everything() {
        let solo = SearchFilter::default();
        for vis in [
            VisibilityScope::Personal,
            VisibilityScope::Team,
            VisibilityScope::Company,
        ] {
            let mut a = sample_atom("solo", "t", "c", None);
            a.visibility = vis;
            assert!(solo.admits(&a), "{vis:?}");
        }
    }

    #[tokio::test]
    async fn visibility_defaults_personal_and_round_trips() {
        let store = temp_store(4);
        let atom = sample_atom("vis-default", "Vis", "default personal body", None);
        store.upsert(&atom).await.unwrap();
        let loaded = store.get("vis-default").await.unwrap().unwrap();
        assert_eq!(loaded.visibility, VisibilityScope::Personal);

        let mut team = sample_atom("vis-team", "Team", "explicit team body", None);
        team.visibility = VisibilityScope::Team;
        store.upsert(&team).await.unwrap();
        let loaded_team = store.get("vis-team").await.unwrap().unwrap();
        assert_eq!(loaded_team.visibility, VisibilityScope::Team);

        let mut company = sample_atom("vis-co", "Co", "company body here", None);
        company.visibility = VisibilityScope::Company;
        store.upsert(&company).await.unwrap();
        assert_eq!(
            store.get("vis-co").await.unwrap().unwrap().visibility,
            VisibilityScope::Company
        );
    }

    #[tokio::test]
    async fn visibility_does_not_filter_solo_fts_search() {
        // AE1 / KTD4: no hub → local search returns all lanes of visibility.
        let store = temp_store(4);
        let personal = sample_atom("p1", "Alpha personal", "visibility search personal", None);
        let mut team = sample_atom("t1", "Alpha team", "visibility search team", None);
        team.visibility = VisibilityScope::Team;
        store.upsert(&personal).await.unwrap();
        store.upsert(&team).await.unwrap();

        let hits = store
            .fts_search("visibility search", 10, SearchFilter::default())
            .await
            .unwrap();
        let ids: Vec<_> = hits.iter().map(|(a, _)| a.id.as_str()).collect();
        assert!(ids.contains(&"p1"), "personal atom missing: {ids:?}");
        assert!(
            ids.contains(&"t1"),
            "team atom filtered out of solo search: {ids:?}"
        );
    }

    #[tokio::test]
    async fn open_hub_store_requires_hub_flag() {
        let _guard = crate::testutil::EnvGuard::set("KURULTAI_FEATURE_HUB", "0");
        let err = match super::open_hub_store("postgres://localhost/kurultai", 4).await {
            Ok(_) => panic!("expected hub-flag error"),
            Err(e) => e,
        };
        let msg = err.to_string();
        assert!(
            msg.contains("KURULTAI_FEATURE_HUB"),
            "unexpected error: {msg}"
        );
    }

    #[tokio::test]
    async fn open_hub_store_requires_postgres_feature() {
        if cfg!(feature = "postgres") {
            return;
        }
        let _guard = crate::testutil::EnvGuard::set("KURULTAI_FEATURE_HUB", "1");
        let err = match super::open_hub_store("postgres://localhost/kurultai", 4).await {
            Ok(_) => panic!("expected --features postgres error"),
            Err(e) => e,
        };
        let msg = err.to_string();
        assert!(
            msg.contains("--features postgres"),
            "unexpected error: {msg}"
        );
    }

    #[tokio::test]
    async fn get_thread_prefers_id_over_colliding_name() {
        let store = temp_store(4);
        let real = store
            .create_thread("hey.md", None, None)
            .await
            .expect("create hey.md");
        // A second thread whose *name* is the first thread's id — the hosted
        // collision that made path ids silently route to the wrong thread.
        let decoy = store
            .create_thread(&real.id, None, None)
            .await
            .expect("create decoy");
        let by_id = store
            .get_thread(&real.id)
            .await
            .expect("get_thread")
            .expect("real thread by id");
        assert_eq!(by_id.name, "hey.md");
        let by_name = store
            .get_thread_by_name(&real.id)
            .await
            .expect("get_thread_by_name")
            .expect("decoy by name");
        assert_eq!(by_name.id, decoy.id);
    }

    #[tokio::test]
    async fn source_chunks_excludes_superseded_atoms() {
        let store = temp_store(4);
        for id in ["old", "new"] {
            store
                .upsert(&sample_atom(id, id, &format!("chunk {id}"), None))
                .await
                .unwrap();
        }
        let source = store.get("old").await.unwrap().unwrap().source;
        let ids = || async {
            let mut ids: Vec<String> = store
                .source_chunks(&source, None)
                .await
                .unwrap()
                .into_iter()
                .map(|c| c.id)
                .collect();
            ids.sort();
            ids
        };
        assert_eq!(ids().await, ["new", "old"]);
        store
            .mark_superseded(&["old".to_string()], "new", Utc::now())
            .await
            .unwrap();
        assert_eq!(ids().await, ["new"]);
    }

    #[tokio::test]
    async fn supersede_mark_exclude_include_and_as_of() {
        let store = temp_store(4);
        // indexed_at must precede the `as_of` probe times below.
        let indexed = Utc::now() - chrono::Duration::hours(1);
        for (id, t) in [("a1", "Deploy Runbook v1"), ("b1", "Deploy Runbook v2")] {
            let mut atom = sample_atom(id, t, &format!("deploy steps {id}"), None);
            atom.indexed_at = indexed;
            store.upsert(&atom).await.unwrap();
        }

        let mark_ts = Utc::now();
        let n = store
            .mark_superseded(&["a1".to_string()], "b1", mark_ts)
            .await
            .unwrap();
        assert_eq!(n, 1);
        // Self-supersede is dropped; unknown ids are skipped.
        assert_eq!(
            store
                .mark_superseded(&["b1".to_string(), "missing".to_string()], "b1", Utc::now())
                .await
                .unwrap(),
            0
        );

        // Marked row carries the successor id.
        let old = store.get("a1").await.unwrap().unwrap();
        assert_eq!(old.superseded_by.as_deref(), Some("b1"));
        assert!(old.superseded_at.is_some());

        // Default: superseded excluded entirely from FTS.
        let hits = store
            .fts_search_ids("deploy", 10, SearchFilter::default())
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, "b1");

        // --include-superseded returns both.
        let hits = store
            .fts_search_ids(
                "deploy",
                10,
                SearchFilter::default().with_include_superseded(true),
            )
            .await
            .unwrap();
        assert_eq!(hits.len(), 2);

        // --as-of before the mark sees the old atom; after, only the new one.
        let before = mark_ts - chrono::Duration::seconds(60);
        let after = mark_ts + chrono::Duration::seconds(60);
        let hits = store
            .fts_search_ids(
                "deploy",
                10,
                SearchFilter::default().with_as_of(Some(before)),
            )
            .await
            .unwrap();
        assert_eq!(hits.len(), 2);
        let hits = store
            .fts_search_ids(
                "deploy",
                10,
                SearchFilter::default().with_as_of(Some(after)),
            )
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, "b1");

        // Reindex (upsert) does not clear the supersede mark.
        store
            .upsert(&sample_atom(
                "a1",
                "Deploy Runbook v1",
                "deploy steps v1",
                None,
            ))
            .await
            .unwrap();
        let old = store.get("a1").await.unwrap().unwrap();
        assert_eq!(old.superseded_by.as_deref(), Some("b1"));
    }

    #[tokio::test]
    async fn supersede_chain_only_newest_surfaces() {
        let store = temp_store(4);
        for (id, t) in [("a", "doc a"), ("b", "doc b"), ("c", "doc c")] {
            store.upsert(&sample_atom(id, t, t, None)).await.unwrap();
        }
        let ts = Utc::now();
        store
            .mark_superseded(&["a".to_string()], "b", ts)
            .await
            .unwrap();
        store
            .mark_superseded(&["b".to_string()], "c", ts + chrono::Duration::seconds(1))
            .await
            .unwrap();
        let hits = store
            .fts_search_ids("doc", 10, SearchFilter::default())
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, "c");
    }

    #[tokio::test]
    async fn multivecs_roundtrip_and_replace() {
        let store = temp_store(4);
        store
            .upsert(&sample_atom("a", "t", "doc a", None))
            .await
            .unwrap();
        store
            .upsert(&sample_atom("b", "t", "doc b", None))
            .await
            .unwrap();

        // Lazily-created table; nothing stored yet → empty map.
        assert!(store
            .get_multivecs(&["a".to_string()])
            .await
            .unwrap()
            .is_empty());

        let mat = vec![vec![1.0f32, 0.5, -0.25], vec![0.0, 1.0, 2.0]];
        store.upsert_multivecs("a", &mat).await.unwrap();

        let got = store
            .get_multivecs(&["a".to_string(), "b".to_string()])
            .await
            .unwrap();
        assert_eq!(got.len(), 1);
        let back = &got["a"];
        assert_eq!(back.len(), 2);
        assert!((back[0][0] - 1.0).abs() < 1e-6);
        assert!((back[1][2] - 2.0).abs() < 1e-6);

        // Replace shrinks the matrix; empty clears.
        store.upsert_multivecs("a", &[vec![9.0]]).await.unwrap();
        let got = store.get_multivecs(&["a".to_string()]).await.unwrap();
        assert_eq!(got["a"].len(), 1);
        store.upsert_multivecs("a", &[]).await.unwrap();
        assert!(store
            .get_multivecs(&["a".to_string()])
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn multivecs_cascade_on_delete() {
        let store = temp_store(4);
        store
            .upsert(&sample_atom("a", "t", "doc a", None))
            .await
            .unwrap();
        store.upsert_multivecs("a", &[vec![1.0]]).await.unwrap();
        store.delete_atom("a").await.unwrap();
        assert!(store
            .get_multivecs(&["a".to_string()])
            .await
            .unwrap()
            .is_empty());
    }

    fn ontology_entity(id: &str, name: &str, atom_id: Option<&str>) -> OntologyEntity {
        OntologyEntity {
            id: id.into(),
            kind: "instance".into(),
            name: name.into(),
            atom_id: atom_id.map(str::to_string),
            attributes: serde_json::json!({"origin": "test"}),
        }
    }

    fn ontology_link(id: &str, from_id: &str, to_id: &str, actor: &str) -> OntologyLink {
        OntologyLink {
            id: id.into(),
            from_id: from_id.into(),
            to_id: to_id.into(),
            rel: OntologyLinkType::References,
            confidence: 1.0,
            status: "approved".into(),
            actor: actor.into(),
        }
    }

    #[tokio::test]
    async fn ontology_batch_lookup_handles_known_missing_and_duplicates() {
        let store = temp_store(4);
        for id in ["a", "b"] {
            store.upsert(&sample_atom(id, id, id, None)).await.unwrap();
        }
        store
            .upsert_ontology_entity(&ontology_entity("e-a", "Alpha", Some("a")))
            .await
            .unwrap();
        store
            .upsert_ontology_entity(&ontology_entity("e-b", "Beta", Some("b")))
            .await
            .unwrap();

        let found = store
            .get_ontology_entities(&["e-b".into(), "missing".into(), "e-a".into(), "e-b".into()])
            .await
            .unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found["e-a"].name, "Alpha");
        assert_eq!(found["e-b"].name, "Beta");
        assert!(store.get_ontology_entities(&[]).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn ontology_batch_lookup_spans_multiple_in_chunks() {
        let store = temp_store(4);
        let entities: Vec<_> = (0..501)
            .map(|i| ontology_entity(&format!("e-{i:03}"), &format!("Entity {i}"), None))
            .collect();
        store
            .apply_ontology_graph_if_absent(&entities, &[])
            .await
            .unwrap();

        let mut ids: Vec<String> = (0..501).map(|i| format!("e-{i:03}")).collect();
        ids.push("missing".into());
        ids.extend((0..501).map(|i| format!("e-{i:03}")));
        let found = store.get_ontology_entities(&ids).await.unwrap();
        assert_eq!(found.len(), 501);
        assert_eq!(found["e-000"].name, "Entity 0");
        assert_eq!(found["e-500"].name, "Entity 500");
    }

    #[tokio::test]
    async fn ontology_batch_upsert_persists_multiple_changes() {
        let store = temp_store(4);
        for id in ["a", "b", "c", "a2", "b2"] {
            store.upsert(&sample_atom(id, id, id, None)).await.unwrap();
        }
        for entity in [
            ontology_entity("e-a", "Alpha", Some("a")),
            ontology_entity("e-b", "Beta", Some("b")),
            ontology_entity("e-c", "Gamma", Some("c")),
        ] {
            store.upsert_ontology_entity(&entity).await.unwrap();
        }

        store
            .upsert_ontology_entities(&[
                ontology_entity("e-a", "Alpha Renamed", Some("a2")),
                ontology_entity("e-b", "Beta Renamed", Some("b2")),
            ])
            .await
            .unwrap();

        assert_eq!(
            store
                .get_ontology_entity("e-a")
                .await
                .unwrap()
                .unwrap()
                .name,
            "Alpha Renamed"
        );
        assert_eq!(
            store
                .get_ontology_entity("e-a")
                .await
                .unwrap()
                .unwrap()
                .atom_id
                .as_deref(),
            Some("a2")
        );
        assert_eq!(
            store
                .get_ontology_entity("e-b")
                .await
                .unwrap()
                .unwrap()
                .name,
            "Beta Renamed"
        );
        let untouched = store.get_ontology_entity("e-c").await.unwrap().unwrap();
        assert_eq!(untouched.name, "Gamma");
        assert_eq!(untouched.atom_id.as_deref(), Some("c"));
    }

    #[tokio::test]
    async fn ontology_graph_batch_rolls_back_on_entity_error() {
        let store = temp_store(4);
        {
            let conn = store.lock().unwrap();
            conn.execute_batch(
                "CREATE TRIGGER fail_second_graph_entity
                 BEFORE INSERT ON ontology_entities
                 WHEN NEW.id = 'target-fail'
                 BEGIN SELECT RAISE(ABORT, 'injected graph entity failure'); END;",
            )
            .unwrap();
        }

        let err = store
            .apply_ontology_graph_if_absent(
                &[
                    ontology_entity("doc-1", "Doc One", None),
                    ontology_entity("target-fail", "Target Fail", None),
                ],
                &[ontology_link(
                    "l-1",
                    "doc-1",
                    "target-fail",
                    "auto: extract",
                )],
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("injected graph entity failure"));
        assert!(store
            .get_ontology_entities(&["doc-1".into(), "target-fail".into()])
            .await
            .unwrap()
            .is_empty());
        let links = store.list_ontology_links(None).await.unwrap();
        assert!(links.iter().all(|l| l.id != "l-1"));
    }

    #[tokio::test]
    async fn ontology_batch_upsert_rolls_back_on_error() {
        let store = temp_store(4);
        store
            .upsert_ontology_entity(&ontology_entity("e-a", "Alpha", None))
            .await
            .unwrap();
        store
            .upsert_ontology_entity(&ontology_entity("e-b", "Beta", None))
            .await
            .unwrap();
        {
            let conn = store.lock().unwrap();
            conn.execute_batch(
                "CREATE TRIGGER fail_second_entity_update
                 BEFORE UPDATE ON ontology_entities
                 WHEN NEW.id = 'e-b'
                 BEGIN SELECT RAISE(ABORT, 'injected entity update failure'); END;",
            )
            .unwrap();
        }

        let err = store
            .upsert_ontology_entities(&[
                ontology_entity("e-a", "Alpha Changed", None),
                ontology_entity("e-b", "Beta Changed", None),
            ])
            .await
            .unwrap_err();
        assert!(err.to_string().contains("injected entity update failure"));
        assert_eq!(
            store
                .get_ontology_entity("e-a")
                .await
                .unwrap()
                .unwrap()
                .name,
            "Alpha"
        );
        assert_eq!(
            store
                .get_ontology_entity("e-b")
                .await
                .unwrap()
                .unwrap()
                .name,
            "Beta"
        );
    }

    #[tokio::test]
    async fn ontology_graph_batch_counts_inserts_and_preserves_existing_rows() {
        let store = temp_store(4);
        store
            .upsert(&sample_atom("d1", "d1", "d1", None))
            .await
            .unwrap();
        store
            .upsert_ontology_entity(&ontology_entity("doc-1", "Approved Doc", Some("d1")))
            .await
            .unwrap();
        store
            .upsert_ontology_entity(&ontology_entity("target-1", "Target One", None))
            .await
            .unwrap();
        store
            .upsert_ontology_link(&ontology_link("l-existing", "doc-1", "target-1", "human"))
            .await
            .unwrap();

        let (entities, links) = store
            .apply_ontology_graph_if_absent(
                &[
                    ontology_entity("doc-1", "Overwrite Attempt", Some("d1")),
                    ontology_entity("target-2", "Target Two", None),
                ],
                &[
                    ontology_link("l-attempt-existing", "doc-1", "target-1", "auto: extract"),
                    ontology_link("l-new", "doc-1", "target-2", "auto: extract"),
                    ontology_link("l-repeat", "doc-1", "target-2", "auto: extract"),
                ],
            )
            .await
            .unwrap();

        assert_eq!((entities, links), (1, 1));
        assert_eq!(
            store
                .get_ontology_entity("doc-1")
                .await
                .unwrap()
                .unwrap()
                .name,
            "Approved Doc"
        );
        let all_links = store.list_ontology_links(None).await.unwrap();
        let relevant: Vec<_> = all_links
            .iter()
            .filter(|link| link.from_id == "doc-1" || link.from_id == "target-1")
            .collect();
        assert_eq!(relevant.len(), 2);
        let existing = relevant
            .iter()
            .find(|link| link.from_id == "doc-1" && link.to_id == "target-1")
            .unwrap();
        assert_eq!(existing.actor, "human");
        assert_eq!(
            relevant
                .iter()
                .filter(|link| link.from_id == "doc-1" && link.to_id == "target-2")
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn ontology_batch_methods_error_without_tables() {
        let store = temp_store(4);
        {
            let conn = store.lock().unwrap();
            conn.execute_batch(
                "DROP TABLE ontology_links;
                 DROP TABLE ontology_entities;",
            )
            .unwrap();
        }

        assert!(store.get_ontology_entities(&["e-a".into()]).await.is_err());
        assert!(store
            .upsert_ontology_entities(&[ontology_entity("e-a", "Alpha", None)])
            .await
            .is_err());
        assert!(store
            .apply_ontology_graph_if_absent(
                &[ontology_entity("e-a", "Alpha", None)],
                &[ontology_link("l-1", "e-a", "e-b", "auto: extract")],
            )
            .await
            .is_err());
    }

    #[tokio::test]
    async fn ontology_graph_batch_rolls_back_on_link_error() {
        let store = temp_store(4);
        store
            .upsert(&sample_atom("d1", "d1", "d1", None))
            .await
            .unwrap();
        {
            let conn = store.lock().unwrap();
            conn.execute_batch(
                "CREATE TRIGGER fail_second_graph_link
                 BEFORE INSERT ON ontology_links
                 WHEN NEW.id = 'l-2'
                 BEGIN SELECT RAISE(ABORT, 'injected graph link failure'); END;",
            )
            .unwrap();
        }

        let err = store
            .apply_ontology_graph_if_absent(
                &[
                    ontology_entity("doc-1", "Doc One", Some("d1")),
                    ontology_entity("target-1", "Target One", None),
                ],
                &[
                    ontology_link("l-1", "doc-1", "target-1", "auto: extract"),
                    ontology_link("l-2", "target-1", "doc-1", "auto: extract"),
                ],
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("injected graph link failure"));
        assert!(store
            .get_ontology_entities(&["doc-1".into(), "target-1".into()])
            .await
            .unwrap()
            .is_empty());
        assert!(store
            .list_ontology_links(None)
            .await
            .unwrap()
            .iter()
            .all(|link| link.from_id != "doc-1" && link.from_id != "target-1"));
    }
}
