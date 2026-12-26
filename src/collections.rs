//! Typed collections (plan 2026-12-22-001 U1).
//!
//! A collection is a named schema of typed properties. Rows are ordinary
//! knowledge atoms (`source = collection:<slug>`, `source_id = <row_id>`)
//! carrying schema-validated properties in metadata, so rows reuse FTS/vector
//! search, visibility, trust lanes, supersede, and export. Relation properties
//! are mirrored to ontology `references` links (KTD3); there is no join table.
//!
//! Lane policy: collection rows are structured data, not prose, so non-contained
//! writes are trusted without the prose quality gate. Contained agent writes land
//! in quarantine and cannot replace a trusted row; re-upserting quarantined content
//! under containment keeps it quarantined.

use crate::embed::Embedder;
use crate::error::KurultaiError;
use crate::hashutil::atom_id;
use crate::store::Store;
use crate::types::{
    KnowledgeAtom, OntologyEntity, OntologyLink, OntologyLinkType, TrustLane, VisibilityScope,
};
use crate::write_policy::{WriteContext, WriteMode, CONTAINED_REASON};
use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// Serializes collection schema/row mutations in this process. The store methods
/// are separate awaits, so without this lock two concurrent upserts of one row_id
/// can both read `existing = None` and insert duplicate live atoms.
static COLLECTION_WRITE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub const SOURCE_PREFIX: &str = "collection:";
pub const DEFAULT_QUERY_LIMIT: usize = 50;
pub const MAX_QUERY_LIMIT: usize = 500;
pub const MAX_COLLECTION_ROWS: usize = 10_000;
const META_COLLECTION: &str = "collection";
const META_ROW_ID: &str = "row_id";
const META_PROPERTIES: &str = "properties";
const META_TEAM_ID: &str = "team_id";
const REL_LINK_PREFIX: &str = "collrel:";

