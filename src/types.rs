use crate::environment::Environment;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

fn chrono_utc_now() -> DateTime<Utc> {
    Utc::now()
}

/// Trust lane for quality gating — trusted atoms are default-retrieval; quarantine is opt-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrustLane {
    #[default]
    Trusted,
    Quarantine,
}

impl TrustLane {
    /// Canonical DB / wire string (`"trusted"` or `"quarantine"`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::Quarantine => "quarantine",
        }
    }

    /// Parse a stored lane value. Fail-closed: only exact `"trusted"` is Trusted;
    /// `"quarantine"` and any other/unknown value map to Quarantine so corrupt rows
    /// never leak into default retrieval. DB migration default remains `'trusted'`.
    pub fn parse(s: &str) -> Self {
        match s {
            "trusted" => Self::Trusted,
            "quarantine" => Self::Quarantine,
            _ => Self::Quarantine,
        }
    }
}

/// Visibility scope for tiered access (HUB-1 / #178).
///
/// Solo / no-hub deployments leave every atom at [`VisibilityScope::Personal`].
/// Shared hub slices (HUB-2+) honor `team` / `company`; this field does not
/// imply a remote store by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VisibilityScope {
    #[default]
    Personal,
    Team,
    Company,
}

impl VisibilityScope {
    /// Canonical DB / wire string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Team => "team",
            Self::Company => "company",
        }
    }

    /// Parse a stored scope. Fail-closed toward private: only exact
    /// `"team"` / `"company"` promote; anything else → [`VisibilityScope::Personal`].
    pub fn parse(s: &str) -> Self {
        match s {
            "team" => Self::Team,
            "company" => Self::Company,
            "personal" => Self::Personal,
            _ => Self::Personal,
        }
    }
}

/// Directed typed edge in the labeled property graph (O1 / #116).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OntologyLinkType {
    IsA,
    InstanceOf,
    AssociatesWith,
    TriggeredBy,
    Contradicts,
    /// Zero-LLM extraction edge: `[[wiki-link]]`, `@mention`, or frontmatter
    /// `related:`/`depends_on:` found in atom content at index time.
    References,
}

impl OntologyLinkType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IsA => "is_a",
            Self::InstanceOf => "instance_of",
            Self::AssociatesWith => "associates_with",
            Self::TriggeredBy => "triggered_by",
            Self::Contradicts => "contradicts",
            Self::References => "references",
        }
    }

    /// Unknown wire values return `None` so readers can skip the row.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "is_a" => Some(Self::IsA),
            "instance_of" => Some(Self::InstanceOf),
            "associates_with" => Some(Self::AssociatesWith),
            "triggered_by" => Some(Self::TriggeredBy),
            "contradicts" => Some(Self::Contradicts),
            "references" => Some(Self::References),
            _ => None,
        }
    }
}

/// A class, instance, or metric node in the ontology (beside `KnowledgeAtom`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OntologyEntity {
    pub id: String,
    /// `"class"` | `"instance"` | `"metric"`.
    pub kind: String,
    pub name: String,
    pub atom_id: Option<String>,
    #[serde(default = "default_ontology_attributes")]
    pub attributes: serde_json::Value,
}

fn default_ontology_attributes() -> serde_json::Value {
    serde_json::json!({})
}

/// Directed typed link between ontology entities (or an entity and a class).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OntologyLink {
    pub id: String,
    pub from_id: String,
    pub to_id: String,
    pub rel: OntologyLinkType,
    pub confidence: f32,
    /// `"approved"` in O1; `"proposed"` arrives with O3.
    pub status: String,
    pub actor: String,
}

/// What auto-classification last did with one document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassifiedMarker {
    pub entity_id: String,
    /// Hash over the document's chunk contents when it was evaluated.
    pub content_hash: String,
    /// `proposed` is final; `existing` / `refused` are re-read after an edit.
    pub outcome: String,
    /// Current first chunk of the document.
    pub atom_id: String,
}

/// `[ontology]` settings for classification at index time.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OntologyConfig {
    #[serde(default = "default_true")]
    pub auto_classify: bool,
    /// Proposals one index run may submit.
    #[serde(default = "default_max_per_run")]
    pub max_proposals_per_run: usize,
    /// Submission stops while this many classifier proposals are pending.
    #[serde(default = "default_max_pending")]
    pub max_pending: usize,
    /// Ask the synthesis model to pick the class. Off by default.
    #[serde(default)]
    pub llm: bool,
    #[serde(default)]
    pub llm_model: Option<String>,
}

