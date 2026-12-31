//! O1 labeled property graph beside `KnowledgeAtom` (Wave E / #116).
//!
//! Promote-to-entity does not delete or un-index the atom. O3 (#118) adds the
//! proposal queue: agents submit drafts, humans approve/reject. Nothing in
//! this module mutates entities or links without an explicit decide.

use crate::error::{KurultaiError, Result};
use crate::store::{SearchFilter, Store};
use crate::types::{
    AtomProvenance, OntologyEntity, OntologyLink, OntologyLinkType, OntologyProposal,
};
use unicode_normalization::UnicodeNormalization;

pub mod classify;
pub mod document;
mod extract;
pub use extract::{
    apply_extracted_edges, apply_extracted_graph, drop_chunk_instances, extract_references,
    extract_supersedes, prune_orphan_stubs, repoint_instances, resolve_replacement_supersedes,
    resolve_supersede_targets,
};

pub const CLASS_MEMORY: &str = "class:memory";
pub const CLASS_NOTE: &str = "class:note";
pub const CLASS_CODE: &str = "class:code";
pub const CLASS_DECISION: &str = "class:decision";
pub const CLASS_PERSON: &str = "class:person";
pub const CLASS_SYSTEM: &str = "class:system";

pub const SEEDED_CLASS_IDS: &[&str] = &[
    CLASS_MEMORY,
    CLASS_NOTE,
    CLASS_CODE,
    CLASS_DECISION,
    CLASS_PERSON,
    CLASS_SYSTEM,
];

/// [`promote_atom_to_entity`] for agent callers: the proposal blocklist applies.
pub async fn agent_promote_atom_to_entity(
    store: &dyn Store,
    atom_id: &str,
    class_id: &str,
    actor: &str,
) -> Result<OntologyEntity> {
    ensure_atom_entity_allowed(store, atom_id).await?;
    promote_atom_to_entity(store, atom_id, class_id, actor).await
}

/// Map an existing atom onto an instance entity + `instance_of` class link.
/// Does not change `trust_lane`.
pub async fn promote_atom_to_entity(
    store: &dyn Store,
    atom_id: &str,
    class_id: &str,
    actor: &str,
) -> Result<OntologyEntity> {
    let atom = store.get(atom_id).await?.ok_or_else(|| {
        KurultaiError::Store(format!("ontology_promote: atom {atom_id} not found"))
    })?;
    let class = store.get_ontology_entity(class_id).await?.ok_or_else(|| {
        KurultaiError::Store(format!("ontology_promote: class {class_id} not found"))
    })?;
    if class.kind != "class" {
        return Err(KurultaiError::Store(format!(
            "ontology_promote: {class_id} is kind={}, expected class",
            class.kind
        )));
    }

    let entity_id = format!("ent:{atom_id}");
    let entity = match store.get_ontology_entity(&entity_id).await? {
        Some(existing) => existing,
        None => {
            let created = OntologyEntity {
                id: entity_id.clone(),
                kind: "instance".into(),
                name: atom.title.clone(),
                atom_id: Some(atom.id.clone()),
                attributes: serde_json::json!({}),
            };
            store.upsert_ontology_entity(&created).await?;
            created
        }
    };

    let link = OntologyLink {
        id: format!("link:{entity_id}:instance_of:{class_id}"),
        from_id: entity.id.clone(),
        to_id: class_id.to_string(),
        rel: OntologyLinkType::InstanceOf,
        confidence: 1.0,
        status: "approved".into(),
        actor: actor.to_string(),
    };
    store.upsert_ontology_link(&link).await?;
    Ok(entity)
}

// ── O3: proposal queue (#118) ────────────────────────────────────────────────

pub const PROPOSAL_PENDING: &str = "pending";
pub const PROPOSAL_APPROVED: &str = "approved";
pub const PROPOSAL_REJECTED: &str = "rejected";

pub const PROPOSAL_PROMOTE_ATOM: &str = "promote_atom";
pub const PROPOSAL_NEW_LINK: &str = "new_link";
pub const PROPOSAL_NEW_ENTITY: &str = "new_entity";
pub const PROPOSAL_MEMORY_LINK: &str = "propose_memory_link";
pub const PROPOSAL_PROPOSE_CLASS: &str = "propose_class";

pub const PROPOSAL_KINDS: &[&str] = &[
    PROPOSAL_PROMOTE_ATOM,
    PROPOSAL_NEW_LINK,
    PROPOSAL_NEW_ENTITY,
    PROPOSAL_MEMORY_LINK,
    PROPOSAL_PROPOSE_CLASS,
];

/// Ontology links readable outside the proposal queue (search / graph / MCP get).
pub const LINK_STATUS_APPROVED: &str = "approved";

/// Comma-separated id/name prefixes rejected on `new_entity` / `propose_class` (e.g. `ent:ba-skill-,ba-skill-`).
pub const PROPOSAL_ID_BLOCKLIST_ENV: &str = "KURULTAI_ONTOLOGY_PROPOSAL_ID_BLOCKLIST";

fn now_sql() -> String {
    chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn payload_str<'a>(payload: &'a serde_json::Value, key: &str) -> Result<&'a str> {
    payload
        .get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| KurultaiError::Store(format!("ontology_propose: payload.{key} required")))
}

/// Most rows one restricted list request reads from the store.
pub const SCOPED_SCAN_CAP: usize = 10_000;

/// Drops ontology rows that point at atoms outside a seat's provenance scope or
/// a hub caller's team lane. A filter with neither passes everything through.
///
/// Ontology rows carry no team of their own. For a team caller, a row is visible
/// only through an atom it can see; classes are the shared vocabulary (name
/// only, attributes dropped).
pub struct ScopedView<'a> {
    store: &'a dyn Store,
    filter: SearchFilter,
}

impl<'a> ScopedView<'a> {
    pub fn new(store: &'a dyn Store, filter: SearchFilter) -> Self {
        Self { store, filter }
    }

    fn unrestricted(&self) -> bool {
        self.filter.provenance_scope.is_none() && !self.team_scoped()
    }

    fn team_scoped(&self) -> bool {
        self.filter.hub_team_scope().is_some()
    }

    /// Row limit to ask the store for. A restricted view over-fetches up to
    /// [`SCOPED_SCAN_CAP`] and truncates after filtering, so hidden rows do not
    /// use up the limit until more than that many sort ahead.
    pub fn fetch_limit(&self, limit: usize) -> usize {
        if self.unrestricted() {
            limit
        } else {
            limit.max(SCOPED_SCAN_CAP)
        }
    }

    async fn atom_hidden(&self, atom_id: &str) -> Result<bool> {
        let atom = self.store.get(atom_id).await?;
        Ok(!atom.is_some_and(|a| self.filter.atom_visible(&a)))
    }

    async fn entity_hidden(&self, entity_id: &str) -> Result<bool> {
        if let Some(entity) = self.store.get_ontology_entity(entity_id).await? {
            return match entity.atom_id {
                Some(atom_id) => self.atom_hidden(&atom_id).await,
                None if self.team_scoped() => Ok(entity.kind != "class"),
                None => Ok(entity_id.starts_with(document::DOCUMENT_ID_PREFIX)),
            };
        }
        // A queued document instance is judged by the payload's `atom_id`.
        if entity_id.starts_with(document::DOCUMENT_ID_PREFIX) {
            return Ok(self.team_scoped());
        }
        // No entity row yet: `ent:{atom_id}` still names an atom.
        let Some(atom_id) = entity_id.strip_prefix("ent:") else {
            return Ok(self.team_scoped());
        };
        let atom = self.store.get(atom_id).await?;
        Ok(match atom {
            Some(a) => !self.filter.atom_visible(&a),
            None => self.team_scoped(),
        })
    }