#[derive(Debug, thiserror::Error)]
pub enum CollectionsError {
    #[error("{0}")]
    Validation(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Unsupported(String),
    #[error(transparent)]
    Store(KurultaiError),
}

impl From<KurultaiError> for CollectionsError {
    fn from(e: KurultaiError) -> Self {
        match e {
            KurultaiError::Store(msg) if msg.contains("not supported on this store") => {
                CollectionsError::Unsupported(msg)
            }
            other => CollectionsError::Store(other),
        }
    }
}

impl From<CollectionsError> for KurultaiError {
    fn from(e: CollectionsError) -> Self {
        match e {
            CollectionsError::Store(inner) => inner,
            other => KurultaiError::Query(other.to_string()),
        }
    }
}

pub type CResult<T> = std::result::Result<T, CollectionsError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PropertyType {
    Text,
    Number,
    Select,
    MultiSelect,
    Date,
    Url,
    Checkbox,
    Relation,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PropertyDef {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: PropertyType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relation_collection: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub properties: Vec<PropertyDef>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CollectionUpdate {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub properties: Option<Vec<PropertyDef>>,
    /// Drop stored row values that a narrowed schema no longer accepts.
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RowInput {
    #[serde(default)]
    pub row_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub properties: Map<String, Value>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub visibility: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Row {
    pub collection: String,
    pub row_id: String,
    pub atom_id: String,
    pub title: String,
    pub properties: Map<String, Value>,
    pub content: String,
    pub tags: Vec<String>,
    pub visibility: VisibilityScope,
    pub trust_lane: TrustLane,
    pub quarantine_reason: Option<String>,
    pub indexed_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub superseded_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RowFilter {
    pub property: String,
    #[serde(default)]
    pub op: Option<String>,
    #[serde(default)]
    pub value: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RowQuery {
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<usize>,
    #[serde(default)]
    pub sort_by: Option<String>,
    #[serde(default)]
    pub sort_dir: Option<String>,
    #[serde(default)]
    pub filters: Vec<RowFilter>,
    #[serde(default)]
    pub include_superseded: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RowQueryResult {
    pub collection: String,
    pub total: usize,
    pub limit: usize,
    pub offset: usize,
    pub rows: Vec<Row>,
}

pub fn row_source(slug: &str) -> String {
    format!("{SOURCE_PREFIX}{slug}")
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn validate_slug(slug: &str) -> CResult<()> {
    if slug.is_empty() || slug.len() > 64 {
        return Err(CollectionsError::Validation(
            "slug must be 1-64 characters".into(),
        ));
    }
    let ok_chars = slug
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    let ok_edges = slug
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && slug
            .chars()
            .last()
            .is_some_and(|c| c.is_ascii_alphanumeric());
    if !ok_chars || !ok_edges {
        return Err(CollectionsError::Validation(
            "slug must use lowercase letters, digits, '-' or '_' and start/end alphanumeric".into(),
        ));
    }
    Ok(())
}

/// Pure schema validation (no store lookups).
pub fn validate_collection(c: &Collection) -> CResult<()> {
    validate_slug(&c.slug)?;
    let name = c.name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(CollectionsError::Validation(
            "collection name must be 1-200 characters".into(),
        ));
    }
    if c.description.chars().count() > 2000 {
        return Err(CollectionsError::Validation(
            "description must be at most 2000 characters".into(),
        ));
    }
    if c.properties.len() > 200 {
        return Err(CollectionsError::Validation(
            "at most 200 properties per collection".into(),
        ));
    }
    let mut seen = HashSet::new();
    for p in &c.properties {
        let pname = p.name.trim();
        if pname.is_empty() || pname.chars().count() > 100 {
            return Err(CollectionsError::Validation(
                "property name must be 1-100 characters".into(),
            ));
        }
        if !seen.insert(pname.to_ascii_lowercase()) {
            return Err(CollectionsError::Validation(format!(
                "duplicate property '{}'",
                p.name
            )));
        }
        let is_select = matches!(p.kind, PropertyType::Select | PropertyType::MultiSelect);
        if let Some(opts) = &p.options {
            if !is_select {
                return Err(CollectionsError::Validation(format!(
                    "property '{}': options are only valid on select/multi_select",
                    p.name
                )));
            }
            if opts.is_empty() {
                return Err(CollectionsError::Validation(format!(
                    "property '{}': options must not be empty",
                    p.name
                )));
            }
            let mut seen_opts = HashSet::new();
            for opt in opts {
                if opt.trim().is_empty() {
                    return Err(CollectionsError::Validation(format!(
                        "property '{}': option must not be blank",
                        p.name
                    )));
                }
                if opt != opt.trim() {
                    return Err(CollectionsError::Validation(format!(
                        "property '{}': option '{}' must not have leading or trailing whitespace",
                        p.name, opt
                    )));
                }
                if !seen_opts.insert(opt.as_str()) {
                    return Err(CollectionsError::Validation(format!(
                        "property '{}': duplicate option '{}'",
                        p.name, opt
                    )));
                }
            }
        }
        if p.kind == PropertyType::Relation {
            match p.relation_collection.as_deref() {
                Some(target) if !target.trim().is_empty() => validate_slug(target.trim())?,
                _ => {
                    return Err(CollectionsError::Validation(format!(
                        "property '{}': relation requires relation_collection",
                        p.name
                    )))
                }
            }
        } else if p.relation_collection.is_some() {
            return Err(CollectionsError::Validation(format!(
                "property '{}': relation_collection is only valid on relation",
                p.name
            )));
        }
    }
    Ok(())
}

async fn validate_relation_targets(store: &dyn Store, c: &Collection) -> CResult<()> {
    for p in &c.properties {
        if let Some(target) = p.relation_collection.as_deref() {
            let target = target.trim();
            if target != c.slug && store.get_collection(target).await?.is_none() {
                return Err(CollectionsError::Validation(format!(
                    "property '{}': relation collection '{}' does not exist",
                    p.name, target
                )));
            }
        }
    }
    Ok(())
}

pub async fn list_collections(store: &dyn Store) -> CResult<Vec<Collection>> {
    Ok(store.list_collections().await?)
}

pub async fn get_collection(store: &dyn Store, slug: &str) -> CResult<Option<Collection>> {
    validate_slug(slug)?;
    Ok(store.get_collection(slug).await?)
}

async fn require_collection(store: &dyn Store, slug: &str) -> CResult<Collection> {
    validate_slug(slug)?;
    store
        .get_collection(slug)
        .await?
        .ok_or_else(|| CollectionsError::NotFound(format!("collection '{slug}' not found")))
}

pub async fn create_collection(store: &dyn Store, c: Collection) -> CResult<Collection> {
    let _guard = COLLECTION_WRITE_LOCK.lock().await;
    validate_collection(&c)?;
    validate_relation_targets(store, &c).await?;
    let now = now_rfc3339();
    let mut out = c;
    out.name = out.name.trim().to_string();
    out.created_at = now.clone();
    out.updated_at = now;
    if !store.insert_collection(&out).await? {
        return Err(CollectionsError::Conflict(format!(
            "collection '{}' already exists",
            out.slug
        )));
    }
    Ok(out)
}

/// Patch a collection. A schema change that would invalidate stored row values
/// is rejected unless `patch.force` is set, in which case those values are
/// cleared from the affected rows after the new schema is saved.
pub async fn update_collection(
    store: &dyn Store,
    embedder: Option<&dyn Embedder>,
    ctx: &WriteContext,
    slug: &str,
    patch: CollectionUpdate,
) -> CResult<Collection> {
    let _guard = COLLECTION_WRITE_LOCK.lock().await;
    let mut existing = require_collection(store, slug).await?;
    let previous = existing.clone();
    let properties_changed = patch.properties.is_some();
    if let Some(name) = patch.name {
        existing.name = name.trim().to_string();
    }
    if let Some(description) = patch.description {
        existing.description = description;
    }
    if let Some(properties) = patch.properties {
        existing.properties = properties;
    }
    validate_collection(&existing)?;
    let mut conflicts = Vec::new();
    if properties_changed {
        validate_relation_targets(store, &existing).await?;
        conflicts = find_schema_conflicts(store, &previous, &existing).await?;
        if !conflicts.is_empty() {
            if !patch.force {
                return Err(schema_conflict_error(&conflicts));
            }
            preflight_row_cleanup(store, ctx, &existing, &conflicts).await?;
        }
    }
    existing.updated_at = now_rfc3339();
    store.upsert_collection(&existing).await?;
    for conflict in &conflicts {
        clear_conflicting_values(store, embedder, ctx, &previous, &existing, conflict).await?;
    }
    Ok(existing)
}

/// A stored row holding values that the incoming schema does not accept.
struct RowConflict {
    atom: KnowledgeAtom,
    /// `(property name, reason)` pairs.
    properties: Vec<(String, String)>,
}

impl RowConflict {
    fn retained_properties(&self) -> Map<String, Value> {
        let mut kept = parse_row_properties(&self.atom);
        for (key, _) in &self.properties {
            kept.remove(key);
        }
        kept
    }
}

async fn find_schema_conflicts(
    store: &dyn Store,
    previous: &Collection,
    next: &Collection,
) -> CResult<Vec<RowConflict>> {
    let atoms = store
        .list_atoms_by_source(&row_source(&next.slug), MAX_COLLECTION_ROWS + 1)
        .await?;
    if atoms.len() > MAX_COLLECTION_ROWS {
        return Err(CollectionsError::Conflict(format!(
            "collection '{}' has more than {MAX_COLLECTION_ROWS} rows; its schema cannot be checked",
            next.slug
        )));
    }
    let mut conflicts = Vec::new();
    for atom in atoms {
        let mut bad = Vec::new();
        for (key, value) in &parse_row_properties(&atom) {
            if value.is_null() {
                continue;
            }
            let Some(def) = next.properties.iter().find(|p| &p.name == key) else {
                bad.push((key.clone(), "property removed".to_string()));
                continue;
            };
            let coerced = match coerce_property(def, value) {
                Ok(coerced) => coerced,
                Err(_) => {
                    let reason = match def.kind {
                        PropertyType::Select | PropertyType::MultiSelect => {
                            format!("{value} not an allowed option")
                        }
                        _ => format!("{value} does not fit the new type"),
                    };
                    bad.push((key.clone(), reason));
                    continue;
                }
            };
            // A new or retargeted relation must still point at real rows.
            let target_changed = !previous.properties.iter().any(|p| {
                &p.name == key
                    && p.kind == def.kind
                    && p.relation_collection == def.relation_collection
            });
            if def.kind != PropertyType::Relation || !target_changed {
                continue;
            }
            let (Some(target), Some(Value::Array(ids))) =
                (def.relation_collection.as_deref(), coerced)
            else {
                continue;
            };
            let target_source = row_source(target);
            for id in ids.iter().filter_map(Value::as_str) {
                if store.get_by_source_id(&target_source, id).await?.is_none() {
                    bad.push((key.clone(), format!("no row '{id}' in '{target}'")));
                    break;
                }
            }
        }
        if !bad.is_empty() {
            conflicts.push(RowConflict {
                atom,
                properties: bad,
            });
        }
    }
    conflicts.sort_by(|a, b| a.atom.source_id.cmp(&b.atom.source_id));
    Ok(conflicts)
}

fn schema_conflict_error(conflicts: &[RowConflict]) -> CollectionsError {
    let examples = conflicts
        .iter()
        .take(5)
        .map(|c| {
            let details = c
                .properties
                .iter()
                .map(|(key, reason)| format!("{key} ({reason})"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("row '{}': {details}", c.atom.source_id)
        })
        .collect::<Vec<_>>()
        .join("; ");
    CollectionsError::Conflict(format!(
        "schema change conflicts with {} row(s): {examples}; pass force=true to drop those values",
        conflicts.len()
    ))
}

/// Reject a forced cleanup that could not finish, before the schema is saved.
async fn preflight_row_cleanup(
    store: &dyn Store,
    ctx: &WriteContext,
    next: &Collection,
    conflicts: &[RowConflict],
) -> CResult<()> {
    for conflict in conflicts {
        if ctx.contains_writes() && conflict.atom.trust_lane == TrustLane::Trusted {
            return Err(CollectionsError::Conflict(format!(
                "row '{}' is trusted; contained agent writes cannot replace it",
                conflict.atom.source_id
            )));
        }
        resolve_relation_targets(store, next, &conflict.retained_properties(), None).await?;
    }
    Ok(())
}

async fn clear_conflicting_values(
    store: &dyn Store,
    embedder: Option<&dyn Embedder>,
    ctx: &WriteContext,
    previous: &Collection,
    next: &Collection,
    conflict: &RowConflict,
) -> CResult<()> {
    let atom = &conflict.atom;
    // Generated content must be rebuilt, or it would keep the dropped values.
    let generated =
        atom.content == build_content(&atom.title, previous, &parse_row_properties(atom));
    let content =
        generated.then(|| build_content(&atom.title, next, &conflict.retained_properties()));
    // A schema cleanup must not promote a quarantined row to trusted.
    let mut row_ctx = ctx.clone();
    if atom.trust_lane == TrustLane::Quarantine {
        row_ctx.mode = WriteMode::SharedClosed;
    }
    let input = RowInput {
        row_id: atom.source_id.clone(),
        title: String::new(),
        // Removed properties are omitted by the merge; naming them would be
        // rejected as unknown.
        properties: conflict
            .properties
            .iter()
            .filter(|(key, _)| next.properties.iter().any(|p| &p.name == key))
            .map(|(key, _)| (key.clone(), Value::Null))
            .collect(),
        content,
        tags: None,
        visibility: None,
    };
    upsert_row_locked(store, embedder, &row_ctx, None, &next.slug, input).await?;
    Ok(())
}

pub async fn delete_collection(
    store: &dyn Store,
    slug: &str,
    force: bool,
    hub_team_id: Option<&str>,
) -> CResult<()> {
    let _guard = COLLECTION_WRITE_LOCK.lock().await;
    require_collection(store, slug).await?;
    let source = row_source(slug);
    let rows = store
        .list_atoms_by_source(&source, MAX_COLLECTION_ROWS + 1)
        .await?;
    if rows.iter().any(|a| !row_visible(a, hub_team_id)) {
        return Err(CollectionsError::Conflict(format!(
            "collection '{slug}' contains rows not visible to this caller"
        )));
    }
    if !rows.is_empty() && !force {
        let total = store.count_atoms_by_source(&source).await?;
        return Err(CollectionsError::Conflict(format!(
            "collection '{slug}' has {total} row(s); pass force=true to delete them"
        )));
    }
    loop {
        let batch = store.list_atoms_by_source(&source, 500).await?;
        if batch.is_empty() {
            break;
        }
        for atom in batch {
            delete_row_storage(store, &atom).await?;
        }
    }
    store.delete_collection(slug).await?;
    Ok(())
}

fn canonical_number(n: &serde_json::Number) -> CResult<Value> {
    let f = n
        .as_f64()
        .filter(|f| f.is_finite())
        .ok_or_else(|| CollectionsError::Validation("number must be finite".into()))?;
    if f.fract() == 0.0 && f.abs() <= 9_007_199_254_740_992.0 {
        Ok(json!(f as i64))
    } else {
        Ok(json!(f))
    }
}

fn parse_string_list(def: &PropertyDef, raw: &Value, non_string_err: &str) -> CResult<Vec<String>> {
    let err = || CollectionsError::Validation(format!("property '{}': {non_string_err}", def.name));
    match raw {
        Value::String(s) => Ok(vec![s.trim().to_string()]),
        Value::Array(arr) => arr
            .iter()
            .map(|item| item.as_str().map(|s| s.trim().to_string()).ok_or_else(err))
            .collect(),
        _ => Err(err()),
    }
}

fn require_option(def: &PropertyDef, value: &str) -> CResult<()> {
    if let Some(options) = &def.options {
        if !options.iter().any(|o| o == value) {
            return Err(CollectionsError::Validation(format!(
                "property '{}': value is not one of the configured options",
                def.name
            )));
        }
    }
    Ok(())
}

/// Coerce a raw JSON value to a property's canonical representation.
/// `Ok(None)` clears the property (`null`).
pub fn coerce_property(def: &PropertyDef, raw: &Value) -> CResult<Option<Value>> {
    if raw.is_null() {
        return Ok(None);
    }
    let err = |msg: &str| CollectionsError::Validation(format!("property '{}': {msg}", def.name));
    let out = match def.kind {
        PropertyType::Text => match raw {
            Value::String(s) => json!(s),
            Value::Number(n) => json!(n.to_string()),
            Value::Bool(b) => json!(b.to_string()),
            _ => return Err(err("expected text")),
        },
        PropertyType::Number => {
            let val = match raw {
                Value::Number(n) => canonical_number(n)?,
                Value::String(s) => {
                    let t = s.trim();
                    if t.is_empty() {
                        return Err(err("expected a number"));
                    }
                    if let Ok(i) = t.parse::<i64>() {
                        json!(i)
                    } else {
                        let f = t.parse::<f64>().map_err(|_| err("expected a number"))?;
                        canonical_number(
                            &serde_json::Number::from_f64(f)
                                .ok_or_else(|| err("number must be finite"))?,
                        )?
                    }
                }
                _ => return Err(err("expected a number")),
            };
            val
        }
        PropertyType::Checkbox => {
            let b = match raw {
                Value::Bool(b) => *b,
                Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                    "true" | "1" | "yes" | "on" => true,
                    "false" | "0" | "no" | "off" => false,
                    _ => return Err(err("expected a checkbox value")),
                },
                Value::Number(n) if n.as_i64() == Some(0) => false,
                Value::Number(n) if n.as_i64() == Some(1) => true,
                _ => return Err(err("expected a checkbox value")),
            };
            json!(b)
        }
        PropertyType::Date => {
            let s = raw
                .as_str()
                .ok_or_else(|| err("expected a date string"))?
                .trim();
            if NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok() {
                json!(s)
            } else if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
                json!(dt
                    .with_timezone(&Utc)
                    .to_rfc3339_opts(SecondsFormat::Secs, true))
            } else {
                return Err(err("expected YYYY-MM-DD or RFC3339 date"));
            }
        }
        PropertyType::Url => {
            let s = raw
                .as_str()
                .ok_or_else(|| err("expected a URL string"))?
                .trim();
            let rest = s
                .strip_prefix("https://")
                .or_else(|| s.strip_prefix("http://"))
                .ok_or_else(|| err("URL must start with http:// or https://"))?;
            if rest.is_empty() || rest.chars().any(char::is_whitespace) {
                return Err(err("invalid URL"));
            }
            json!(s)
        }
        PropertyType::Select => {
            let s = raw
                .as_str()
                .ok_or_else(|| err("expected a select option string"))?
                .trim();
            if s.is_empty() {
                return Err(err("select value must not be blank"));
            }
            require_option(def, s)?;
            json!(s)
        }
        PropertyType::MultiSelect => {
            let items = parse_string_list(
                def,
                raw,
                if matches!(raw, Value::Array(_)) {
                    "multi_select items must be strings"
                } else {
                    "expected a string or array of strings"
                },
            )?;
            let mut seen = HashSet::new();
            for item in &items {
                if item.is_empty() {
                    return Err(err("multi_select values must not be blank"));
                }
                require_option(def, item)?;
                if !seen.insert(item.clone()) {
                    return Err(err("duplicate multi_select value"));
                }
            }
            json!(items)
        }
        PropertyType::Relation => {
            let items = parse_string_list(
                def,
                raw,
                if matches!(raw, Value::Array(_)) {
                    "relation items must be strings"
                } else {
                    "expected a row id or array of row ids"
                },
            )?;
            let mut seen = HashSet::new();
            let mut deduped = Vec::new();
            for item in items {
                if item.is_empty() {
                    return Err(err("relation row ids must not be blank"));
                }
                if seen.insert(item.clone()) {
                    deduped.push(item);
                }
            }
            json!(deduped)
        }
    };
    Ok(Some(out))
}

fn value_to_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(arr) => arr.iter().map(value_to_text).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

fn build_content(title: &str, collection: &Collection, properties: &Map<String, Value>) -> String {
    let mut lines = vec![title.to_string()];
    for def in &collection.properties {
        if let Some(v) = properties.get(&def.name) {
            lines.push(format!("{}: {}", def.name, value_to_text(v)));
        }
    }
    lines.join("\n")
}

fn validate_row_properties(
    collection: &Collection,
    raw: &Map<String, Value>,
) -> CResult<Map<String, Value>> {
    let defs: HashMap<&str, &PropertyDef> = collection
        .properties
        .iter()
        .map(|p| (p.name.as_str(), p))
        .collect();
    for key in raw.keys() {
        if !defs.contains_key(key.as_str()) {
            return Err(CollectionsError::Validation(format!(
                "unknown property '{key}' for collection '{}'",
                collection.slug
            )));
        }
    }
    let mut out = Map::new();
    for def in &collection.properties {
        if let Some(raw_val) = raw.get(&def.name) {
            if let Some(canon) = coerce_property(def, raw_val)? {
                out.insert(def.name.clone(), canon);
            }
        }
    }
    Ok(out)
}

struct RelationTarget {
    prop: String,
    target_collection: String,
    target_row_id: String,
    target_title: String,
    target_atom_id: String,
}

async fn resolve_relation_targets(
    store: &dyn Store,
    collection: &Collection,
    properties: &Map<String, Value>,
    hub_team_id: Option<&str>,
) -> CResult<Vec<RelationTarget>> {
    let mut targets = Vec::new();
    for def in &collection.properties {
        if def.kind != PropertyType::Relation {
            continue;
        }
        let Some(values) = properties.get(&def.name).and_then(|v| v.as_array()) else {
            continue;
        };
        let target_collection = def.relation_collection.as_deref().ok_or_else(|| {
            CollectionsError::Validation(format!(
                "property '{}': missing relation_collection",
                def.name
            ))
        })?;
        let target_source = row_source(target_collection);
        for value in values {
            let target_row_id = value.as_str().ok_or_else(|| {
                CollectionsError::Validation(format!(
                    "property '{}': relation id must be a string",
                    def.name
                ))
            })?;
            let atom = store
                .get_by_source_id(&target_source, target_row_id)
                .await?
                .filter(|a| row_visible(a, hub_team_id))
                .ok_or_else(|| {
                    CollectionsError::Validation(format!(
                        "property '{}': relation target '{}/{}' does not exist",
                        def.name, target_collection, target_row_id
                    ))
                })?;
            targets.push(RelationTarget {
                prop: def.name.clone(),
                target_collection: target_collection.to_string(),
                target_row_id: target_row_id.to_string(),
                target_title: atom.title.clone(),
                target_atom_id: atom.id,
            });
        }
    }
    Ok(targets)
}

/// Stable ontology entity id for a collection row. Unlike atom ids, this does
/// not change when row content changes, so existing links stay valid across
/// updates and survive the nightly stale-ontology prune.
fn row_entity_id(collection_slug: &str, row_id: &str) -> String {
    format!("ent:collection:{collection_slug}:{row_id}")
}

fn parse_row_properties(atom: &KnowledgeAtom) -> Map<String, Value> {
    atom.metadata
        .get(META_PROPERTIES)
        .and_then(|s| serde_json::from_str::<Map<String, Value>>(s).ok())
        .unwrap_or_default()
}

async fn upsert_row_entity(
    store: &dyn Store,
    entity_id: &str,
    title: &str,
    atom_id: &str,
    collection_slug: &str,
    row_id: &str,
) -> CResult<()> {
    store
        .upsert_ontology_entity(&OntologyEntity {
            id: entity_id.to_string(),
            kind: "instance".into(),
            name: title.to_string(),
            atom_id: Some(atom_id.to_string()),
            attributes: json!({ "collection": collection_slug, "row_id": row_id }),
        })
        .await?;
    Ok(())
}

async fn ensure_row_entity(
    store: &dyn Store,
    collection_slug: &str,
    row_id: &str,
    title: &str,
    atom_id: &str,
) -> CResult<String> {
    let entity_id = row_entity_id(collection_slug, row_id);
    let current = store.get_ontology_entity(&entity_id).await?;
    let is_stale = current.as_ref().is_none_or(|e| {
        e.atom_id.as_deref() != Some(atom_id) || e.name != title || e.kind != "instance"
    });
    if is_stale {
        upsert_row_entity(store, &entity_id, title, atom_id, collection_slug, row_id).await?;
    }
    Ok(entity_id)
}

async fn clear_outgoing_collection_links(store: &dyn Store, entity_id: &str) -> CResult<()> {
    let links = store.list_ontology_links(Some(entity_id)).await?;
    for link in links {
        if link.from_id == entity_id && link.id.starts_with(REL_LINK_PREFIX) {
            store.delete_ontology_link(&link.id).await?;
        }
    }
    Ok(())
}

async fn delete_row_storage(store: &dyn Store, atom: &KnowledgeAtom) -> CResult<()> {
    let collection_slug = atom
        .metadata
        .get(META_COLLECTION)
        .map(String::as_str)
        .unwrap_or_else(|| {
            atom.source
                .strip_prefix(SOURCE_PREFIX)
                .unwrap_or(&atom.source)
        });
    let entity_id = row_entity_id(collection_slug, &atom.source_id);
    if store.get_ontology_entity(&entity_id).await?.is_some() {
        store.delete_ontology_entity(&entity_id).await?;
    }
    store.delete_atom(&atom.id).await?;
    Ok(())
}

/// Visibility rule for a row atom.
///
/// Local solo callers (`hub_team_id == None`) see every row, matching the
/// existing solo daemon behavior. Hub callers see `company` rows and `team`
/// rows stamped with their team id; `personal` rows are never shared.
pub fn row_visible(atom: &KnowledgeAtom, hub_team_id: Option<&str>) -> bool {
    let Some(team) = hub_team_id else {
        return true;
    };
    match atom.visibility {
        VisibilityScope::Company => true,
        VisibilityScope::Team => atom.metadata.get(META_TEAM_ID).is_some_and(|t| t == team),
        VisibilityScope::Personal => false,
    }
}

fn parse_visibility(raw: Option<&str>) -> CResult<Option<VisibilityScope>> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some("personal") => Ok(Some(VisibilityScope::Personal)),
        Some("team") => Ok(Some(VisibilityScope::Team)),
        Some("company") => Ok(Some(VisibilityScope::Company)),
        Some(other) => Err(CollectionsError::Validation(format!(
            "unknown visibility '{other}' (expected personal, team, or company)"
        ))),
    }
}

pub fn row_from_atom(collection_slug: &str, atom: &KnowledgeAtom) -> Row {
    let properties = atom
        .metadata
        .get(META_PROPERTIES)
        .and_then(|s| serde_json::from_str::<Map<String, Value>>(s).ok())
        .unwrap_or_default();
    Row {
        collection: collection_slug.to_string(),
        row_id: atom.source_id.clone(),
        atom_id: atom.id.clone(),
        title: atom.title.clone(),
        properties,
        content: atom.content.clone(),
        tags: atom.tags.clone(),
        visibility: atom.visibility,
        trust_lane: atom.trust_lane,
        quarantine_reason: atom.quarantine_reason.clone(),
        indexed_at: atom.indexed_at,
        updated_at: atom.source_updated_at,
        superseded_at: atom.superseded_at,
    }
}

pub async fn upsert_row(
    store: &dyn Store,
    embedder: Option<&dyn Embedder>,
    ctx: &WriteContext,
    hub_team_id: Option<&str>,
    collection_slug: &str,
    input: RowInput,
) -> CResult<Row> {
    let _guard = COLLECTION_WRITE_LOCK.lock().await;
    upsert_row_locked(store, embedder, ctx, hub_team_id, collection_slug, input).await
}

/// Row upsert body. The caller must hold `COLLECTION_WRITE_LOCK`.
async fn upsert_row_locked(
    store: &dyn Store,
    embedder: Option<&dyn Embedder>,
    ctx: &WriteContext,
    hub_team_id: Option<&str>,
    collection_slug: &str,
    input: RowInput,
) -> CResult<Row> {
    let collection = require_collection(store, collection_slug).await?;
    let row_id = input.row_id.trim();
    if row_id.is_empty() || row_id.chars().count() > 200 {
        return Err(CollectionsError::Validation(
            "row_id must be 1-200 characters".into(),
        ));
    }
    if row_id.chars().any(char::is_whitespace) {
        return Err(CollectionsError::Validation(
            "row_id must not contain whitespace".into(),
        ));
    }
    let source = row_source(collection_slug);
    let existing = store.get_by_source_id(&source, row_id).await?;
    if let Some(atom) = &existing {
        if !row_visible(atom, hub_team_id) {
            return Err(CollectionsError::NotFound(format!(
                "row '{row_id}' not found in collection '{collection_slug}'"
            )));
        }
        if ctx.contains_writes() && atom.trust_lane == TrustLane::Trusted {
            return Err(CollectionsError::Conflict(format!(
                "row '{row_id}' is trusted; contained agent writes cannot replace it"
            )));
        }
    } else {
        let count = store.count_atoms_by_source(&source).await?;
        if count >= MAX_COLLECTION_ROWS {
            return Err(CollectionsError::Conflict(format!(
                "collection '{collection_slug}' reached the {MAX_COLLECTION_ROWS} row limit"
            )));
        }
    }

    let mut merged = existing
        .as_ref()
        .map(parse_row_properties)
        .unwrap_or_default();
    merged.retain(|key, _| collection.properties.iter().any(|p| &p.name == key));
    // Caller values win, including `null`, which clears the property.
    merged.extend(input.properties.clone());
    let properties = validate_row_properties(&collection, &merged)?;

    let requested_title = input.title.trim();
    let title = if requested_title.is_empty() {
        existing
            .as_ref()
            .map(|a| a.title.clone())
            .ok_or_else(|| CollectionsError::Validation("title must be 1-300 characters".into()))?
    } else {
        if requested_title.chars().count() > 300 {
            return Err(CollectionsError::Validation(
                "title must be 1-300 characters".into(),
            ));
        }
        requested_title.to_string()
    };

    let requested_visibility = parse_visibility(input.visibility.as_deref())?;
    let visibility = match requested_visibility {
        Some(v) => v,
        None => existing
            .as_ref()
            .map(|a| a.visibility)
            .unwrap_or(VisibilityScope::Personal),
    };
    if hub_team_id.is_some() && visibility == VisibilityScope::Personal {
        return Err(CollectionsError::Validation(
            "personal rows are not writable on a shared hub; use team or company".into(),
        ));
    }
    let relation_targets =
        resolve_relation_targets(store, &collection, &properties, hub_team_id).await?;

    let existing_content_generated = existing.as_ref().is_some_and(|a| {
        let old_props = parse_row_properties(a);
        a.content == build_content(&a.title, &collection, &old_props)
    });
    let content = match input
        .content
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(custom) => custom.to_string(),
        None => match existing.as_ref() {
            Some(a) if !existing_content_generated && !a.content.trim().is_empty() => {
                a.content.clone()
            }
            _ => build_content(&title, &collection, &properties),
        },
    };

    let input_tags: Vec<String> = match &input.tags {
        Some(tags) => tags.clone(),
        None => existing
            .as_ref()
            .map(|a| {
                a.tags
                    .iter()
                    .filter(|t| t.as_str() != source.as_str())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default(),
    };
    let mut tags = Vec::new();
    let mut seen_tags = HashSet::new();
    for tag in &input_tags {
        let t = tag.trim();
        if !t.is_empty() && seen_tags.insert(t.to_string()) {
            tags.push(t.to_string());
        }
    }
    if seen_tags.insert(source.clone()) {
        tags.push(source.clone());
    }

    let mut meta: HashMap<String, String> = HashMap::new();
    meta.insert(META_COLLECTION.into(), collection_slug.to_string());
    meta.insert(META_ROW_ID.into(), row_id.to_string());
    meta.insert(
        META_PROPERTIES.into(),
        serde_json::to_string(&properties)
            .map_err(|e| KurultaiError::Query(format!("properties serialize: {e}")))?,
    );
    if visibility == VisibilityScope::Team {
        if let Some(team) = hub_team_id.map(str::to_string).or_else(|| {
            existing
                .as_ref()
                .and_then(|a| a.metadata.get(META_TEAM_ID).cloned())
        }) {
            meta.insert(META_TEAM_ID.into(), team);
        }
    }
    ctx.stamp(&mut meta);

    let now = Utc::now();
    let mut atom = KnowledgeAtom {
        id: atom_id(&source, row_id, &content),
        source: source.clone(),
        source_id: row_id.to_string(),
        title: title.clone(),
        summary: content.chars().take(280).collect(),
        content: content.clone(),
        tags,
        source_updated_at: now,
        indexed_at: now,
        metadata: meta,
        visibility,
        ..Default::default()
    };
    crate::provenance::stamp_atom(&mut atom, ctx, "agent_write");
    if ctx.contains_writes() {
        atom.trust_lane = TrustLane::Quarantine;
        atom.quarantine_reason = Some(CONTAINED_REASON.to_string());
    } else {
        atom.trust_lane = TrustLane::Trusted;
    }
    if atom.trust_lane == TrustLane::Trusted {
        if let Some(embedder) = embedder.filter(|e| e.is_live()) {
            let text = crate::embed::embed_input(&atom);
            match embedder.embed(&text).await {
                Ok(emb) => {
                    atom.embedding = Some(emb);
                    atom.embed_model = Some(crate::embed::embed_model_id(embedder));
                }
                Err(e) => tracing::warn!(
                    "collection row embedding failed for {collection_slug}/{row_id}: {e}"
                ),
            }
        }
    }

    let old_id = existing.as_ref().map(|a| a.id.clone());
    let source_entity = row_entity_id(collection_slug, row_id);
    let had_entity = store.get_ontology_entity(&source_entity).await?.is_some();
    store.upsert(&atom).await?;
    // Retire the replaced atom straight away so a later entity/link failure
    // cannot leave two live atoms for one row_id.
    if let Some(old) = old_id.as_deref() {
        if old != atom.id {
            store.delete_atom(old).await?;
        }
    }
    if had_entity || !relation_targets.is_empty() {
        upsert_row_entity(
            store,
            &source_entity,
            &atom.title,
            &atom.id,
            collection_slug,
            row_id,
        )
        .await?;
    }
    if had_entity {
        clear_outgoing_collection_links(store, &source_entity).await?;
    }
    for target in &relation_targets {
        let target_entity = ensure_row_entity(
            store,
            &target.target_collection,
            &target.target_row_id,
            &target.target_title,
            &target.target_atom_id,
        )
        .await?;
        let link = OntologyLink {
            id: format!(
                "{REL_LINK_PREFIX}{source_entity}:{}:{target_entity}",
                target.prop
            ),
            from_id: source_entity.clone(),
            to_id: target_entity,
            rel: OntologyLinkType::References,
            confidence: 1.0,
            status: "approved".into(),
            actor: ctx.actor(),
        };
        store.upsert_ontology_link(&link).await?;
    }
    if had_entity || !relation_targets.is_empty() {
        let links = store.list_ontology_links(Some(&source_entity)).await?;
        if links.is_empty() && store.get_ontology_entity(&source_entity).await?.is_some() {
            store.delete_ontology_entity(&source_entity).await?;
        }
    }
    Ok(row_from_atom(collection_slug, &atom))
}

pub async fn get_row(
    store: &dyn Store,
    collection_slug: &str,
    row_id: &str,
    hub_team_id: Option<&str>,
) -> CResult<Option<Row>> {
    require_collection(store, collection_slug).await?;
    let atom = store
        .get_by_source_id(&row_source(collection_slug), row_id)
        .await?;
    Ok(atom
        .filter(|a| row_visible(a, hub_team_id))
        .map(|a| row_from_atom(collection_slug, &a)))
}

pub async fn delete_row(
    store: &dyn Store,
    collection_slug: &str,
    row_id: &str,
    hub_team_id: Option<&str>,
) -> CResult<()> {
    let _guard = COLLECTION_WRITE_LOCK.lock().await;
    require_collection(store, collection_slug).await?;
    let atom = store
        .get_by_source_id(&row_source(collection_slug), row_id)
        .await?
        .filter(|a| row_visible(a, hub_team_id))
        .ok_or_else(|| {
            CollectionsError::NotFound(format!(
                "row '{row_id}' not found in collection '{collection_slug}'"
            ))
        })?;
    delete_row_storage(store, &atom).await?;
    Ok(())
}

fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() < f64::EPSILON,
            _ => false,
        },
        _ => a == b,
    }
}

fn json_cmp(a: &Value, b: &Value) -> Option<Ordering> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64()?, y.as_f64()?);
            x.partial_cmp(&y)
        }
        (Value::String(x), Value::String(y)) => Some(x.cmp(y)),
        _ => None,
    }
}