fn default_max_per_run() -> usize {
    50
}

fn default_max_pending() -> usize {
    200
}

impl Default for OntologyConfig {
    fn default() -> Self {
        Self {
            auto_classify: true,
            max_proposals_per_run: default_max_per_run(),
            max_pending: default_max_pending(),
            llm: false,
            llm_model: None,
        }
    }
}

/// O3: a proposed ontology mutation awaiting human review (#118).
///
/// Proposals are drafts — they never mutate entities/links until a human
/// decides. `kind` selects the apply path in [`crate::ontology`]:
/// `promote_atom` (`atom_id` + `class_id`), `new_link` (`from_id`, `to_id`,
/// `rel`, optional `confidence`), `new_entity` (`id`, `kind`, `name`,
/// optional `atom_id`/`attributes`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OntologyProposal {
    pub id: String,
    /// `promote_atom` | `new_link` | `new_entity`.
    pub kind: String,
    /// Kind-specific parameters, validated at submit time.
    pub payload: serde_json::Value,
    /// `pending` | `approved` | `rejected`.
    pub status: String,
    /// Proposer identity — agent `codename`/`codename@instance` or MCP actor.
    pub proposed_by: String,
    /// Proposer's rationale; reused as reviewer note on decide.
    pub reason: Option<String>,
    pub created_at: String,
    pub decided_by: Option<String>,
    pub decided_at: Option<String>,
    /// Exact lineage of the proposing agent/session (schema v23).
    #[serde(default, skip_serializing_if = "AtomProvenance::is_unset")]
    pub proposer_provenance: AtomProvenance,
}

/// Exact source lineage for a knowledge atom (device, agent, conversation, message).
///
/// Persisted in `provenance_json` (schema v18+). Legacy rows backfill `capture_kind: legacy`.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct AtomProvenance {
    /// `legacy` | `indexed` | `agent_write` | `ingest` | future variants.
    #[serde(default)]
    pub capture_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// Chat / thread / session id (broker `x-kurultai-chat`, ingest namespace).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_transport: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<String>,
    /// Snapshot of atom `source` at legacy backfill (audit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
}

impl AtomProvenance {
    pub fn is_unset(&self) -> bool {
        self.capture_kind.is_empty()
    }
}

/// Compact provenance exposed on MCP `search` / `recall` / `cite` (optional field).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentProvenanceSummary {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub capture_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_transport: Option<String>,
}

impl AgentProvenanceSummary {
    /// Build a compact summary when any lineage signal exists (includes `legacy`).
    pub fn from_provenance(p: &AtomProvenance) -> Option<Self> {
        if p.is_unset() {
            return None;
        }
        let has_detail = p.device_id.is_some()
            || p.agent_id.is_some()
            || p.conversation_id.is_some()
            || p.message_id.is_some()
            || p.write_transport.is_some();
        if p.capture_kind != "legacy" || has_detail {
            return Some(Self {
                capture_kind: if p.capture_kind.is_empty() {
                    "legacy".into()
                } else {
                    p.capture_kind.clone()
                },
                device_id: p.device_id.clone(),
                agent_id: p.agent_id.clone(),
                conversation_id: p.conversation_id.clone(),
                message_id: p.message_id.clone(),
                write_transport: p.write_transport.clone(),
            });
        }
        None
    }
}