    /// Whether a proposal payload references anything outside the scope.
    pub async fn payload_hidden(&self, payload: &serde_json::Value) -> Result<bool> {
        if self.unrestricted() {
            return Ok(false);
        }
        let field = |key: &str| {
            payload
                .get(key)
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        // Text that names no atom or entity cannot be tied to a team.
        const REFS: [&str; 5] = ["atom_id", "from_atom_id", "to_atom_id", "from_id", "to_id"];
        if self.team_scoped() && !REFS.iter().any(|key| field(key).is_some()) {
            return Ok(true);
        }
        for key in ["atom_id", "from_atom_id", "to_atom_id"] {
            if let Some(id) = field(key) {
                if self.atom_hidden(id).await? {
                    return Ok(true);
                }
            }
        }
        for key in ["from_id", "to_id"] {
            if let Some(id) = field(key) {
                if self.entity_hidden(id).await? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub async fn entities(&self, rows: Vec<OntologyEntity>) -> Result<Vec<OntologyEntity>> {
        self.entities_up_to(rows, usize::MAX).await
    }

    /// The first `limit` visible rows.
    pub async fn entities_up_to(
        &self,
        mut rows: Vec<OntologyEntity>,
        limit: usize,
    ) -> Result<Vec<OntologyEntity>> {
        if self.unrestricted() {
            rows.truncate(limit);
            return Ok(rows);
        }
        let mut kept = Vec::new();
        for mut row in rows {
            if kept.len() == limit {
                break;
            }
            let hidden = match &row.atom_id {
                Some(atom_id) => self.atom_hidden(atom_id).await?,
                None if self.team_scoped() => row.kind != "class",
                None => row.id.starts_with(document::DOCUMENT_ID_PREFIX),
            };
            if !hidden {
                if self.team_scoped() && row.kind == "class" {
                    row.attributes = serde_json::json!({});
                }
                kept.push(row);
            }
        }
        Ok(kept)
    }

    pub async fn links(&self, rows: Vec<OntologyLink>) -> Result<Vec<OntologyLink>> {
        if self.unrestricted() {
            return Ok(rows);
        }
        let mut kept = Vec::with_capacity(rows.len());
        for row in rows {
            if !self.entity_hidden(&row.from_id).await? && !self.entity_hidden(&row.to_id).await? {
                kept.push(row);
            }
        }
        Ok(kept)
    }

    pub async fn proposals(&self, rows: Vec<OntologyProposal>) -> Result<Vec<OntologyProposal>> {
        self.proposals_up_to(rows, usize::MAX).await
    }

    /// The first `limit` visible rows.
    pub async fn proposals_up_to(
        &self,
        mut rows: Vec<OntologyProposal>,
        limit: usize,
    ) -> Result<Vec<OntologyProposal>> {
        if self.unrestricted() {
            rows.truncate(limit);
            return Ok(rows);
        }
        let mut kept = Vec::new();
        for row in rows {
            if kept.len() == limit {
                break;
            }
            if !self.payload_hidden(&row.payload).await? {
                kept.push(row);
            }
        }
        Ok(kept)
    }
}

/// Slugify a display name into an entity-id suffix (`"Vector DB"` → `vector-db`).
fn slugify(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

fn proposal_id_blocklist_prefixes() -> Vec<String> {
    std::env::var(PROPOSAL_ID_BLOCKLIST_ENV)
        .ok()
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Blocklist comparison form: NFKC, invisible characters dropped, case folded,
/// and every run of other non-alphanumerics collapsed to one `-`. A trailing
/// separator is kept so a prefix such as `ba-skill-` still ends on a boundary.
///
/// Look-alike letters from other scripts (Cyrillic `а` for Latin `a`) are not
/// folded: that needs the Unicode confusables table.
fn blocklist_form(raw: &str) -> String {
    let folded = raw
        .nfkc()
        .filter(|c| {
            !matches!(
                c,
                '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}'
            )
        })
        .collect::<String>()
        // Upper then lower approximates case folding (`ß` matches `ss`).
        .to_uppercase()
        .to_lowercase();
    let mut out = String::with_capacity(folded.len());
    for ch in folded.chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out
}

pub(crate) fn matches_proposal_blocklist(id: &str, name: &str) -> bool {
    let id = blocklist_form(id);
    let names = [blocklist_form(name), slugify(name)];
    proposal_id_blocklist_prefixes().iter().any(|prefix| {
        let id_prefix = blocklist_form(prefix);
        let name_prefix = blocklist_form(prefix.strip_prefix("ent:").unwrap_or(prefix));
        (!id_prefix.is_empty() && id.starts_with(&id_prefix))
            || (!name_prefix.is_empty()
                && names
                    .iter()
                    .any(|n| n.trim_end_matches('-').starts_with(&name_prefix)))
    })
}

/// Agent lanes may not create a blocklisted `ent:{atom_id}` instance. An entity
/// that already exists creates nothing, and a missing atom is reported by the
/// caller's own lookup.
async fn ensure_atom_entity_allowed(store: &dyn Store, atom_id: &str) -> Result<()> {
    let entity_id = format!("ent:{atom_id}");
    if store.get_ontology_entity(&entity_id).await?.is_some() {
        return Ok(());
    }
    if let Some(atom) = store.get(atom_id).await? {
        if matches_proposal_blocklist(&entity_id, &atom.title) {
            return Err(KurultaiError::Store(format!(
                "ontology_propose: entity id {entity_id} matches proposal blocklist"
            )));
        }
    }
    Ok(())
}

async fn require_existing_class(store: &dyn Store, class_id: &str) -> Result<()> {
    let class = store.get_ontology_entity(class_id).await?.ok_or_else(|| {
        KurultaiError::Store(format!("ontology_propose: class {class_id} not found"))
    })?;
    if class.kind != "class" {
        return Err(KurultaiError::Store(format!(
            "ontology_propose: {class_id} is kind={}, expected class",
            class.kind
        )));
    }
    Ok(())
}

/// Who is asking. The governance rules bind agent proposals; humans write
/// directly (`/api/ontology/entity`, `/link`) and answer only for real state.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lane {
    Agent,
    Human,
}

/// Whether the triple is a live link, or (agent lane) already queued for review.
/// Decided proposals claim nothing, so a deleted link can be created again.
async fn link_triple_already_claimed(
    store: &dyn Store,
    lane: Lane,
    from_id: &str,
    rel: &str,
    to_id: &str,
) -> Result<bool> {
    if store
        .list_ontology_links(Some(from_id))
        .await?
        .iter()
        .any(|l| l.from_id == from_id && l.to_id == to_id && l.rel.as_str() == rel)
    {
        return Ok(true);
    }
    Ok(lane == Lane::Agent && store.has_pending_link_proposal(from_id, rel, to_id).await?)
}

/// Validate a proposal payload against current ontology state. Pure read —
/// returns a normalized payload for storage.
async fn validate_proposal(
    store: &dyn Store,
    kind: &str,
    payload: &serde_json::Value,
    lane: Lane,
) -> Result<serde_json::Value> {
    match kind {
        PROPOSAL_PROMOTE_ATOM => {
            let atom_id = payload_str(payload, "atom_id")?;
            let class_id = payload_str(payload, "class_id")?;
            store.get(atom_id).await?.ok_or_else(|| {
                KurultaiError::Store(format!("ontology_propose: atom {atom_id} not found"))
            })?;
            let class = store.get_ontology_entity(class_id).await?.ok_or_else(|| {
                KurultaiError::Store(format!("ontology_propose: class {class_id} not found"))
            })?;
            if class.kind != "class" {
                return Err(KurultaiError::Store(format!(
                    "ontology_propose: {class_id} is kind={}, expected class",
                    class.kind
                )));
            }
            ensure_atom_entity_allowed(store, atom_id).await?;
            Ok(serde_json::json!({ "atom_id": atom_id, "class_id": class_id }))
        }
        PROPOSAL_NEW_LINK => {
            let from_id = payload_str(payload, "from_id")?;
            let to_id = payload_str(payload, "to_id")?;
            let rel = payload_str(payload, "rel")?;
            if OntologyLinkType::parse(rel).is_none() {
                return Err(KurultaiError::Store(format!(
                    "ontology_propose: unknown rel {rel}"
                )));
            }
            for id in [from_id, to_id] {
                if store.get_ontology_entity(id).await?.is_none() {
                    return Err(KurultaiError::Store(format!(
                        "ontology_propose: entity {id} not found"
                    )));
                }
            }
            if rel == "instance_of" {
                require_existing_class(store, to_id).await?;
            }
            let confidence = payload
                .get("confidence")
                .and_then(|v| v.as_f64())
                .unwrap_or(1.0);
            if link_triple_already_claimed(store, lane, from_id, rel, to_id).await? {
                return Err(KurultaiError::Store(format!(
                    "ontology_propose: link {from_id} -{rel}-> {to_id} already exists or is pending"
                )));
            }
            Ok(serde_json::json!({
                "from_id": from_id,
                "to_id": to_id,
                "rel": rel,
                "confidence": confidence,
            }))
        }
        PROPOSAL_NEW_ENTITY => {
            let kind_field = payload_str(payload, "entity_kind")?;
            if !matches!(kind_field, "class" | "instance" | "metric") {
                return Err(KurultaiError::Store(format!(
                    "ontology_propose: entity_kind must be class|instance|metric, got {kind_field}"
                )));
            }
            let name = payload_str(payload, "name")?;
            let prefix = match kind_field {
                "class" => "class",
                "metric" => "metric",
                _ => "ent",
            };
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("{prefix}:{}", slugify(name)));
            if id.is_empty() || store.get_ontology_entity(&id).await?.is_some() {
                return Err(KurultaiError::Store(format!(
                    "ontology_propose: entity id {id} empty or already exists"
                )));
            }
            if lane == Lane::Agent && matches_proposal_blocklist(&id, name) {
                return Err(KurultaiError::Store(format!(
                    "ontology_propose: entity id {id} matches proposal blocklist"
                )));
            }
            let atom_id = payload.get("atom_id").and_then(|v| v.as_str());
            if let Some(aid) = atom_id {
                if store.get(aid).await?.is_none() {
                    return Err(KurultaiError::Store(format!(
                        "ontology_propose: atom {aid} not found"
                    )));
                }
            }
            let mut class_id: Option<&str> = None;
            if kind_field == "instance"
                && (lane == Lane::Agent || payload.get("class_id").is_some())
            {
                let cid = payload_str(payload, "class_id")?;
                require_existing_class(store, cid).await?;
                class_id = Some(cid);
            }
            let attributes = payload
                .get("attributes")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            let mut out = serde_json::json!({
                "id": id,
                "entity_kind": kind_field,
                "name": name,
                "atom_id": atom_id,
                "attributes": attributes,
            });
            if let Some(cid) = class_id {
                out["class_id"] = serde_json::Value::String(cid.to_string());
            }
            Ok(out)
        }
        PROPOSAL_PROPOSE_CLASS => {
            let name = payload_str(payload, "name")?;
            let prefix = "class";
            let id = payload
                .get("id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("{prefix}:{}", slugify(name)));
            if id.is_empty() || store.get_ontology_entity(&id).await?.is_some() {
                return Err(KurultaiError::Store(format!(
                    "ontology_propose: entity id {id} empty or already exists"
                )));
            }
            if matches_proposal_blocklist(&id, name) {
                return Err(KurultaiError::Store(format!(
                    "ontology_propose: class id {id} matches proposal blocklist"
                )));
            }
            let attributes = payload
                .get("attributes")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            Ok(serde_json::json!({
                "id": id,
                "entity_kind": "class",
                "name": name,
                "atom_id": null,
                "attributes": attributes,
            }))
        }
        PROPOSAL_MEMORY_LINK => {
            let from_atom_id = payload_str(payload, "from_atom_id")?;
            let to_atom_id = payload_str(payload, "to_atom_id")?;
            if from_atom_id == to_atom_id {
                return Err(KurultaiError::Store(
                    "propose_memory_link: from_atom_id and to_atom_id must differ".into(),
                ));
            }
            for aid in [from_atom_id, to_atom_id] {
                store.get(aid).await?.ok_or_else(|| {
                    KurultaiError::Store(format!("propose_memory_link: atom {aid} not found"))
                })?;
            }
            let rel = payload
                .get("rel")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("associates_with");
            if OntologyLinkType::parse(rel).is_none() {
                return Err(KurultaiError::Store(format!(
                    "propose_memory_link: unknown rel {rel}"
                )));
            }
            let confidence = payload
                .get("confidence")
                .and_then(|v| v.as_f64())
                .unwrap_or(1.0);
            let from_ent = format!("ent:{from_atom_id}");
            let to_ent = format!("ent:{to_atom_id}");
            if rel == "instance_of" {
                require_existing_class(store, &to_ent).await?;
            }
            for aid in [from_atom_id, to_atom_id] {
                ensure_atom_entity_allowed(store, aid).await?;
            }
            if link_triple_already_claimed(store, lane, &from_ent, rel, &to_ent).await? {
                return Err(KurultaiError::Store(format!(
                    "propose_memory_link: link {from_ent} -{rel}-> {to_ent} already exists or is pending"
                )));
            }
            Ok(serde_json::json!({
                "from_atom_id": from_atom_id,
                "to_atom_id": to_atom_id,
                "rel": rel,
                "confidence": confidence,
            }))
        }
        other => Err(KurultaiError::Store(format!(
            "ontology_propose: unknown kind {other} (expected one of {PROPOSAL_KINDS:?})"
        ))),
    }
}

/// Submit a draft ontology mutation. Validates references, dedupes against the
/// pending queue, and inserts a `pending` row. Never mutates entities/links.
pub async fn submit_proposal(
    store: &dyn Store,
    kind: &str,
    payload: serde_json::Value,
    proposed_by: &str,
    reason: Option<String>,
    proposer_provenance: AtomProvenance,
) -> Result<OntologyProposal> {
    let proposal = draft_proposal(
        store,
        kind,
        payload,
        proposed_by,
        reason,
        proposer_provenance,
    )
    .await?;
    store.insert_ontology_proposal(&proposal).await?;
    Ok(proposal)
}

/// [`submit_proposal`] up to the insert: a validated `pending` row, not stored.
async fn draft_proposal(
    store: &dyn Store,
    kind: &str,
    payload: serde_json::Value,
    proposed_by: &str,
    reason: Option<String>,
    proposer_provenance: AtomProvenance,
) -> Result<OntologyProposal> {
    if proposed_by.trim().is_empty() {
        return Err(KurultaiError::Store(
            "ontology_propose: proposed_by required".into(),
        ));
    }
    if let Some(r) = &reason {
        if r.chars().count() > 500 {
            return Err(KurultaiError::Store(
                "ontology_propose: reason must be at most 500 characters".into(),
            ));
        }
    }
    let normalized = validate_proposal(store, kind, &payload, Lane::Agent).await?;

    // Cheap spam guard: an identical pending proposal is a no-op submit.
    for p in store
        .list_ontology_proposals(Some(PROPOSAL_PENDING), 500)
        .await?
    {
        if p.kind == kind && p.payload == normalized {
            return Err(KurultaiError::Store(format!(
                "ontology_propose: duplicate of pending proposal {}",
                p.id
            )));
        }
    }

    Ok(OntologyProposal {
        id: format!("prop:{}", uuid::Uuid::new_v4()),
        kind: kind.to_string(),
        payload: normalized,
        status: PROPOSAL_PENDING.into(),
        proposed_by: proposed_by.to_string(),
        reason,
        created_at: now_sql(),
        decided_by: None,
        decided_at: None,
        proposer_provenance,
    })
}

/// Propose a new ontology class (category) — pending until human approve.
pub async fn submit_class_proposal(
    store: &dyn Store,
    name: &str,
    id: Option<&str>,
    attributes: Option<serde_json::Value>,
    proposed_by: &str,
    reason: Option<String>,
    proposer_provenance: AtomProvenance,
) -> Result<OntologyProposal> {
    let mut payload = serde_json::json!({ "name": name.trim() });
    if let Some(i) = id.map(str::trim).filter(|s| !s.is_empty()) {
        payload["id"] = serde_json::Value::String(i.to_string());
    }
    if let Some(attrs) = attributes {
        payload["attributes"] = attrs;
    }
    submit_proposal(
        store,
        PROPOSAL_PROPOSE_CLASS,
        payload,
        proposed_by,
        reason,
        proposer_provenance,
    )
    .await
}

/// Agent shortcut: propose a typed link between two memory atoms (pending until human approve).
pub async fn submit_memory_link_proposal(
    store: &dyn Store,
    from_atom_id: &str,
    to_atom_id: &str,
    rel: Option<&str>,
    proposed_by: &str,
    reason: Option<String>,
    proposer_provenance: AtomProvenance,
) -> Result<OntologyProposal> {
    let mut payload = serde_json::json!({
        "from_atom_id": from_atom_id.trim(),
        "to_atom_id": to_atom_id.trim(),
    });
    if let Some(r) = rel.map(str::trim).filter(|s| !s.is_empty()) {
        payload["rel"] = serde_json::Value::String(r.to_string());
    }
    submit_proposal(
        store,
        PROPOSAL_MEMORY_LINK,
        payload,
        proposed_by,
        reason,
        proposer_provenance,
    )
    .await
}

async fn ensure_atom_instance_entity(
    store: &dyn Store,
    atom_id: &str,
    actor: &str,
) -> Result<String> {
    let entity_id = format!("ent:{atom_id}");
    if store.get_ontology_entity(&entity_id).await?.is_some() {
        return Ok(entity_id);
    }
    let atom = store.get(atom_id).await?.ok_or_else(|| {
        KurultaiError::Store(format!("ensure_atom_entity: atom {atom_id} not found"))
    })?;
    store
        .upsert_ontology_entity(&OntologyEntity {
            id: entity_id.clone(),
            kind: "instance".into(),
            name: atom.title.clone(),
            atom_id: Some(atom.id.clone()),
            attributes: serde_json::json!({}),
        })
        .await?;
    let _ = actor;
    Ok(entity_id)
}

/// Submit-time validation can be stale: approval never overwrites a live entity.
async fn ensure_entity_id_free(store: &dyn Store, id: &str) -> Result<()> {
    if store.get_ontology_entity(id).await?.is_some() {
        return Err(KurultaiError::Store(format!(
            "ontology_decide: entity id {id} already exists"
        )));
    }
    Ok(())
}

/// Apply an approved proposal's mutation. Idempotent — entity/link upserts
/// make a repeated approve safe.
async fn apply_proposal(store: &dyn Store, p: &OntologyProposal) -> Result<()> {
    match p.kind.as_str() {
        PROPOSAL_PROMOTE_ATOM => {
            agent_promote_atom_to_entity(
                store,
                payload_str(&p.payload, "atom_id")?,
                payload_str(&p.payload, "class_id")?,
                &p.proposed_by,
            )
            .await?;
        }
        PROPOSAL_NEW_LINK => {
            let from_id = payload_str(&p.payload, "from_id")?;
            let to_id = payload_str(&p.payload, "to_id")?;
            let rel_str = payload_str(&p.payload, "rel")?;
            let rel = OntologyLinkType::parse(rel_str).ok_or_else(|| {
                KurultaiError::Store(format!("ontology_decide: unknown rel {rel_str}"))
            })?;
            let confidence = p
                .payload
                .get("confidence")
                .and_then(|v| v.as_f64())
                .unwrap_or(1.0) as f32;
            if rel == OntologyLinkType::InstanceOf {
                require_existing_class(store, to_id).await?;
            }
            store
                .upsert_ontology_link(&OntologyLink {
                    id: format!("link:{from_id}:{rel_str}:{to_id}"),
                    from_id: from_id.to_string(),
                    to_id: to_id.to_string(),
                    rel,
                    confidence,
                    status: "approved".into(),
                    actor: p.proposed_by.clone(),
                })
                .await?;
        }
        PROPOSAL_NEW_ENTITY => {
            let entity_kind = payload_str(&p.payload, "entity_kind")?;
            let entity_id = payload_str(&p.payload, "id")?.to_string();
            let atom_id = p
                .payload
                .get("atom_id")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            // Extraction may have created the same document instance while the
            // proposal waited; approval then names and classes it.
            match store.get_ontology_entity(&entity_id).await? {
                Some(e)
                    if entity_id.starts_with(document::DOCUMENT_ID_PREFIX)
                        && extract::extracted(&e) => {}
                _ => ensure_entity_id_free(store, &entity_id).await?,
            }
            // An edited document has new atom ids; use its current first chunk.
            let atom_id = match classify::current_atom_of(store, &entity_id).await? {
                Some(current) if atom_id.is_some() => Some(current),
                _ => match atom_id {
                    Some(id) if store.get(&id).await?.is_some() => Some(id),
                    _ => None,
                },
            };
            // Every check runs before the first write: no instance without a class.
            let class_id = match entity_kind {
                "instance" => {
                    let class_id = payload_str(&p.payload, "class_id")?;
                    require_existing_class(store, class_id).await?;
                    Some(class_id)
                }
                _ => None,
            };
            store
                .upsert_ontology_entity(&OntologyEntity {
                    id: entity_id.clone(),
                    kind: entity_kind.to_string(),
                    name: payload_str(&p.payload, "name")?.to_string(),
                    atom_id,
                    attributes: p
                        .payload
                        .get("attributes")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!({})),
                })
                .await?;
            if let Some(class_id) = class_id {
                store
                    .upsert_ontology_link(&OntologyLink {
                        id: format!("link:{entity_id}:instance_of:{class_id}"),
                        from_id: entity_id,
                        to_id: class_id.to_string(),
                        rel: OntologyLinkType::InstanceOf,
                        confidence: 1.0,
                        status: LINK_STATUS_APPROVED.into(),
                        actor: p.proposed_by.clone(),
                    })
                    .await?;
            }
        }
        PROPOSAL_PROPOSE_CLASS => {
            let id = payload_str(&p.payload, "id")?;
            ensure_entity_id_free(store, id).await?;
            store
                .upsert_ontology_entity(&OntologyEntity {
                    id: id.to_string(),
                    kind: "class".into(),
                    name: payload_str(&p.payload, "name")?.to_string(),
                    atom_id: None,
                    attributes: p
                        .payload
                        .get("attributes")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!({})),
                })
                .await?;
        }
        PROPOSAL_MEMORY_LINK => {
            let from_atom = payload_str(&p.payload, "from_atom_id")?;
            let to_atom = payload_str(&p.payload, "to_atom_id")?;
            let rel_str = p
                .payload
                .get("rel")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("associates_with");
            let rel = OntologyLinkType::parse(rel_str).ok_or_else(|| {
                KurultaiError::Store(format!("ontology_decide: unknown rel {rel_str}"))
            })?;
            let confidence = p
                .payload
                .get("confidence")
                .and_then(|v| v.as_f64())
                .unwrap_or(1.0) as f32;
            if rel == OntologyLinkType::InstanceOf {
                require_existing_class(store, &format!("ent:{to_atom}")).await?;
            }
            for aid in [from_atom, to_atom] {
                ensure_atom_entity_allowed(store, aid).await?;
            }
            let from_id = ensure_atom_instance_entity(store, from_atom, &p.proposed_by).await?;
            let to_id = ensure_atom_instance_entity(store, to_atom, &p.proposed_by).await?;
            store
                .upsert_ontology_link(&OntologyLink {
                    id: format!("link:{from_id}:{rel_str}:{to_id}"),
                    from_id,
                    to_id,
                    rel,
                    confidence,
                    status: LINK_STATUS_APPROVED.into(),
                    actor: p.proposed_by.clone(),
                })
                .await?;
        }
        other => {
            return Err(KurultaiError::Store(format!(
                "ontology_decide: unknown kind {other}"
            )))
        }
    }
    Ok(())
}

/// Human decision on a pending proposal. Approval applies the mutation first,
/// then records the decision — a failed apply leaves the proposal pending so
/// the queue stays truthful. Rejection mutates nothing.
pub async fn decide_proposal(
    store: &dyn Store,
    id: &str,
    approve: bool,
    decided_by: &str,
) -> Result<OntologyProposal> {
    if decided_by.trim().is_empty() {
        return Err(KurultaiError::Store(
            "ontology_decide: decided_by required".into(),
        ));
    }
    let proposal = store
        .get_ontology_proposal(id)
        .await?
        .ok_or_else(|| KurultaiError::Store(format!("ontology_decide: proposal {id} not found")))?;
    if proposal.status != PROPOSAL_PENDING {
        return Err(KurultaiError::Store(format!(
            "ontology_decide: proposal {id} already decided ({})",
            proposal.status
        )));
    }
    if approve {
        apply_proposal(store, &proposal).await?;
    }
    let status = if approve {
        PROPOSAL_APPROVED
    } else {
        PROPOSAL_REJECTED
    };
    store
        .decide_ontology_proposal(id, status, decided_by, &now_sql())
        .await
}

/// Semantic tier for filters and bulk ordering: class → entity → link.
pub fn proposal_apply_tier(p: &OntologyProposal) -> &'static str {
    match p.kind.as_str() {
        PROPOSAL_PROMOTE_ATOM | PROPOSAL_PROPOSE_CLASS => "class",
        PROPOSAL_NEW_LINK | PROPOSAL_MEMORY_LINK => "link",
        PROPOSAL_NEW_ENTITY => {
            if p.payload
                .get("entity_kind")
                .and_then(|v| v.as_str())
                .is_some_and(|k| k == "class")
            {
                "class"
            } else {
                "entity"
            }
        }
        _ => "other",
    }
}

/// Bulk decide ordering: class proposals first, then entity, then link.
pub fn proposal_decide_rank(p: &OntologyProposal) -> u8 {
    match proposal_apply_tier(p) {
        "class" => 0,
        "entity" => 1,
        "link" => 2,
        _ => 3,
    }
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalListFilter {
    pub proposer: Option<String>,
    pub seat: Option<String>,
    pub kind: Option<String>,
    pub created_after: Option<String>,
    pub created_before: Option<String>,
}

impl ProposalListFilter {
    /// True when at least one field is non-blank. A filter without one would
    /// match every proposal, so bulk decide refuses it.
    pub fn has_criterion(&self) -> bool {
        [
            &self.proposer,
            &self.seat,
            &self.kind,
            &self.created_after,
            &self.created_before,
        ]
        .into_iter()
        .any(|v| v.as_deref().is_some_and(|s| !s.trim().is_empty()))
    }

    fn is_set(&self) -> bool {
        self.proposer.is_some()
            || self.seat.is_some()
            || self.kind.is_some()
            || self.created_after.is_some()
            || self.created_before.is_some()
    }
}

/// Proposals matching `filter`, newest first. Filters apply to the whole queue
/// (not just the newest page), so the SQL limit is only used when unfiltered.
pub async fn list_proposals_matching(
    store: &dyn Store,
    status: Option<&str>,
    filter: &ProposalListFilter,
    limit: usize,
) -> Result<Vec<OntologyProposal>> {
    let fetch = if filter.is_set() {
        i64::MAX as usize
    } else {
        limit
    };
    let mut proposals = store.list_ontology_proposals(status, fetch).await?;
    proposals.retain(|p| proposal_matches_filter(p, filter));
    proposals.truncate(limit);
    Ok(proposals)
}

pub fn proposal_matches_filter(p: &OntologyProposal, f: &ProposalListFilter) -> bool {
    if let Some(ref proposer) = f.proposer {
        let needle = proposer.trim();
        if needle.is_empty() || !p.proposed_by.contains(needle) {
            return false;
        }
    }
    if let Some(ref seat) = f.seat {
        let exact = seat.trim();
        if exact.is_empty() || p.proposed_by != exact {
            return false;
        }
    }
    if let Some(ref kind) = f.kind {
        let k = kind.trim();
        if !k.is_empty() {
            let matches = match k {
                "class" | "entity" | "link" => proposal_apply_tier(p) == k,
                other => p.kind == other,
            };
            if !matches {
                return false;
            }
        }
    }
    if let Some(ref after) = f.created_after {
        let a = after.trim();
        if !a.is_empty() && p.created_at.as_str() < a {
            return false;
        }
    }
    if let Some(ref before) = f.created_before {
        let b = before.trim();
        if !b.is_empty() && p.created_at.as_str() > b {
            return false;
        }
    }
    true
}

pub fn sort_proposals_for_decide(proposals: &mut [OntologyProposal]) {
    proposals.sort_by(|a, b| {
        proposal_decide_rank(a)
            .cmp(&proposal_decide_rank(b))
            .then_with(|| a.created_at.cmp(&b.created_at))
            .then_with(|| a.id.cmp(&b.id))
    });
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct BulkDecideItem {
    pub id: String,
    pub outcome: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct BulkDecideSummary {
    pub approved: usize,
    pub rejected: usize,
    pub failed: usize,
    pub items: Vec<BulkDecideItem>,
}

/// Apply the same per-proposal decide path to many pending proposals, ordered
/// so class mutations land before entities and links within one call.
pub async fn decide_proposals_bulk(
    store: &dyn Store,
    mut proposals: Vec<OntologyProposal>,
    approve: bool,
    decided_by: &str,
) -> BulkDecideSummary {
    sort_proposals_for_decide(&mut proposals);
    let mut approved = 0usize;
    let mut rejected = 0usize;
    let mut failed = 0usize;
    let mut items = Vec::with_capacity(proposals.len());
    for p in proposals {
        let id = p.id.clone();
        match decide_proposal(store, &id, approve, decided_by).await {
            Ok(decided) => {
                if approve {
                    approved += 1;
                } else {
                    rejected += 1;
                }
                items.push(BulkDecideItem {
                    id,
                    outcome: decided.status,
                    error: None,
                });
            }
            Err(e) => {
                failed += 1;
                items.push(BulkDecideItem {
                    id,
                    outcome: "failed".into(),
                    error: Some(e.to_string()),
                });
            }
        }
    }
    BulkDecideSummary {
        approved,
        rejected,
        failed,
        items,
    }
}

/// Human-lane direct entity write (#316). Validates like a `new_entity`
/// proposal but applies immediately — the board user is the approver.
/// `entity_kind` must be `class` | `instance` | `metric`; `atom_id` is an
/// optional backing atom. Returns the stored entity.
pub async fn create_entity(
    store: &dyn Store,
    entity_kind: &str,
    name: &str,
    atom_id: Option<&str>,
    attributes: Option<serde_json::Value>,
) -> Result<OntologyEntity> {
    let payload = serde_json::json!({
        "entity_kind": entity_kind,
        "name": name,
        "atom_id": atom_id,
        "attributes": attributes.unwrap_or_else(|| serde_json::json!({})),
    });
    // The class requirement governs agent proposals; human direct writes
    // (`/api/ontology/entity`) have no class field.
    let normalized = validate_proposal(store, PROPOSAL_NEW_ENTITY, &payload, Lane::Human).await?;
    let entity = OntologyEntity {
        id: payload_str(&normalized, "id")?.to_string(),
        kind: payload_str(&normalized, "entity_kind")?.to_string(),
        name: payload_str(&normalized, "name")?.to_string(),
        atom_id: normalized
            .get("atom_id")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        attributes: normalized
            .get("attributes")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({})),
    };
    store.upsert_ontology_entity(&entity).await?;
    Ok(entity)
}

/// Human-lane direct link write (#316). Validates endpoints and the closed
/// rel enum like a `new_link` proposal, then upserts an `approved` link.
pub async fn create_link(
    store: &dyn Store,
    from_id: &str,
    to_id: &str,
    rel: &str,
    actor: &str,
) -> Result<OntologyLink> {
    let payload = serde_json::json!({
        "from_id": from_id,
        "to_id": to_id,
        "rel": rel,
        "confidence": 1.0,
    });
    let normalized = validate_proposal(store, PROPOSAL_NEW_LINK, &payload, Lane::Human).await?;
    let rel_str = payload_str(&normalized, "rel")?;
    let rel = OntologyLinkType::parse(rel_str)
        .ok_or_else(|| KurultaiError::Store(format!("ontology_link: unknown rel {rel_str}")))?;
    let link = OntologyLink {
        id: format!(
            "link:{}:{}:{}",
            payload_str(&normalized, "from_id")?,
            rel_str,
            payload_str(&normalized, "to_id")?
        ),
        from_id: payload_str(&normalized, "from_id")?.to_string(),
        to_id: payload_str(&normalized, "to_id")?.to_string(),
        rel,
        confidence: normalized
            .get("confidence")
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0) as f32,
        status: "approved".into(),
        actor: actor.to_string(),
    };
    store.upsert_ontology_link(&link).await?;
    Ok(link)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restricted_views_scan_a_capped_number_of_rows() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::store::SqliteVecStore::open(dir.path().join("s.db"), 4).unwrap();
        let open = ScopedView::new(&store, SearchFilter::default());
        assert_eq!(open.fetch_limit(500), 500);
        let team = ScopedView::new(&store, SearchFilter::default().with_hub_team(Some("eng")));
        assert_eq!(team.fetch_limit(500), SCOPED_SCAN_CAP);
    }
    use crate::store::{migrations, SearchFilter, SqliteVecStore};
    use crate::types::{KnowledgeAtom, OntologyLinkType};
    use chrono::Utc;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_store() -> SqliteVecStore {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kurultai-ontology-{}-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        SqliteVecStore::open(dir.join("store.db"), 4).unwrap()
    }

    fn sample_atom(id: &str) -> KnowledgeAtom {
        KnowledgeAtom {
            id: id.into(),
            source: "markdown".into(),
            source_id: format!("/{id}.md"),
            title: "Fixture note".into(),
            summary: "KNOWN_PHRASE_ONTOLOGY_42".into(),
            content: "KNOWN_PHRASE_ONTOLOGY_42 body".into(),
            question: None,
            resolution: None,
            tags: vec!["test".into()],
            soft_labels: vec![],
            source_updated_at: Utc::now(),
            indexed_at: Utc::now(),
            embedding: None,
            metadata: HashMap::new(),
            ..Default::default()
        }
    }

    async fn propose(
        store: &SqliteVecStore,
        kind: &str,
        payload: serde_json::Value,
    ) -> OntologyProposal {
        submit_proposal(store, kind, payload, "agent:a", None, Default::default())
            .await
            .unwrap()
    }

    async fn status_of(store: &SqliteVecStore, id: &str) -> String {
        store
            .get_ontology_proposal(id)
            .await
            .unwrap()
            .unwrap()
            .status
    }

    #[tokio::test]
    async fn approving_a_second_class_with_the_same_id_fails_without_renaming() {
        let store = temp_store();
        let first = propose(
            &store,
            PROPOSAL_PROPOSE_CLASS,
            serde_json::json!({"id": "class:twin", "name": "First"}),
        )
        .await;
        let second = propose(
            &store,
            PROPOSAL_PROPOSE_CLASS,
            serde_json::json!({"id": "class:twin", "name": "Second"}),
        )
        .await;
        decide_proposal(&store, &first.id, true, "luke")
            .await
            .unwrap();
        let err = decide_proposal(&store, &second.id, true, "luke")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("already exists"), "{err}");
        let class = store.get_ontology_entity("class:twin").await.unwrap();
        assert_eq!(class.unwrap().name, "First");
        assert_eq!(status_of(&store, &second.id).await, PROPOSAL_PENDING);
    }

    #[tokio::test]
    async fn approval_cannot_overwrite_an_entity_created_after_submission() {
        for (kind, payload) in [
            (
                PROPOSAL_PROPOSE_CLASS,
                serde_json::json!({"id": "class:late", "name": "Draft"}),
            ),
            (
                PROPOSAL_NEW_ENTITY,
                serde_json::json!({"id": "class:late", "name": "Draft", "entity_kind": "class"}),
            ),
        ] {
            let store = temp_store();
            let draft = propose(&store, kind, payload).await;
            store
                .upsert_ontology_entity(&OntologyEntity {
                    id: "class:late".into(),
                    kind: "metric".into(),
                    name: "Taken".into(),
                    atom_id: None,
                    attributes: serde_json::json!({}),
                })
                .await
                .unwrap();
            let err = decide_proposal(&store, &draft.id, true, "luke")
                .await
                .unwrap_err();
            assert!(err.to_string().contains("already exists"), "{kind}: {err}");
            let kept = store
                .get_ontology_entity("class:late")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                (kept.kind.as_str(), kept.name.as_str()),
                ("metric", "Taken")
            );
            assert_eq!(status_of(&store, &draft.id).await, PROPOSAL_PENDING);
        }
    }