fn validate_filter_ops(filters: &[RowFilter]) -> CResult<()> {
    for f in filters {
        match f.op.as_deref().unwrap_or("eq") {
            "eq" | "neq" | "contains" | "gt" | "gte" | "lt" | "lte" => {}
            "in" => {
                if !matches!(f.value, Value::Array(_)) {
                    return Err(CollectionsError::Validation(
                        "op 'in' requires an array value".into(),
                    ));
                }
            }
            other => {
                return Err(CollectionsError::Validation(format!(
                    "unknown filter op '{other}'"
                )));
            }
        }
    }
    Ok(())
}

fn matches_filter(row: &Row, f: &RowFilter) -> CResult<bool> {
    let op = f.op.as_deref().unwrap_or("eq");
    let value = row.properties.get(&f.property);
    let matched = match op {
        "eq" => value.is_some_and(|v| json_eq(v, &f.value)),
        "neq" => value.is_none_or(|v| !json_eq(v, &f.value)),
        "contains" => match (value, &f.value) {
            (Some(Value::String(s)), Value::String(needle)) => s
                .to_ascii_lowercase()
                .contains(&needle.to_ascii_lowercase()),
            (Some(Value::Array(items)), needle) => items.iter().any(|i| json_eq(i, needle)),
            _ => false,
        },
        "in" => match &f.value {
            Value::Array(items) => value.is_some_and(|v| items.iter().any(|i| json_eq(v, i))),
            _ => {
                return Err(CollectionsError::Validation(
                    "op 'in' requires an array value".into(),
                ))
            }
        },
        "gt" | "gte" | "lt" | "lte" => match (value, &f.value) {
            (Some(v), expected) => match json_cmp(v, expected) {
                Some(ord) => match op {
                    "gt" => ord == Ordering::Greater,
                    "gte" => ord != Ordering::Less,
                    "lt" => ord == Ordering::Less,
                    _ => ord != Ordering::Greater,
                },
                None => false,
            },
            _ => false,
        },
        other => {
            return Err(CollectionsError::Validation(format!(
                "unknown filter op '{other}'"
            )))
        }
    };
    Ok(matched)
}