/// A single knowledge atom — the unit of indexed information.
///
/// Stored in SQL for speed; agents receive [`crate::brain::AgentAtomView`] via MCP,
/// not raw rows. Keep fields stable for post-train export ([#33]).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeAtom {
    /// Unique ID (hash of source + source_id + content)
    pub id: String,
    /// Which source this came from (e.g. "markdown", "pond", "github")
    pub source: String,
    /// ID within the source (page ID, file path, message ID, etc.)
    pub source_id: String,
    /// Human-readable title
    pub title: String,
    /// Short summary (LLM-distilled)
    pub summary: String,
    /// Full raw text content
    pub content: String,
    /// LLM-distilled question this atom answers (for search routing)
    pub question: Option<String>,
    /// LLM-distilled resolution (if applicable)
    pub resolution: Option<String>,
    /// Systems, code refs, tags mentioned
    pub tags: Vec<String>,
    /// Soft multi-label scores (#113) — does **not** satisfy the hard tag trust gate.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub soft_labels: Vec<SoftLabel>,
    /// When the source was last modified
    pub source_updated_at: DateTime<Utc>,
    /// When this atom was indexed
    pub indexed_at: DateTime<Utc>,
    /// Last search / cite / UI focus — drives hot/warm/cold ([`crate::memory::MemoryTier`]).
    #[serde(default = "chrono_utc_now")]
    pub last_accessed_at: DateTime<Utc>,
    /// Embedding vector (3072-dim, stored as Vec<f32>)
    pub embedding: Option<Vec<f32>>,
    /// Arbitrary source-specific metadata
    pub metadata: HashMap<String, String>,
    /// Quality lane (`trusted` or `quarantine`). Legacy rows migrate as trusted.
    #[serde(default)]
    pub trust_lane: TrustLane,
    /// Why the atom was quarantined (when `trust_lane = quarantine`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quarantine_reason: Option<String>,
    /// Two-tier corpus: public (everyone) vs private (IT). Solo default is public.
    #[serde(default)]
    pub corpus_tier: CorpusTier,
    /// KTD15 per-document visibility labels (e.g. `finance`). Empty = public-within-tier.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub visibility_labels: Vec<String>,
    /// Tiered visibility (`personal` | `team` | `company`). Default personal (#178).
    #[serde(default)]
    pub visibility: VisibilityScope,
    /// Bi-temporal-lite (sweep U4): when this atom was superseded by a newer
    /// one. NULL/None = currently valid; superseded atoms are excluded from
    /// default search/ask and reachable via `--as-of`/`--include-superseded`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_at: Option<DateTime<Utc>>,
    /// Id of the atom that superseded this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    /// `name@dim` of the embedder that made `embedding`. Set wherever a vector
    /// is; a vector written without it is never reused by a full index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embed_model: Option<String>,
    /// Exact write/index provenance (schema v18 `provenance_json`).
    #[serde(default)]
    pub provenance: AtomProvenance,
}

impl Default for KnowledgeAtom {
    fn default() -> Self {
        Self {
            id: String::new(),
            source: String::new(),
            source_id: String::new(),
            title: String::new(),
            summary: String::new(),
            content: String::new(),
            question: None,
            resolution: None,
            tags: Vec::new(),
            soft_labels: Vec::new(),
            source_updated_at: Utc::now(),
            indexed_at: Utc::now(),
            last_accessed_at: Utc::now(),
            embedding: None,
            metadata: HashMap::new(),
            trust_lane: TrustLane::Trusted,
            quarantine_reason: None,
            corpus_tier: CorpusTier::Public,
            visibility_labels: Vec::new(),
            visibility: VisibilityScope::Personal,
            superseded_at: None,
            superseded_by: None,
            embed_model: None,
            provenance: AtomProvenance::default(),
        }
    }
}

/// Single-organisation corpus isolation. Not a multi-person SaaS tenant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CorpusTier {
    #[default]
    Public,
    Private,
}

impl CorpusTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
        }
    }

    /// Unknown values fail closed to private so a corrupt row cannot leak as public.
    pub fn parse(s: &str) -> Self {
        match s {
            "public" => Self::Public,
            "private" => Self::Private,
            _ => Self::Private,
        }
    }
}

/// Soft multi-label with confidence (#113). Hard `tags` remain the trust gate.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SoftLabel {
    pub label_id: i64,
    pub name: String,
    /// Confidence in `[0.0, 1.0]`.
    pub score: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
}

/// Max soft labels persisted per atom (cardinality clamp).
pub const SOFT_LABEL_MAX: usize = 16;

impl KnowledgeAtom {
    /// Project / workspace namespace for agent memory sequestering.
    /// Stored in metadata for the prototype; will become a first-class column.
    pub fn project_id(&self) -> &str {
        self.metadata
            .get("project_id")
            .map(|s| s.as_str())
            .unwrap_or("default")
    }
}