    #[tokio::test]
    async fn category_and_memory_link_drafts_have_class_and_link_tiers() {
        let store = temp_store();
        store.upsert(&sample_atom("tier-a")).await.unwrap();
        store.upsert(&sample_atom("tier-b")).await.unwrap();
        let link = propose(
            &store,
            PROPOSAL_MEMORY_LINK,
            serde_json::json!({"from_atom_id": "tier-a", "to_atom_id": "tier-b"}),
        )
        .await;
        let class = propose(
            &store,
            PROPOSAL_PROPOSE_CLASS,
            serde_json::json!({"name": "Tiered"}),
        )
        .await;
        assert_eq!(proposal_apply_tier(&class), "class");
        assert_eq!(proposal_apply_tier(&link), "link");
        let mut queue = vec![link.clone(), class.clone()];
        sort_proposals_for_decide(&mut queue);
        assert_eq!(queue[0].id, class.id);
    }

    #[tokio::test]
    async fn seed_classes_and_is_a_links() {
        let store = temp_store();
        assert_eq!(migrations::CURRENT_SCHEMA_VERSION, 28);

        let entities = store.list_ontology_entities(50).await.unwrap();
        let ids: Vec<&str> = entities.iter().map(|e| e.id.as_str()).collect();
        for class_id in SEEDED_CLASS_IDS {
            assert!(ids.contains(class_id), "missing {class_id}");
        }
        assert_eq!(entities.iter().filter(|e| e.kind == "class").count(), 6);

        let links = store.list_ontology_links(None).await.unwrap();
        let is_a: Vec<_> = links
            .iter()
            .filter(|l| l.rel == OntologyLinkType::IsA)
            .collect();
        assert_eq!(is_a.len(), 5);
        for child in [
            CLASS_NOTE,
            CLASS_CODE,
            CLASS_DECISION,
            CLASS_PERSON,
            CLASS_SYSTEM,
        ] {
            assert!(is_a
                .iter()
                .any(|l| l.from_id == child && l.to_id == CLASS_MEMORY));
        }
    }