pub async fn query_rows(
    store: &dyn Store,
    collection_slug: &str,
    query: RowQuery,
    hub_team_id: Option<&str>,
) -> CResult<RowQueryResult> {
    let collection = require_collection(store, collection_slug).await?;
    for f in &query.filters {
        if !collection.properties.iter().any(|p| p.name == f.property) {
            return Err(CollectionsError::Validation(format!(
                "filter references unknown property '{}'",
                f.property
            )));
        }
    }
    validate_filter_ops(&query.filters)?;
    let limit = query
        .limit
        .unwrap_or(DEFAULT_QUERY_LIMIT)
        .clamp(1, MAX_QUERY_LIMIT);
    let offset = query.offset.unwrap_or(0);
    let sort_by = query.sort_by.as_deref().unwrap_or("row_id");
    let special = matches!(sort_by, "row_id" | "title" | "updated_at" | "indexed_at");
    if !special && !collection.properties.iter().any(|p| p.name == sort_by) {
        return Err(CollectionsError::Validation(format!(
            "sort_by references unknown property '{sort_by}'"
        )));
    }
    let descending = match query.sort_dir.as_deref().unwrap_or("asc") {
        "asc" => false,
        "desc" => true,
        other => {
            return Err(CollectionsError::Validation(format!(
                "unknown sort_dir '{other}' (expected asc or desc)"
            )))
        }
    };
    let include_superseded = query.include_superseded.unwrap_or(false);
    let source = row_source(collection_slug);
    let total_stored = store.count_atoms_by_source(&source).await?;
    if total_stored > MAX_COLLECTION_ROWS {
        return Err(CollectionsError::Conflict(format!(
            "collection '{collection_slug}' has {total_stored} stored rows, above the {MAX_COLLECTION_ROWS} query cap"
        )));
    }
    let atoms = store
        .list_atoms_by_source(&source, MAX_COLLECTION_ROWS)
        .await?;
    let filtered: Vec<&KnowledgeAtom> = atoms
        .iter()
        .filter(|a| include_superseded || a.superseded_at.is_none())
        .filter(|a| row_visible(a, hub_team_id))
        .collect();
    let (total, rows) = if query.filters.is_empty() && special {
        let mut sorted = filtered;
        sorted.sort_by(|a, b| {
            let ord = match sort_by {
                "row_id" => a.source_id.cmp(&b.source_id),
                "title" => a.title.cmp(&b.title),
                "updated_at" => a.source_updated_at.cmp(&b.source_updated_at),
                _ => a.indexed_at.cmp(&b.indexed_at),
            };
            let ord = if descending { ord.reverse() } else { ord };
            ord.then_with(|| a.source_id.cmp(&b.source_id))
        });
        let total = sorted.len();
        let rows = sorted
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|a| row_from_atom(collection_slug, a))
            .collect();
        (total, rows)
    } else {
        let mut rows: Vec<Row> = filtered
            .into_iter()
            .map(|a| row_from_atom(collection_slug, a))
            .collect();
        for f in &query.filters {
            let mut kept = Vec::with_capacity(rows.len());
            for row in rows {
                if matches_filter(&row, f)? {
                    kept.push(row);
                }
            }
            rows = kept;
        }
        rows.sort_by(|a, b| {
            let ord = match sort_by {
                "row_id" => a.row_id.cmp(&b.row_id),
                "title" => a.title.cmp(&b.title),
                "updated_at" => a.updated_at.cmp(&b.updated_at),
                "indexed_at" => a.indexed_at.cmp(&b.indexed_at),
                prop => match (a.properties.get(prop), b.properties.get(prop)) {
                    (Some(x), Some(y)) => json_cmp(x, y).unwrap_or(Ordering::Equal),
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => Ordering::Equal,
                },
            };
            let ord = if descending { ord.reverse() } else { ord };
            ord.then_with(|| a.row_id.cmp(&b.row_id))
        });
        let total = rows.len();
        let rows = rows.into_iter().skip(offset).take(limit).collect();
        (total, rows)
    };
    Ok(RowQueryResult {
        collection: collection_slug.to_string(),
        total,
        limit,
        offset,
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(name: &str, kind: PropertyType) -> PropertyDef {
        PropertyDef {
            name: name.into(),
            kind,
            options: None,
            relation_collection: None,
        }
    }

    fn sample_collection() -> Collection {
        Collection {
            slug: "travel".into(),
            name: "Travel".into(),
            description: String::new(),
            properties: vec![
                def("city", PropertyType::Text),
                def("nights", PropertyType::Number),
                PropertyDef {
                    name: "status".into(),
                    kind: PropertyType::Select,
                    options: Some(vec!["Visited".into(), "Planned".into()]),
                    relation_collection: None,
                },
                PropertyDef {
                    name: "tags".into(),
                    kind: PropertyType::MultiSelect,
                    options: Some(vec!["food".into(), "history".into()]),
                    relation_collection: None,
                },
                def("visited_on", PropertyType::Date),
                def("link", PropertyType::Url),
                def("booked", PropertyType::Checkbox),
            ],
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn schema_validation_rejects_bad_slugs_and_duplicates() {
        let mut c = sample_collection();
        c.slug = "Travel Places".into();
        assert!(validate_collection(&c).is_err());

        let mut c = sample_collection();
        c.properties.push(def("CITY", PropertyType::Text));
        let err = validate_collection(&c).unwrap_err().to_string();
        assert!(err.contains("duplicate property"));

        let mut c = sample_collection();
        c.properties[1].options = Some(vec!["x".into()]);
        assert!(validate_collection(&c).is_err());

        let mut c = sample_collection();
        c.properties[0].kind = PropertyType::Relation;
        assert!(validate_collection(&c).is_err());
    }

    #[test]
    fn property_coercion_normalizes_each_type() {
        assert_eq!(
            coerce_property(&def("city", PropertyType::Text), &json!("Warsaw")).unwrap(),
            Some(json!("Warsaw"))
        );
        assert_eq!(
            coerce_property(&def("nights", PropertyType::Number), &json!("3")).unwrap(),
            Some(json!(3))
        );
        assert_eq!(
            coerce_property(&def("nights", PropertyType::Number), &json!(2.5)).unwrap(),
            Some(json!(2.5))
        );
        assert!(coerce_property(&def("nights", PropertyType::Number), &json!("abc")).is_err());

        let checkbox = def("booked", PropertyType::Checkbox);
        assert_eq!(
            coerce_property(&checkbox, &json!("yes")).unwrap(),
            Some(json!(true))
        );
        assert_eq!(
            coerce_property(&checkbox, &json!("0")).unwrap(),
            Some(json!(false))
        );
        assert!(coerce_property(&checkbox, &json!("maybe")).is_err());

        let date = def("visited_on", PropertyType::Date);
        assert_eq!(
            coerce_property(&date, &json!("2026-12-22")).unwrap(),
            Some(json!("2026-12-22"))
        );
        assert_eq!(
            coerce_property(&date, &json!("2026-12-22T10:00:00-07:00")).unwrap(),
            Some(json!("2026-12-22T17:00:00Z"))
        );
        assert!(coerce_property(&date, &json!("22/12/2026")).is_err());

        let url = def("link", PropertyType::Url);
        assert!(coerce_property(&url, &json!("https://example.com/a")).is_ok());
        assert!(coerce_property(&url, &json!("ftp://example.com")).is_err());

        let select = PropertyDef {
            name: "status".into(),
            kind: PropertyType::Select,
            options: Some(vec!["Visited".into(), "Planned".into()]),
            relation_collection: None,
        };
        assert_eq!(
            coerce_property(&select, &json!("Visited")).unwrap(),
            Some(json!("Visited"))
        );
        assert!(coerce_property(&select, &json!("Dropped")).is_err());

        let multi = PropertyDef {
            name: "tags".into(),
            kind: PropertyType::MultiSelect,
            options: Some(vec!["food".into(), "history".into()]),
            relation_collection: None,
        };
        assert_eq!(
            coerce_property(&multi, &json!("food")).unwrap(),
            Some(json!(["food"]))
        );
        assert!(coerce_property(&multi, &json!(["food", "food"])).is_err());

        let relation = PropertyDef {
            name: "parent".into(),
            kind: PropertyType::Relation,
            options: None,
            relation_collection: Some("travel".into()),
        };
        assert_eq!(
            coerce_property(&relation, &json!(["a", "a", "b"])).unwrap(),
            Some(json!(["a", "b"]))
        );
        assert_eq!(
            coerce_property(&def("city", PropertyType::Text), &Value::Null).unwrap(),
            None
        );
    }

    #[test]
    fn schema_serialization_uses_type_key() {
        let c = sample_collection();
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(v["properties"][0]["type"], "text");
        assert_eq!(v["properties"][2]["type"], "select");
        let back: Collection = serde_json::from_value(v).unwrap();
        assert_eq!(back, c);
    }
}