/// Clamp score into `[0.0, 1.0]` and truncate to [`SOFT_LABEL_MAX`].
pub fn normalize_soft_labels(labels: &[SoftLabel]) -> Vec<SoftLabel> {
    labels
        .iter()
        .take(SOFT_LABEL_MAX)
        .map(|l| SoftLabel {
            label_id: l.label_id,
            name: l.name.trim().to_string(),
            score: l.score.clamp(0.0, 1.0),
            aliases: l.aliases.clone(),
        })
        .filter(|l| !l.name.is_empty())
        .collect()
}

/// A search result returned by the query pipeline.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub atom: KnowledgeAtom,
    pub score: f64,
    pub rank: usize,
    pub matched_by: Vec<String>, // which retrieval methods matched ("vector", "fts", etc.)
    /// Retrieval arms that failed and were skipped for this query (`fts`, `vector`,
    /// `rerank`). Omitted when the search was fully healthy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub degraded: Vec<String>,
}

/// A synthesized answer with citations.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Answer {
    pub question: String,
    pub answer: String,
    pub citations: Vec<Citation>,
    pub sources_used: Vec<String>,
    pub confidence: f64,
    /// `source_id`s consulted for this answer (primary + multi-hop hits), score order (#74).
    /// Not a graph edge walk — use for provenance, not path reconstruction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub graph_chain: Vec<String>,
    /// What the brain lacks — deterministic coverage gaps (empty hits, thin
    /// coverage, quarantine-only, unmatched query terms). Empty = adequate.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<String>,
    /// What produced `answer`: `openrouter`, or `extractive` when no model ran.
    #[serde(default)]
    pub synthesizer: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Citation {
    /// Stored atom behind this citation; empty for web hits, which are not stored.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub atom_id: String,
    pub source: String,
    pub source_id: String,
    pub title: String,
    pub url: Option<String>,
    pub excerpt: String,
    /// File path when the atom is filesystem-backed (often same as source_id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    /// Section / heading when known (metadata or title split).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    /// Short content-address of title for exact-match debugging (#75).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_hash: Option<String>,
    /// Character offsets of the excerpt within `content` when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excerpt_start: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excerpt_end: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<AgentProvenanceSummary>,
}

impl Citation {
    /// Build a citation from an atom with provenance fields (#75).
    pub fn from_atom(atom: &KnowledgeAtom, excerpt: String) -> Self {
        let file_path = atom.metadata.get("file_path").cloned().or_else(|| {
            if atom.source == "markdown" || atom.source == "github" {
                Some(atom.source_id.clone())
            } else {
                None
            }
        });
        let section = atom
            .metadata
            .get("section")
            .cloned()
            .or_else(|| section_from_title(&atom.title));
        let (excerpt_start, excerpt_end) = excerpt_range_in_content(&atom.content, &excerpt);
        let atom_id = if atom.source == "web" {
            String::new()
        } else {
            atom.id.clone()
        };
        Self {
            atom_id,
            source: atom.source.clone(),
            source_id: atom.source_id.clone(),
            title: atom.title.clone(),
            url: atom.metadata.get("source_uri").cloned(),
            excerpt,
            file_path,
            section,
            title_hash: Some(short_title_hash(&atom.title)),
            excerpt_start,
            excerpt_end,
            provenance: AgentProvenanceSummary::from_provenance(&atom.provenance),
        }
    }
}

fn short_title_hash(title: &str) -> String {
    // Stable across compiler releases (unlike DefaultHasher).
    crate::hashutil::sha256_hex(title)
        .chars()
        .take(16)
        .collect()
}

fn section_from_title(title: &str) -> Option<String> {
    // Titles often look like "Deploy Guide — Database migration"
    for sep in [" — ", " - ", " > ", " / "] {
        if let Some((_, rest)) = title.split_once(sep) {
            let rest = rest.trim();
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
    }
    None
}

fn excerpt_range_in_content(content: &str, excerpt: &str) -> (Option<usize>, Option<usize>) {
    if excerpt.is_empty() {
        return (None, None);
    }
    if let Some(byte_start) = content.find(excerpt) {
        let char_start = content[..byte_start].chars().count();
        let char_len = excerpt.chars().count();
        return (Some(char_start), Some(char_start + char_len));
    }
    // summary-based excerpts may not be substrings of content
    (None, None)
}

/// Configuration for a data source connector.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceConfig {
    pub name: String,
    pub kind: SourceKind,
    pub enabled: bool,
    pub poll_interval_secs: u64,
    pub extra: HashMap<String, String>,
}