    #[tokio::test]
    async fn promote_creates_entity_and_keeps_atom() {
        let store = temp_store();
        let atom = sample_atom("note-1");
        store.upsert(&atom).await.unwrap();

        let entity = promote_atom_to_entity(&store, "note-1", CLASS_NOTE, "test")
            .await
            .unwrap();
        assert_eq!(entity.id, "ent:note-1");
        assert_eq!(entity.kind, "instance");
        assert_eq!(entity.atom_id.as_deref(), Some("note-1"));

        let got = store
            .get_ontology_entity("ent:note-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(got, entity);

        let links = store.list_ontology_links(Some("ent:note-1")).await.unwrap();
        assert!(links
            .iter()
            .any(|l| { l.rel == OntologyLinkType::InstanceOf && l.to_id == CLASS_NOTE }));
        let by_atom = store.list_ontology_links(Some("note-1")).await.unwrap();
        assert!(by_atom
            .iter()
            .any(|l| l.rel == OntologyLinkType::InstanceOf));

        assert!(store.get("note-1").await.unwrap().is_some());
        let hits = store
            .fts_search("KNOWN_PHRASE_ONTOLOGY_42", 5, SearchFilter::default())
            .await
            .unwrap();
        assert!(hits.iter().any(|(a, _)| a.id == "note-1"));
    }

    #[tokio::test]
    async fn promote_missing_class_writes_nothing() {
        let store = temp_store();
        store.upsert(&sample_atom("note-2")).await.unwrap();
        let err = promote_atom_to_entity(&store, "note-2", "class:nope", "test")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("class:nope"));
        assert!(store
            .get_ontology_entity("ent:note-2")
            .await
            .unwrap()
            .is_none());
    }

    #[test]
    fn parse_unknown_rel_is_none() {
        assert_eq!(OntologyLinkType::parse("nope"), None);
        assert_eq!(OntologyLinkType::parse("is_a"), Some(OntologyLinkType::IsA));
    }

    // ── O3 proposal queue ────────────────────────────────────────────────────

    #[tokio::test]
    async fn propose_promote_is_pending_and_mutates_nothing() {
        let store = temp_store();
        store.upsert(&sample_atom("prop-atom")).await.unwrap();

        let p = submit_proposal(
            &store,
            PROPOSAL_PROMOTE_ATOM,
            serde_json::json!({"atom_id": "prop-atom", "class_id": CLASS_NOTE}),
            "agent:claude",
            Some("looks like a note".into()),
            AtomProvenance::default(),
        )
        .await
        .unwrap();

        assert_eq!(p.status, PROPOSAL_PENDING);
        assert_eq!(p.proposed_by, "agent:claude");
        assert!(p.decided_by.is_none());
        // Draft only — no entity or link exists yet.
        assert!(store
            .get_ontology_entity("ent:prop-atom")
            .await
            .unwrap()
            .is_none());
        assert!(store
            .list_ontology_links(Some("ent:prop-atom"))
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn approve_promote_applies_and_records_decision() {
        let store = temp_store();
        store.upsert(&sample_atom("prop-atom2")).await.unwrap();
        let p = submit_proposal(
            &store,
            PROPOSAL_PROMOTE_ATOM,
            serde_json::json!({"atom_id": "prop-atom2", "class_id": CLASS_NOTE}),
            "agent:claude",
            None,
            AtomProvenance::default(),
        )
        .await
        .unwrap();

        let decided = decide_proposal(&store, &p.id, true, "human:luke")
            .await
            .unwrap();
        assert_eq!(decided.status, PROPOSAL_APPROVED);
        assert_eq!(decided.decided_by.as_deref(), Some("human:luke"));
        assert!(decided.decided_at.is_some());

        let entity = store
            .get_ontology_entity("ent:prop-atom2")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(entity.atom_id.as_deref(), Some("prop-atom2"));
        let links = store
            .list_ontology_links(Some("ent:prop-atom2"))
            .await
            .unwrap();
        assert!(links.iter().any(|l| l.rel == OntologyLinkType::InstanceOf
            && l.to_id == CLASS_NOTE
            && l.actor == "agent:claude"));

        // A second decide must fail — already decided.
        let err = decide_proposal(&store, &p.id, true, "human:luke")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("already decided"));
    }

    #[tokio::test]
    async fn reject_mutates_nothing() {
        let store = temp_store();
        store.upsert(&sample_atom("prop-atom3")).await.unwrap();
        let p = submit_proposal(
            &store,
            PROPOSAL_PROMOTE_ATOM,
            serde_json::json!({"atom_id": "prop-atom3", "class_id": CLASS_NOTE}),
            "agent:codex",
            None,
            AtomProvenance::default(),
        )
        .await
        .unwrap();

        let decided = decide_proposal(&store, &p.id, false, "human:luke")
            .await
            .unwrap();
        assert_eq!(decided.status, PROPOSAL_REJECTED);
        assert!(store
            .get_ontology_entity("ent:prop-atom3")
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn propose_new_link_applies_on_approve() {
        let store = temp_store();
        for (id, kind, name) in [
            ("ent:a", "instance", "A"),
            ("class:custom", "class", "Custom"),
        ] {
            store
                .upsert_ontology_entity(&OntologyEntity {
                    id: id.into(),
                    kind: kind.into(),
                    name: name.into(),
                    atom_id: None,
                    attributes: serde_json::json!({}),
                })
                .await
                .unwrap();
        }
        let p = submit_proposal(
            &store,
            PROPOSAL_NEW_LINK,
            serde_json::json!({
                "from_id": "ent:a",
                "to_id": "class:custom",
                "rel": "instance_of",
                "confidence": 0.8,
            }),
            "agent:claude",
            None,
            AtomProvenance::default(),
        )
        .await
        .unwrap();

        decide_proposal(&store, &p.id, true, "human:luke")
            .await
            .unwrap();
        let links = store.list_ontology_links(Some("ent:a")).await.unwrap();
        let link = links
            .iter()
            .find(|l| l.to_id == "class:custom")
            .expect("link applied");
        assert_eq!(link.rel, OntologyLinkType::InstanceOf);
        assert!((link.confidence - 0.8).abs() < 1e-6);
        assert_eq!(link.status, "approved");
        assert_eq!(link.actor, "agent:claude");
    }

    #[tokio::test]
    async fn propose_new_entity_slugs_id_and_applies() {
        let store = temp_store();
        let p = submit_proposal(
            &store,
            PROPOSAL_NEW_ENTITY,
            serde_json::json!({"entity_kind": "class", "name": "Vector DB"}),
            "agent:hermes",
            None,
            AtomProvenance::default(),
        )
        .await
        .unwrap();
        assert_eq!(p.payload["id"], "class:vector-db");

        decide_proposal(&store, &p.id, true, "human:luke")
            .await
            .unwrap();
        let e = store
            .get_ontology_entity("class:vector-db")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(e.kind, "class");
        assert_eq!(e.name, "Vector DB");
    }

    #[tokio::test]
    async fn memory_link_stays_pending_until_human_approves() {
        let store = temp_store();
        store.upsert(&sample_atom("mem-a")).await.unwrap();
        store.upsert(&sample_atom("mem-b")).await.unwrap();

        let p = submit_memory_link_proposal(
            &store,
            "mem-a",
            "mem-b",
            Some("associates_with"),
            "agent:cursor",
            Some("related memories".into()),
            AtomProvenance::default(),
        )
        .await
        .unwrap();
        assert_eq!(p.kind, PROPOSAL_MEMORY_LINK);
        assert_eq!(p.status, PROPOSAL_PENDING);

        assert!(store
            .list_ontology_links(Some("mem-a"))
            .await
            .unwrap()
            .is_empty());

        decide_proposal(&store, &p.id, true, "human:luke")
            .await
            .unwrap();
        let links = store.list_ontology_links(Some("mem-a")).await.unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].status, LINK_STATUS_APPROVED);
        assert_eq!(links[0].from_id, "ent:mem-a");
        assert_eq!(links[0].to_id, "ent:mem-b");
        assert_eq!(links[0].rel, OntologyLinkType::AssociatesWith);
    }

    #[tokio::test]
    async fn invalid_proposals_write_nothing() {
        let store = temp_store();
        store.upsert(&sample_atom("prop-atom4")).await.unwrap();

        // Unknown kind.
        assert!(submit_proposal(
            &store,
            "bogus",
            serde_json::json!({}),
            "agent:x",
            None,
            AtomProvenance::default(),
        )
        .await
        .is_err());
        // Missing atom.
        assert!(submit_proposal(
            &store,
            PROPOSAL_PROMOTE_ATOM,
            serde_json::json!({"atom_id": "ghost", "class_id": CLASS_NOTE}),
            "agent:x",
            None,
            AtomProvenance::default(),
        )
        .await
        .is_err());
        // Non-class target.
        assert!(submit_proposal(
            &store,
            PROPOSAL_PROMOTE_ATOM,
            serde_json::json!({"atom_id": "prop-atom4", "class_id": "ent:other"}),
            "agent:x",
            None,
            AtomProvenance::default(),
        )
        .await
        .is_err());
        // Unknown rel.
        assert!(submit_proposal(
            &store,
            PROPOSAL_NEW_LINK,
            serde_json::json!({
                "from_id": CLASS_NOTE, "to_id": CLASS_MEMORY, "rel": "nope"
            }),
            "agent:x",
            None,
            AtomProvenance::default(),
        )
        .await
        .is_err());

        assert!(store
            .list_ontology_proposals(None, 10)
            .await
            .unwrap()
            .is_empty());
    }

    #[test]
    fn bulk_decide_order_class_entity_link() {
        let mk = |kind: &str, ek: Option<&str>, id: &str| OntologyProposal {
            id: id.into(),
            kind: kind.into(),
            payload: serde_json::json!({
                "entity_kind": ek,
            }),
            status: PROPOSAL_PENDING.into(),
            proposed_by: "agent:x".into(),
            reason: None,
            created_at: "2026-01-01 00:00:00".into(),
            decided_by: None,
            decided_at: None,
            proposer_provenance: Default::default(),
        };
        let mut proposals = vec![
            mk(PROPOSAL_NEW_LINK, None, "prop:link"),
            mk(PROPOSAL_NEW_ENTITY, Some("instance"), "prop:ent"),
            mk(PROPOSAL_PROMOTE_ATOM, None, "prop:class"),
            mk(PROPOSAL_NEW_ENTITY, Some("class"), "prop:class-ent"),
        ];
        sort_proposals_for_decide(&mut proposals);
        let ids: Vec<_> = proposals.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            ids,
            &["prop:class", "prop:class-ent", "prop:ent", "prop:link"]
        );
    }