impl SourceConfig {
    /// `extra.default_corpus_tier` = `public` | `private`. Missing → public (solo default).
    pub fn default_corpus_tier(&self) -> CorpusTier {
        self.extra
            .get("default_corpus_tier")
            .map(|s| CorpusTier::parse(s.trim()))
            .unwrap_or(CorpusTier::Public)
    }

    /// `extra.default_visibility_labels` = comma-separated KTD15 labels.
    pub fn default_visibility_labels(&self) -> Vec<String> {
        self.extra
            .get("default_visibility_labels")
            .map(|raw| {
                raw.split(',')
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `extra.default_visibility_scope` = `personal` | `team` | `company`.
    /// Missing → `personal` (solo default). Unknown values fail closed to `personal`.
    pub fn default_visibility_scope(&self) -> VisibilityScope {
        self.extra
            .get("default_visibility_scope")
            .map(|s| VisibilityScope::parse(s.trim()))
            .unwrap_or(VisibilityScope::Personal)
    }

    /// `extra.default_trust_lane` = `trusted` | `quarantine`.
    /// Missing → None (connector/gate decide). Used to sequester noisy sources at ingest.
    pub fn default_trust_lane(&self) -> Option<TrustLane> {
        self.extra
            .get("default_trust_lane")
            .map(|s| TrustLane::parse(s.trim()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceKind {
    /// Local `.md` directory (Obsidian vault, git wiki, any markdown tree).
    Markdown,
    Pond,
    /// Dayflow Mac activity journal (`chunks.sqlite` timeline cards).
    Dayflow,
    GitHub,
    /// JSON / NDJSON file ingestion. Reads dump formats (`.json` / `.jsonl` / `.ndjson`,
    /// plus markdown and plain text for format parity) from a `root_path`.
    Json,
    /// Inbox tray: dump files at `root_path`, successes → `processed/`, failures → `failed/`.
    Inbox,
    /// Structured JSON catalog (`path`): typed objects and edges.
    Catalog,
    Custom(String),
}

/// Top-level config.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Deployment environment (dev, staging, prod).
    #[serde(default)]
    pub environment: Environment,
    pub sources: Vec<SourceConfig>,
    pub storage_path: String,
    pub embed_model: String,
    pub embed_dim: usize,
    /// When `Some("local")`, use on-device embeddings (requires `--features local-embed`).
    #[serde(default)]
    pub embed_backend: Option<String>,
    pub reranker_model: Option<String>,
    pub poll_interval_secs: u64,
    /// Local hour (0–23) for nightly full reindex; `None` disables (#73).
    #[serde(default)]
    pub nightly_full_sync_hour: Option<u8>,
    /// Skip incremental poll when no client queries for this many hours (#73).
    #[serde(default)]
    pub inactivity_threshold_hours: Option<u64>,
    /// Shared secret for MCP HTTP/SSE on the daemon. Prefer `KURULTAI_MCP_HTTP_SECRET`.
    #[serde(default)]
    pub mcp_http_secret: Option<String>,
    /// CLI banner presentation (`[cli] banner`); default auto = TTY only.
    #[serde(default)]
    pub banner: crate::art::BannerMode,
    /// Hot/warm/cold classification policy (`[tiers]` + `[[tiers.rule]]`, #325).
    /// Runtime-only: populated by config loader; skipped on (de)serialize.
    #[serde(skip)]
    pub tier_policy: crate::memory::TierPolicy,
    /// `[judge] enabled` — false forces `NullJudge` regardless of keys.
    #[serde(default = "default_true")]
    pub judge_enabled: bool,
    /// `[judge] model` — override the pinned Jev judge model.
    #[serde(default)]
    pub judge_model: Option<String>,
    /// `[broker]` — device broker settings (`kurultai broker`).
    #[serde(default)]
    pub broker: crate::config::FileBrokerConfig,
    /// `[embed.late]` — late-interaction rerank lane.
    #[serde(default)]
    pub embed_late: LateEmbedConfig,
    /// `[ontology]` — classification at index time.
    #[serde(default)]
    pub ontology: OntologyConfig,
    /// `[governor]` — pre-injection memory partition (feature `memory_governor`).
    #[serde(default)]
    pub governor: crate::config::FileGovernorConfig,
}

/// Runtime `[embed.late]` config (resolved from `FileLateEmbedConfig`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LateEmbedConfig {
    /// `off` (default) | `http` | `local`.
    pub backend: String,
    /// `http` backend sidecar base URL.
    pub url: Option<String>,
    /// Expected per-token dim (validated against backend responses).
    pub token_dim: usize,
    /// Per-atom token cap written to `atoms_multivec`.
    pub max_doc_tokens: usize,
}

impl Default for LateEmbedConfig {
    fn default() -> Self {
        Self {
            backend: "off".into(),
            url: None,
            token_dim: 128,
            max_doc_tokens: 512,
        }
    }
}

fn default_true() -> bool {
    true
}

#[cfg(test)]
mod trust_lane_tests {
    use super::*;

    #[test]
    fn parse_exact_trusted_and_quarantine() {
        assert_eq!(TrustLane::parse("trusted"), TrustLane::Trusted);
        assert_eq!(TrustLane::parse("quarantine"), TrustLane::Quarantine);
    }

    #[test]
    fn parse_invalid_fail_closed_to_quarantine() {
        assert_eq!(TrustLane::parse(""), TrustLane::Quarantine);
        assert_eq!(TrustLane::parse("Trusted"), TrustLane::Quarantine);
        assert_eq!(TrustLane::parse("TRUSTED"), TrustLane::Quarantine);
        assert_eq!(TrustLane::parse("unknown"), TrustLane::Quarantine);
        assert_eq!(TrustLane::parse("trusted "), TrustLane::Quarantine);
    }

    #[test]
    fn as_str_round_trips_with_parse() {
        assert_eq!(
            TrustLane::parse(TrustLane::Trusted.as_str()),
            TrustLane::Trusted
        );
        assert_eq!(
            TrustLane::parse(TrustLane::Quarantine.as_str()),
            TrustLane::Quarantine
        );
    }
}

#[cfg(test)]
mod visibility_scope_tests {
    use super::*;

    #[test]
    fn parse_exact_scopes() {
        assert_eq!(
            VisibilityScope::parse("personal"),
            VisibilityScope::Personal
        );
        assert_eq!(VisibilityScope::parse("team"), VisibilityScope::Team);
        assert_eq!(VisibilityScope::parse("company"), VisibilityScope::Company);
    }

    #[test]
    fn parse_invalid_fail_closed_to_personal() {
        assert_eq!(VisibilityScope::parse(""), VisibilityScope::Personal);
        assert_eq!(VisibilityScope::parse("Team"), VisibilityScope::Personal);
        assert_eq!(VisibilityScope::parse("unknown"), VisibilityScope::Personal);
        assert_eq!(
            VisibilityScope::parse("personal "),
            VisibilityScope::Personal
        );
    }

    #[test]
    fn as_str_round_trips_with_parse() {
        for scope in [
            VisibilityScope::Personal,
            VisibilityScope::Team,
            VisibilityScope::Company,
        ] {
            assert_eq!(VisibilityScope::parse(scope.as_str()), scope);
        }
    }
}

#[cfg(test)]
mod citation_tests {
    use super::*;

    #[test]
    fn title_hash_is_stable_sha256_prefix() {
        let h = short_title_hash("Deploy Guide");
        assert_eq!(h.len(), 16);
        assert_eq!(h, &crate::hashutil::sha256_hex("Deploy Guide")[..16]);
        assert_eq!(h, short_title_hash("Deploy Guide"));
    }

    #[test]
    fn excerpt_range_uses_char_offsets_for_multibyte() {
        let content = "abécaféxy";
        let excerpt = "café";
        let (start, end) = excerpt_range_in_content(content, excerpt);
        assert_eq!(start, Some(3));
        assert_eq!(end, Some(7));
        // Byte index of café would be 4 (é is 2 bytes), not 3.
        assert_ne!(content.find(excerpt), start);
    }

    #[test]
    fn excerpt_range_empty_or_missing() {
        assert_eq!(excerpt_range_in_content("abc", ""), (None, None));
        assert_eq!(excerpt_range_in_content("abc", "zzz"), (None, None));
    }
}