    #[tokio::test]
    async fn bulk_decide_reports_partial_failures() {
        let store = temp_store();
        store.upsert(&sample_atom("bulk-ok")).await.unwrap();
        let ok = submit_proposal(
            &store,
            PROPOSAL_PROMOTE_ATOM,
            serde_json::json!({"atom_id": "bulk-ok", "class_id": CLASS_NOTE}),
            "agent:a",
            None,
            Default::default(),
        )
        .await
        .unwrap();

        let summary = decide_proposals_bulk(&store, vec![ok.clone(), ok], true, "human:luke").await;
        assert_eq!(summary.approved, 1);
        assert_eq!(summary.failed, 1);
        assert!(summary.items.iter().any(|i| i.error.is_some()));
    }

    #[tokio::test]
    async fn bulk_decide_approves_multiple_proposals() {
        let store = temp_store();
        store.upsert(&sample_atom("bulk-a")).await.unwrap();
        store.upsert(&sample_atom("bulk-b")).await.unwrap();
        let a = submit_proposal(
            &store,
            PROPOSAL_PROMOTE_ATOM,
            serde_json::json!({"atom_id": "bulk-a", "class_id": CLASS_NOTE}),
            "agent:a",
            None,
            Default::default(),
        )
        .await
        .unwrap();
        let b = submit_proposal(
            &store,
            PROPOSAL_PROMOTE_ATOM,
            serde_json::json!({"atom_id": "bulk-b", "class_id": CLASS_CODE}),
            "agent:a",
            None,
            Default::default(),
        )
        .await
        .unwrap();

        let summary = decide_proposals_bulk(&store, vec![b, a], true, "human:luke").await;
        assert_eq!(summary.approved, 2);
        assert_eq!(summary.failed, 0);
        assert!(store
            .get_ontology_entity("ent:bulk-a")
            .await
            .unwrap()
            .is_some());
        assert!(store
            .get_ontology_entity("ent:bulk-b")
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn duplicate_pending_proposal_rejected() {
        let store = temp_store();
        store.upsert(&sample_atom("prop-atom5")).await.unwrap();
        let payload = serde_json::json!({"atom_id": "prop-atom5", "class_id": CLASS_NOTE});
        submit_proposal(
            &store,
            PROPOSAL_PROMOTE_ATOM,
            payload.clone(),
            "agent:a",
            None,
            AtomProvenance::default(),
        )
        .await
        .unwrap();
        let err = submit_proposal(
            &store,
            PROPOSAL_PROMOTE_ATOM,
            payload,
            "agent:b",
            None,
            AtomProvenance::default(),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("duplicate"));
    }

    #[tokio::test]
    async fn human_create_entity_validates_and_stores() {
        let store = temp_store();

        let cls = create_entity(&store, "class", "Vector Store", None, None)
            .await
            .unwrap();
        assert_eq!(cls.id, "class:vector-store");
        assert_eq!(cls.kind, "class");
        assert_eq!(cls.name, "Vector Store");

        // Backed entity requires a real atom.
        assert!(
            create_entity(&store, "instance", "Ghost", Some("atom:nope"), None)
                .await
                .is_err()
        );
        store.upsert(&sample_atom("atom-7")).await.unwrap();
        let inst = create_entity(&store, "instance", "Fixture 7", Some("atom-7"), None)
            .await
            .unwrap();
        assert_eq!(inst.atom_id.as_deref(), Some("atom-7"));

        // Bad kind and duplicate id are rejected.
        assert!(create_entity(&store, "widget", "Nope", None, None)
            .await
            .is_err());
        assert!(create_entity(&store, "class", "Vector Store", None, None)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn human_create_link_validates_endpoints_and_rel() {
        let store = temp_store();
        create_entity(&store, "class", "Board Class", None, None)
            .await
            .unwrap();

        let link = create_link(
            &store,
            "class:board-class",
            CLASS_MEMORY,
            "is_a",
            "human:ui",
        )
        .await
        .unwrap();
        assert_eq!(link.rel, OntologyLinkType::IsA);
        assert_eq!(link.status, "approved");
        assert_eq!(link.actor, "human:ui");

        // Unknown rel, missing endpoint, and duplicate edge are rejected.
        assert!(create_link(
            &store,
            "class:board-class",
            CLASS_MEMORY,
            "nope",
            "human:ui"
        )
        .await
        .is_err());
        assert!(
            create_link(&store, "class:ghost", CLASS_MEMORY, "is_a", "human:ui")
                .await
                .is_err()
        );
        assert!(create_link(
            &store,
            "class:board-class",
            CLASS_MEMORY,
            "is_a",
            "human:ui"
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn delete_entity_cascades_links_and_missing_ids_err() {
        let store = temp_store();
        create_entity(&store, "class", "Doomed", None, None)
            .await
            .unwrap();
        create_link(&store, "class:doomed", CLASS_MEMORY, "is_a", "human:ui")
            .await
            .unwrap();

        store.delete_ontology_entity("class:doomed").await.unwrap();
        assert!(store
            .get_ontology_entity("class:doomed")
            .await
            .unwrap()
            .is_none());
        assert!(store
            .list_ontology_links(Some("class:doomed"))
            .await
            .unwrap()
            .is_empty());

        assert!(store.delete_ontology_entity("class:gone").await.is_err());

        let link = create_link(
            &store,
            CLASS_NOTE,
            CLASS_MEMORY,
            "associates_with",
            "human:ui",
        )
        .await
        .unwrap();
        store.delete_ontology_link(&link.id).await.unwrap();
        assert!(store.delete_ontology_link(&link.id).await.is_err());
    }

    #[tokio::test]
    async fn new_entity_instance_requires_class_id_and_creates_instance_of() {
        let store = temp_store();
        let p = submit_proposal(
            &store,
            PROPOSAL_NEW_ENTITY,
            serde_json::json!({
                "entity_kind": "instance",
                "name": "Skill Yam",
                "class_id": CLASS_SYSTEM,
            }),
            "agent:hermes",
            None,
            AtomProvenance::default(),
        )
        .await
        .unwrap();
        decide_proposal(&store, &p.id, true, "human:luke")
            .await
            .unwrap();
        let links = store
            .list_ontology_links(Some("ent:skill-yam"))
            .await
            .unwrap();
        assert!(links
            .iter()
            .any(|l| { l.rel == OntologyLinkType::InstanceOf && l.to_id == CLASS_SYSTEM }));
    }

    #[tokio::test]
    async fn new_entity_instance_without_class_id_rejected() {
        let store = temp_store();
        assert!(submit_proposal(
            &store,
            PROPOSAL_NEW_ENTITY,
            serde_json::json!({"entity_kind": "instance", "name": "Orphan"}),
            "agent:hermes",
            None,
            AtomProvenance::default(),
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn blocklisted_entity_id_rejected() {
        let store = temp_store();
        let _guard =
            crate::testutil::EnvGuard::set(PROPOSAL_ID_BLOCKLIST_ENV, "ent:ba-skill-,ba-skill-");
        let err = submit_proposal(
            &store,
            PROPOSAL_NEW_ENTITY,
            serde_json::json!({
                "entity_kind": "instance",
                "name": "ba-skill-yam",
                "class_id": CLASS_SYSTEM,
            }),
            "agent:hermes",
            None,
            AtomProvenance::default(),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("blocklist"));
    }

    #[tokio::test]
    async fn duplicate_link_triple_rejected_across_pending_and_approved() {
        let store = temp_store();
        for (id, kind, name) in [
            ("ent:left", "instance", "Left"),
            ("ent:right", "instance", "Right"),
        ] {
            store
                .upsert_ontology_entity(&OntologyEntity {
                    id: id.into(),
                    kind: kind.into(),
                    name: name.into(),
                    atom_id: None,
                    attributes: serde_json::json!({}),
                })
                .await
                .unwrap();
        }
        let p1 = submit_proposal(
            &store,
            PROPOSAL_NEW_LINK,
            serde_json::json!({
                "from_id": "ent:left",
                "to_id": "ent:right",
                "rel": "associates_with",
                "confidence": 0.5,
            }),
            "agent:a",
            None,
            AtomProvenance::default(),
        )
        .await
        .unwrap();
        let err = submit_proposal(
            &store,
            PROPOSAL_NEW_LINK,
            serde_json::json!({
                "from_id": "ent:left",
                "to_id": "ent:right",
                "rel": "associates_with",
                "confidence": 0.9,
            }),
            "agent:b",
            None,
            AtomProvenance::default(),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("already exists") || err.to_string().contains("pending"));

        decide_proposal(&store, &p1.id, true, "human:luke")
            .await
            .unwrap();
        let err2 = submit_proposal(
            &store,
            PROPOSAL_NEW_LINK,
            serde_json::json!({
                "from_id": "ent:left",
                "to_id": "ent:right",
                "rel": "associates_with",
                "confidence": 1.0,
            }),
            "agent:c",
            None,
            AtomProvenance::default(),
        )
        .await
        .unwrap_err();
        assert!(
            err2.to_string().contains("already exists") || err2.to_string().contains("pending")
        );
    }

    async fn put_entity(store: &SqliteVecStore, id: &str, kind: &str, name: &str) {
        store
            .upsert_ontology_entity(&OntologyEntity {
                id: id.into(),
                kind: kind.into(),
                name: name.into(),
                atom_id: None,
                attributes: serde_json::json!({}),
            })
            .await
            .unwrap();
    }

    async fn try_propose(
        store: &SqliteVecStore,
        kind: &str,
        payload: serde_json::Value,
    ) -> Result<OntologyProposal> {
        submit_proposal(store, kind, payload, "agent:a", None, Default::default()).await
    }

    /// A pending row written straight to the queue, as older builds left them.
    async fn queue_raw(store: &SqliteVecStore, id: &str, kind: &str, payload: serde_json::Value) {
        store
            .insert_ontology_proposal(&OntologyProposal {
                id: id.into(),
                kind: kind.into(),
                payload,
                status: PROPOSAL_PENDING.into(),
                proposed_by: "agent:a".into(),
                reason: None,
                created_at: "2026-01-01 00:00:00".into(),
                decided_by: None,
                decided_at: None,
                proposer_provenance: Default::default(),
            })
            .await
            .unwrap();
    }

    async fn missing(store: &SqliteVecStore, id: &str) -> bool {
        store.get_ontology_entity(id).await.unwrap().is_none()
    }

    fn instance(name: &str, class_id: &str) -> serde_json::Value {
        serde_json::json!({"entity_kind": "instance", "name": name, "class_id": class_id})
    }

    fn link(from: &str, to: &str, rel: &str) -> serde_json::Value {
        serde_json::json!({"from_id": from, "to_id": to, "rel": rel})
    }

    #[tokio::test]
    async fn instance_class_must_exist_and_be_a_class() {
        let store = temp_store();
        put_entity(&store, "metric:m", "metric", "M").await;
        for (class_id, want) in [("class:ghost", "not found"), ("metric:m", "expected class")] {
            let err = try_propose(&store, PROPOSAL_NEW_ENTITY, instance("Thing", class_id))
                .await
                .unwrap_err();
            assert!(err.to_string().contains(want), "{class_id}: {err}");
        }
    }

    #[tokio::test]
    async fn approval_without_a_usable_class_leaves_no_orphan_instance() {
        let store = temp_store();
        put_entity(&store, "class:gone", "class", "Gone").await;
        let stale = try_propose(&store, PROPOSAL_NEW_ENTITY, instance("Stale", "class:gone"))
            .await
            .unwrap();
        store.delete_ontology_entity("class:gone").await.unwrap();
        queue_raw(
            &store,
            "prop:legacy",
            PROPOSAL_NEW_ENTITY,
            serde_json::json!({"id": "ent:legacy", "entity_kind": "instance", "name": "Legacy"}),
        )
        .await;

        for id in [stale.id.as_str(), "prop:legacy"] {
            assert!(decide_proposal(&store, id, true, "luke").await.is_err());
        }
        let queued = store
            .list_ontology_proposals(Some(PROPOSAL_PENDING), 10)
            .await
            .unwrap();
        assert_eq!(queued.len(), 2);
        let summary = decide_proposals_bulk(&store, queued, true, "luke").await;
        assert_eq!(summary.approved, 0);
        assert!(missing(&store, "ent:stale").await);
        assert!(missing(&store, "ent:legacy").await);
        assert_eq!(status_of(&store, &stale.id).await, PROPOSAL_PENDING);
        assert_eq!(status_of(&store, "prop:legacy").await, PROPOSAL_PENDING);
    }

    #[tokio::test]
    async fn instance_of_approval_rechecks_the_class() {
        let store = temp_store();
        put_entity(&store, "class:temp", "class", "Temp").await;
        put_entity(&store, "ent:x", "instance", "X").await;
        let p = try_propose(
            &store,
            PROPOSAL_NEW_LINK,
            link("ent:x", "class:temp", "instance_of"),
        )
        .await
        .unwrap();
        store.delete_ontology_entity("class:temp").await.unwrap();
        assert!(decide_proposal(&store, &p.id, true, "luke").await.is_err());
        let links = store.list_ontology_links(Some("ent:x")).await.unwrap();
        assert!(links.is_empty());
    }

    #[tokio::test]
    async fn memory_link_instance_of_needs_an_existing_class() {
        let store = temp_store();
        store.upsert(&sample_atom("m-a")).await.unwrap();
        store.upsert(&sample_atom("m-b")).await.unwrap();
        let payload = serde_json::json!({
            "from_atom_id": "m-a", "to_atom_id": "m-b", "rel": "instance_of"
        });
        assert!(try_propose(&store, PROPOSAL_MEMORY_LINK, payload.clone())
            .await
            .is_err());
        queue_raw(&store, "prop:mem", PROPOSAL_MEMORY_LINK, payload).await;
        assert!(decide_proposal(&store, "prop:mem", true, "luke")
            .await
            .is_err());
        assert!(missing(&store, "ent:m-a").await);
        assert!(missing(&store, "ent:m-b").await);
    }

    #[tokio::test]
    async fn deleted_link_can_be_created_again() {
        let store = temp_store();
        put_entity(&store, "ent:l", "instance", "L").await;
        put_entity(&store, "ent:r", "instance", "R").await;
        let triple = link("ent:l", "ent:r", "associates_with");
        let p = try_propose(&store, PROPOSAL_NEW_LINK, triple.clone())
            .await
            .unwrap();
        decide_proposal(&store, &p.id, true, "luke").await.unwrap();
        let made = store.list_ontology_links(Some("ent:l")).await.unwrap();
        store.delete_ontology_link(&made[0].id).await.unwrap();

        try_propose(&store, PROPOSAL_NEW_LINK, triple)
            .await
            .unwrap();
        create_link(&store, "ent:l", "ent:r", "associates_with", "human:ui")
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn pending_agent_proposal_does_not_block_a_human_link() {
        let store = temp_store();
        put_entity(&store, "ent:l", "instance", "L").await;
        put_entity(&store, "ent:r", "instance", "R").await;
        let triple = link("ent:l", "ent:r", "associates_with");
        try_propose(&store, PROPOSAL_NEW_LINK, triple.clone())
            .await
            .unwrap();
        create_link(&store, "ent:l", "ent:r", "associates_with", "human:ui")
            .await
            .unwrap();
        assert!(
            create_link(&store, "ent:l", "ent:r", "associates_with", "human:ui")
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn pending_triple_is_found_behind_a_long_queue() {
        let store = temp_store();
        put_entity(&store, "ent:l", "instance", "L").await;
        put_entity(&store, "ent:r", "instance", "R").await;
        store.upsert(&sample_atom("q-a")).await.unwrap();
        store.upsert(&sample_atom("q-b")).await.unwrap();
        let mut triple = link("ent:l", "ent:r", "associates_with");
        triple["confidence"] = serde_json::json!(0.2);
        queue_raw(&store, "prop:old", PROPOSAL_NEW_LINK, triple).await;
        queue_raw(
            &store,
            "prop:old-mem",
            PROPOSAL_MEMORY_LINK,
            serde_json::json!({"from_atom_id": "q-a", "to_atom_id": "q-b"}),
        )
        .await;
        for i in 0..1001 {
            let mut row = store
                .get_ontology_proposal("prop:old")
                .await
                .unwrap()
                .unwrap();
            row.id = format!("prop:newer-{i}");
            row.payload = serde_json::json!({"n": i});
            row.created_at = "2026-06-01 00:00:00".into();
            store.insert_ontology_proposal(&row).await.unwrap();
        }
        for (kind, payload) in [
            (PROPOSAL_NEW_LINK, link("ent:l", "ent:r", "associates_with")),
            (
                PROPOSAL_MEMORY_LINK,
                serde_json::json!({"from_atom_id": "q-a", "to_atom_id": "q-b"}),
            ),
        ] {
            let err = try_propose(&store, kind, payload).await.unwrap_err();
            assert!(err.to_string().contains("pending"), "{kind}: {err}");
        }
    }

    #[tokio::test]
    async fn blocklist_applies_to_agents_not_humans() {
        let store = temp_store();
        let _guard = crate::testutil::EnvGuard::set(PROPOSAL_ID_BLOCKLIST_ENV, "ent:ba-skill-");
        assert!(try_propose(
            &store,
            PROPOSAL_NEW_ENTITY,
            instance("ba-skill-x", CLASS_SYSTEM)
        )
        .await
        .is_err());
        create_entity(&store, "instance", "ba-skill-x", None, None)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn blocklist_ignores_case_width_and_separators() {
        let store = temp_store();
        let _guard = crate::testutil::EnvGuard::set(PROPOSAL_ID_BLOCKLIST_ENV, "ent:ba-skill-");
        for name in [
            "BA-Skill-Yam",
            "  ba_skill_yam",
            "ba  skill  yam",
            "\u{ff42}\u{ff41}\u{ff0d}skill\u{ff0d}yam",
            "b\u{200b}a-ski\u{ad}ll-yam",
        ] {
            let mut payload = instance(name, CLASS_SYSTEM);
            payload["id"] = "ent:harmless".into();
            let res = try_propose(&store, PROPOSAL_NEW_ENTITY, payload).await;
            assert!(res.is_err(), "name {name:?} passed");
        }
        for id in ["ENT:BA-SKILL-yam", "ent:ba_skill_yam"] {
            let mut payload = instance("Harmless", CLASS_SYSTEM);
            payload["id"] = id.into();
            let res = try_propose(&store, PROPOSAL_NEW_ENTITY, payload).await;
            assert!(res.is_err(), "id {id} passed");
        }
        try_propose(
            &store,
            PROPOSAL_NEW_ENTITY,
            instance("ba-skillet", CLASS_SYSTEM),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn blocklist_covers_atom_instance_entities() {
        let store = temp_store();
        let mut blocked = sample_atom("blk");
        blocked.title = "BA Skill Yam".into();
        store.upsert(&blocked).await.unwrap();
        store.upsert(&sample_atom("ok")).await.unwrap();
        let promote = serde_json::json!({"atom_id": "blk", "class_id": CLASS_NOTE});
        let mem = serde_json::json!({"from_atom_id": "ok", "to_atom_id": "blk"});
        let _guard = crate::testutil::EnvGuard::set(PROPOSAL_ID_BLOCKLIST_ENV, "ba-skill-");

        for (kind, payload) in [
            (PROPOSAL_PROMOTE_ATOM, &promote),
            (PROPOSAL_MEMORY_LINK, &mem),
        ] {
            assert!(
                try_propose(&store, kind, payload.clone()).await.is_err(),
                "{kind}"
            );
            let id = format!("prop:{kind}");
            queue_raw(&store, &id, kind, payload.clone()).await;
            assert!(
                decide_proposal(&store, &id, true, "luke").await.is_err(),
                "{kind}"
            );
        }
        assert!(
            agent_promote_atom_to_entity(&store, "blk", CLASS_NOTE, "mcp:a")
                .await
                .is_err()
        );
        assert!(missing(&store, "ent:blk").await);
        assert!(missing(&store, "ent:ok").await);
        // The human lane is not restricted.
        promote_atom_to_entity(&store, "blk", CLASS_NOTE, "human:ui")
            .await
            .unwrap();
    }
}
