//! Zero-LLM edge extraction (competitive-sweep U3, gbrain-style).
//!
//! Structured references already present in atom content become typed graph
//! edges at index time — no LLM in the write path:
//!
//! - `[[Wiki Link]]` → `ent:<atom>` -references-> `ent:<slug>`
//! - `@person` → `ent:<atom>` -references-> `ent:<slug>` + `instance_of class:person`
//! - frontmatter `related:` / `depends_on:` lists → same `references` edges
//!
//! Target stubs are `instance` entities with no `atom_id`; promoting the
//! backing atom later (`ent:{atom_id}`) uses a different id, so stubs never
//! collide with real entities. All writes are upserts — re-index is safe.

use super::slugify;
use crate::error::Result;
use crate::ontology::classify::CLASSIFIER_ACTOR;
use crate::ontology::document::{
    atom_document_title, atom_entity_id, is_code_atom, DOCUMENT_ID_PREFIX,
};
use crate::store::Store;
use crate::types::{KnowledgeAtom, OntologyEntity, OntologyLink, OntologyLinkType};
use std::collections::BTreeMap;
use std::collections::{HashMap, HashSet};

/// Actor prefix of every link the extractor writes. Cleanup may only remove
/// links carrying it.
const EXTRACT_ACTOR_PREFIX: &str = "extract:";

/// Cap on extracted references per atom — a degenerate file can't blow up the graph.
const MAX_REFS_PER_ATOM: usize = 64;

/// `@words` that are annotations, at-rules or doc tags rather than people.
const NOT_PEOPLE: &[&str] = &[
    "apply",
    "author",
    "autowired",
    "charset",
    "classmethod",
    "component",
    "dataclass",
    "deprecated",
    "entity",
    "example",
    "extend",
    "font-face",
    "forward",
    "import",
    "include",
    "inheritdoc",
    "injectable",
    "input",
    "keyframes",
    "layer",
    "link",
    "media",
    "mixin",
    "namespace",
    "output",
    "override",
    "page",
    "param",
    "property",
    "pytest",
    "return",
    "returns",
    "see",
    "since",
    "staticmethod",
    "supports",
    "tailwind",
    "test",
    "throws",
    "todo",
    "ts-expect-error",
    "ts-ignore",
    "type",
    "types",
    "use",
];

/// Frontmatter keys whose comma/`[list]` values are entity references.
const REF_KEYS: &[&str] = &["related", "depends_on", "references", "links"];

/// A single extracted mention before it touches the store.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Mention {
    /// Slugified target (`vector-db`); used for the stub entity id.
    slug: String,
    /// Display name as written (`Vector DB`).
    name: String,
    /// True for `@name` mentions — target gets `instance_of class:person`.
    is_person: bool,
}

/// `@types/node`, `@pytest.fixture`, `@Component(`, `@media`: code, not a person.
fn is_code_token(name: &str, after: &str) -> bool {
    let mut next = after.chars();
    match next.next() {
        Some('/' | '(') => true,
        Some('.') if next.next().is_some_and(char::is_alphanumeric) => true,
        _ => NOT_PEOPLE.contains(&name.to_ascii_lowercase().as_str()),
    }
}

/// Drop fenced blocks and inline code spans from prose before scanning it.
fn without_code_spans(content: &str) -> String {
    let mut tilde_fenced = false;
    let mut unfenced = String::with_capacity(content.len());
    for line in content.split_inclusive('\n') {
        if line.trim_start().starts_with("~~~") {
            tilde_fenced = !tilde_fenced;
        } else if !tilde_fenced {
            unfenced.push_str(line);
        }
    }
    let bytes = unfenced.as_bytes();
    let run = |from: usize| bytes[from..].iter().take_while(|b| **b == b'`').count();
    let mut out = String::with_capacity(unfenced.len());
    let (mut copied, mut at) = (0, 0);
    while at < bytes.len() {
        if bytes[at] != b'`' {
            at += 1;
            continue;
        }
        let open = run(at);
        let mut close = at + open;
        while close < bytes.len() {
            let len = run(close);
            if len == open {
                break;
            }
            close += len.max(1);
        }
        if close < bytes.len() {
            out.push_str(&unfenced[copied..at]);
            out.push(' ');
            copied = close + open;
            at = copied;
        } else {
            at += open;
        }
    }
    out.push_str(&unfenced[copied..]);
    out
}

/// Scan atom content for `[[...]]`, `@name`, and frontmatter ref keys.
/// Deduped by slug (first surface form wins); deterministic order.
pub fn extract_references(content: &str) -> Vec<(String, String, bool)> {
    let mut mentions: BTreeMap<String, Mention> = BTreeMap::new();
    let mut add = |m: Mention| {
        mentions.entry(m.slug.clone()).or_insert(m);
    };

    for (i, ch) in content.char_indices() {
        if ch == '[' && content[i + 1..].starts_with('[') {
            if let Some(end) = content[i + 2..].find("]]") {
                let raw = content[i + 2..i + 2 + end]
                    .split('|') // [[target|alias]]
                    .next()
                    .unwrap_or("")
                    .split('#') // [[target#section]]
                    .next()
                    .unwrap_or("")
                    .trim();
                if !raw.is_empty() {
                    let slug = slugify(raw);
                    if !slug.is_empty() {
                        add(Mention {
                            slug,
                            name: raw.to_string(),
                            is_person: false,
                        });
                    }
                }
            }
        } else if ch == '@' {
            // @mention — word chars only, must not follow an alphanumeric
            // (email-ish `foo@bar` is not a mention).
            let prev_word = i > 0
                && content[..i]
                    .chars()
                    .last()
                    .is_some_and(|c| c.is_alphanumeric());
            if prev_word {
                continue;
            }
            let tail = &content[i + 1..];
            let name: String = tail
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            if name.len() >= 2 && !is_code_token(&name, &tail[name.len()..]) {
                let slug = slugify(&name);
                if !slug.is_empty() {
                    add(Mention {
                        slug,
                        name,
                        is_person: true,
                    });
                }
            }
        }
    }

    // Frontmatter `related:`/`depends_on:`/`references:`/`links:` — value is a
    // comma or `[a, b]` list of names.
    if let Some(rest) = content.trim_start_matches('\u{feff}').strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---") {
            for line in rest[..end].lines() {
                if let Some((k, v)) = line.split_once(':') {
                    let key = k.trim().to_ascii_lowercase();
                    if REF_KEYS.contains(&key.as_str()) {
                        for item in v
                            .trim()
                            .trim_start_matches('[')
                            .trim_end_matches(']')
                            .split(',')
                        {
                            let name = item.trim().trim_matches('"').trim_matches('\'');
                            let slug = slugify(name);
                            if !slug.is_empty() {
                                add(Mention {
                                    slug,
                                    name: name.to_string(),
                                    is_person: false,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    mentions
        .into_values()
        .take(MAX_REFS_PER_ATOM)
        .map(|m| (m.slug, m.name, m.is_person))
        .collect()
}

/// Read a comma/`[list]` frontmatter value stored as `fm_<key>` metadata
/// (ingest strips the `---` block from `content`, so structural decls are
/// carried on the atom instead).
fn metadata_list(atom: &KnowledgeAtom, key: &str) -> Vec<String> {
    atom.metadata
        .get(&format!("fm_{key}"))
        .map(|v| {
            v.trim()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .split(',')
                .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Frontmatter `supersedes:` values (bi-temporal-lite U4) — raw strings as
/// written (atom ids, `[[names]]`, or source_id slugs); resolution happens
/// against the store in `pipeline`. Reads `fm_supersedes` metadata first
/// (markdown ingest path), falls back to scanning an embedded `---` block
/// for sources that keep frontmatter inside `content`.
pub fn extract_supersedes(atom: &KnowledgeAtom) -> Vec<String> {
    let mut out = metadata_list(atom, "supersedes");
    let content = &atom.content;
    if let Some(rest) = content.trim_start_matches('\u{feff}').strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---") {
            for line in rest[..end].lines() {
                if let Some((k, v)) = line.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("supersedes") {
                        for item in v
                            .trim()
                            .trim_start_matches('[')
                            .trim_end_matches(']')
                            .split(',')
                        {
                            let name = item
                                .trim()
                                .trim_matches('"')
                                .trim_matches('\'')
                                .trim_start_matches("[[")
                                .trim_end_matches("]]")
                                .trim();
                            if !name.is_empty() {
                                out.push(name.to_string());
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// Resolve `supersedes:` declarations to atom ids: exact id, then
/// `source_id` under the atom's own source, then slugified `source_id`.
/// Self-references dropped; result sorted+deduped. Unresolvable names are
/// skipped (caller logs count).
pub async fn resolve_supersede_targets(
    store: &dyn Store,
    atom: &KnowledgeAtom,
    source_name: &str,
) -> Result<Vec<String>> {
    let mut ids = Vec::new();
    for raw in extract_supersedes(atom) {
        if let Some(a) = store.get(&raw).await? {
            ids.push(a.id);
            continue;
        }
        let slug = slugify(&raw);
        for cand in [raw.as_str(), slug.as_str()] {
            if let Some(a) = store.get_by_source_id(source_name, cand).await? {
                ids.push(a.id);
                break;
            }
        }
    }
    ids.retain(|id| id != &atom.id);
    ids.sort();
    ids.dedup();
    Ok(ids)
}

/// `(target, by)` supersede marks declared by the atoms about to replace
/// `source_name`, resolved as [`resolve_supersede_targets`] would resolve them
/// once the swap has happened.
pub async fn resolve_replacement_supersedes(
    store: &dyn Store,
    atoms: &[KnowledgeAtom],
    source_name: &str,
) -> Result<Vec<(String, String)>> {
    let ids: HashSet<&str> = atoms.iter().map(|a| a.id.as_str()).collect();
    let mut by_source_id: HashMap<&str, &str> = HashMap::new();
    for atom in atoms {
        by_source_id.entry(&atom.source_id).or_insert(&atom.id);
    }
    let mut marks = Vec::new();
    for atom in atoms {
        let mut targets = Vec::new();
        for raw in extract_supersedes(atom) {
            if ids.contains(raw.as_str()) {
                targets.push(raw);
                continue;
            }
            // A row of this source that is not coming back cannot be a target.
            if let Some(a) = store.get(&raw).await? {
                if a.source != source_name {
                    targets.push(a.id);
                    continue;
                }
            }
            let slug = slugify(&raw);
            let found = by_source_id
                .get(raw.as_str())
                .or_else(|| by_source_id.get(slug.as_str()));
            if let Some(id) = found {
                targets.push(id.to_string());
            }
        }
        targets.retain(|id| id != &atom.id);
        targets.sort();
        targets.dedup();
        marks.extend(targets.into_iter().map(|t| (t, atom.id.clone())));
    }
    Ok(marks)
}

/// Collect an atom's wiki-link, mention, and frontmatter targets in the order
/// existing extraction used.
fn atom_mentions(atom: &KnowledgeAtom) -> Vec<(String, String, bool)> {
    let mut mentions = if is_code_atom(atom) {
        Vec::new()
    } else {
        extract_references(&without_code_spans(&atom.content))
    };
    // Frontmatter rels survive ingest as fm_<key> metadata (the `---` block
    // is stripped from `content`) — merge them, deduped by slug.
    for key in REF_KEYS {
        for name in metadata_list(atom, key) {
            let slug = slugify(&name);
            if !slug.is_empty() && !mentions.iter().any(|m| m.0 == slug) {
                mentions.push((slug, name, false));
            }
        }
    }
    mentions
}

/// Candidate graph rows for one source run, deduplicated by entity and link id.
#[derive(Default)]
struct ExtractedGraph {
    entities: Vec<OntologyEntity>,
    links: Vec<OntologyLink>,
    entity_ids: HashSet<String>,
    link_ids: HashSet<String>,
}

impl ExtractedGraph {
    fn push_entity(&mut self, entity: OntologyEntity) {
        if self.entity_ids.insert(entity.id.clone()) {
            self.entities.push(entity);
        }
    }

    fn push_link(&mut self, link: OntologyLink) {
        if self.link_ids.insert(link.id.clone()) {
            self.links.push(link);
        }
    }
}

/// Plan the extracted graph for a source run in memory. Existing rows are not
/// read; the batch insert skips ids that exist in the store.
fn plan_extracted_graph(
    atoms: &[&KnowledgeAtom],
    anchors: &HashMap<String, &KnowledgeAtom>,
    actor: &str,
) -> ExtractedGraph {
    let mut graph = ExtractedGraph::default();
    let actor = format!("{EXTRACT_ACTOR_PREFIX}{actor}");
    for &atom in atoms {
        let mentions = atom_mentions(atom);
        if mentions.is_empty() {
            continue;
        }
        let from_id = atom_entity_id(atom);
        let anchor = anchors.get(&from_id).copied().unwrap_or(atom);
        graph.push_entity(OntologyEntity {
            id: from_id.clone(),
            kind: "instance".into(),
            name: atom_document_title(anchor),
            atom_id: Some(anchor.id.clone()),
            attributes: serde_json::json!({"auto": "extract"}),
        });

        for (slug, name, is_person) in mentions {
            if slug.is_empty() {
                continue;
            }
            let to_id = format!("ent:{slug}");
            if to_id == from_id {
                continue; // self-reference
            }
            graph.push_entity(OntologyEntity {
                id: to_id.clone(),
                kind: "instance".into(),
                name,
                atom_id: None,
                attributes: serde_json::json!({"auto": "extract"}),
            });
            graph.push_link(OntologyLink {
                id: format!("link:{from_id}:references:{to_id}"),
                from_id: from_id.clone(),
                to_id: to_id.clone(),
                rel: OntologyLinkType::References,
                confidence: 0.9,
                status: "approved".into(),
                actor: actor.clone(),
            });

            if is_person {
                graph.push_link(OntologyLink {
                    id: format!("link:{to_id}:instance_of:{}", super::CLASS_PERSON),
                    from_id: to_id.clone(),
                    to_id: super::CLASS_PERSON.into(),
                    rel: OntologyLinkType::InstanceOf,
                    confidence: 0.7,
                    status: "approved".into(),
                    actor: actor.clone(),
                });
            }
        }
    }
    graph
}

/// Materialize extracted references for all active atoms in one store call,
/// from each atom's document instance (`anchors` maps document ids to first
/// chunks). Returns total inserted entities and links.
pub async fn apply_extracted_graph(
    store: &dyn Store,
    atoms: &[&KnowledgeAtom],
    anchors: &HashMap<String, &KnowledgeAtom>,
    actor: &str,
) -> Result<(usize, usize)> {
    let graph = plan_extracted_graph(atoms, anchors, actor);
    if graph.entities.is_empty() && graph.links.is_empty() {
        return Ok((0, 0));
    }
    store
        .apply_ontology_graph_if_absent(&graph.entities, &graph.links)
        .await
}

/// Materialize extracted references for one atom as entities + `references`
/// links, from the instance of the atom's document (`anchor` is its first
/// chunk). Code files are not scanned: `@name` and `[[x]]` there are syntax.
/// Existing rows are never overwritten. Returns total inserted entities/links.
pub async fn apply_extracted_edges(
    store: &dyn Store,
    atom: &KnowledgeAtom,
    anchor: &KnowledgeAtom,
    actor: &str,
) -> Result<(usize, usize)> {
    let anchors = HashMap::from([(atom_entity_id(atom), anchor)]);
    apply_extracted_graph(store, &[atom], &anchors, actor).await
}

pub(super) fn extracted(entity: &OntologyEntity) -> bool {
    entity.attributes.get("auto").and_then(|v| v.as_str()) == Some("extract")
}

/// Point each document's instance at its current first chunk, writing only
/// moved or renamed rows in one batch. Removing a chunk nulls `atom_id` through
/// the foreign key.
pub async fn repoint_instances(store: &dyn Store, anchors: &[&KnowledgeAtom]) -> Result<()> {
    if anchors.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = anchors
        .iter()
        .map(|anchor| atom_entity_id(anchor))
        .collect();
    let existing = store.get_ontology_entities(&ids).await?;
    let mut updates = Vec::new();
    let mut seen = HashSet::new();
    for &anchor in anchors {
        let id = atom_entity_id(anchor);
        if !seen.insert(id.clone()) {
            continue;
        }
        let Some(entity) = existing.get(&id) else {
            continue;
        };
        // An incremental poll keeps the old atoms, so compare rather than probe.
        let moved = entity.atom_id.as_deref() != Some(anchor.id.as_str());
        // An approved name stays; an extractor name follows the document.
        let title = atom_document_title(anchor);
        let renamed = extracted(entity) && entity.name != title;
        if moved || renamed {
            let mut update = entity.clone();
            update.atom_id = Some(anchor.id.clone());
            if renamed {
                update.name = title;
            }
            updates.push(update);
        }
    }
    if !updates.is_empty() {
        store.upsert_ontology_entities(&updates).await?;
    }
    Ok(())
}

/// Entity ids that cleanup must keep: anything linked to, the source of a link
/// written by anyone but the extractor (or the classifier, for a document's own
/// class), and anything a pending proposal depends on.
async fn held_ids(store: &dyn Store) -> Result<std::collections::HashSet<String>> {
    let mut held = std::collections::HashSet::new();
    for l in store.list_ontology_links(None).await? {
        let classification = l.actor == CLASSIFIER_ACTOR
            && l.rel == OntologyLinkType::InstanceOf
            && l.from_id.starts_with(DOCUMENT_ID_PREFIX);
        let own = l.actor.starts_with(EXTRACT_ACTOR_PREFIX) || classification;
        if !own {
            held.insert(l.from_id);
        }
        held.insert(l.to_id);
    }
    for p in store
        .list_ontology_proposals(Some(super::PROPOSAL_PENDING), 100_000)
        .await?
    {
        let field = |key: &str| p.payload.get(key).and_then(|v| v.as_str());
        held.extend(
            ["from_id", "to_id"]
                .into_iter()
                .filter_map(field)
                .map(str::to_string),
        );
        held.extend(
            ["from_atom_id", "to_atom_id"]
                .into_iter()
                .filter_map(field)
                .map(|id| format!("ent:{id}")),
        );
    }
    Ok(held)
}

/// Delete the per-chunk `ent:<atom_id>` instances earlier extraction created,
/// when nothing but the extractor's own outgoing links touch them.
pub async fn drop_chunk_instances(store: &dyn Store, atoms: &[&KnowledgeAtom]) -> Result<usize> {
    let mut seen = HashSet::new();
    let ids: Vec<String> = atoms
        .iter()
        .map(|atom| format!("ent:{}", atom.id))
        .filter(|id| seen.insert(id.clone()))
        .collect();
    let existing = store.get_ontology_entities(&ids).await?;
    let found: Vec<String> = ids
        .into_iter()
        .filter(|id| existing.get(id).is_some_and(extracted))
        .collect();
    if found.is_empty() {
        return Ok(0);
    }
    let held = held_ids(store).await?;
    let mut removed = 0;
    for id in found {
        if !held.contains(&id) {
            store.delete_ontology_entity(&id).await?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// Delete automatic entities that have no source document and that nothing
/// else holds: Person stubs earlier extraction created from code, and
/// classified instances whose document was deleted or renamed. A removed
/// document's marker goes too, so it is proposed again if it returns.
pub async fn prune_orphan_stubs(store: &dyn Store) -> Result<usize> {
    let held = held_ids(store).await?;
    let mut removed = 0;
    for e in store
        .list_ontology_entities_by_kind("instance", 100_000)
        .await?
    {
        let document = e.id.starts_with(DOCUMENT_ID_PREFIX);
        let classified =
            document && e.attributes.get("auto").and_then(|v| v.as_str()) == Some("classify");
        if e.atom_id.is_none() && (extracted(&e) || classified) && !held.contains(&e.id) {
            store.delete_ontology_entity(&e.id).await?;
            if document {
                store.delete_ontology_marker(&e.id).await?;
            }
            removed += 1;
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wiki_links_extract_deduped() {
        let refs =
            extract_references("See [[Vector Search]] and [[vector-search|the same thing]].");
        assert_eq!(
            refs,
            vec![("vector-search".into(), "Vector Search".into(), false)]
        );
    }

    #[test]
    fn mentions_skip_email_like() {
        let refs = extract_references("ping @alice or mail bob@example.com");
        assert_eq!(refs, vec![("alice".into(), "alice".into(), true)]);
    }

    #[test]
    fn frontmatter_related_extracted() {
        let content = "---\ntitle: X\nrelated: [Device Auth, Lumen Api]\ndepends_on: Embed Pipeline\n---\nbody";
        let refs = extract_references(content);
        let slugs: Vec<_> = refs.iter().map(|r| r.0.as_str()).collect();
        assert!(slugs.contains(&"device-auth"));
        assert!(slugs.contains(&"lumen-api"));
        assert!(slugs.contains(&"embed-pipeline"));
    }

    #[test]
    fn supersedes_frontmatter_variants() {
        // Embedded frontmatter (raw-content fallback path).
        let mut atom = crate::types::KnowledgeAtom {
            content: "---\nsupersedes: abc123\n---\nbody".into(),
            ..Default::default()
        };
        assert_eq!(extract_supersedes(&atom), vec!["abc123"]);
        atom.content = "---\nsupersedes: [old-note, [[Deploy Runbook]]]\n---\nx".into();
        assert_eq!(
            extract_supersedes(&atom),
            vec!["old-note", "Deploy Runbook"]
        );
        atom.content = "no frontmatter".into();
        assert!(extract_supersedes(&atom).is_empty());
        // Metadata path (what markdown ingest actually produces).
        atom.metadata
            .insert("fm_supersedes".into(), "[a1, b2]".into());
        assert_eq!(extract_supersedes(&atom), vec!["a1", "b2"]);
    }

    #[test]
    fn code_tokens_are_not_people() {
        for code in [
            "@Override public String toString()",
            "@pytest.fixture def db():",
            "@Component({ selector: 'x' })",
            "import t from '@types/node';",
            "@media (max-width: 600px) {}",
            "* @param name the name",
        ] {
            assert!(extract_references(code).is_empty(), "{code}");
        }
        assert_eq!(extract_references("thanks @alice.")[0].0, "alice");
    }

    #[test]
    fn code_spans_are_removed_from_prose() {
        let prose =
            "ask @bob\n```java\n@Entity class A {}\n```\nrun `@carol` and ``` [[bin]] ``` now";
        let refs = extract_references(&without_code_spans(prose));
        assert_eq!(refs, vec![("bob".into(), "bob".into(), true)]);
        assert_eq!(without_code_spans("a ` lone tick"), "a ` lone tick");
        assert_eq!(without_code_spans("x\n~~~\n@d\n~~~\ny"), "x\ny");
    }

    #[test]
    fn section_anchor_and_alias_stripped() {
        let refs = extract_references("[[Deploy Runbook#Rollback|rollback]]");
        assert_eq!(refs[0].0, "deploy-runbook");
    }

    #[test]
    fn planner_deduplicates_entities_and_links_by_first_occurrence() {
        let atom = |id: &str, content: &str| KnowledgeAtom {
            id: id.into(),
            source: "notes".into(),
            source_id: format!("{id}.md"),
            content: content.into(),
            metadata: HashMap::from([("doc_title".into(), format!("Doc {id}"))]),
            ..Default::default()
        };
        let first = atom("a1", "[[Vector DB]] [[vector-db|alias]] @Alice @alice");
        let second = atom("b2", "[[Vector DB]] @Alice");
        let anchors = HashMap::from([
            (atom_entity_id(&first), &first),
            (atom_entity_id(&second), &second),
        ]);
        let graph = plan_extracted_graph(&[&first, &second], &anchors, "notes");
        let entity_ids: HashSet<&str> = graph.entities.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(graph.entities.len(), entity_ids.len());
        let link_ids: HashSet<&str> = graph.links.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(graph.links.len(), link_ids.len());
        assert_eq!(
            graph.entities.len(),
            4,
            "two document entities, one stub, one person"
        );
        let vector = graph
            .entities
            .iter()
            .find(|e| e.id == "ent:vector-db")
            .unwrap();
        assert_eq!(vector.name, "Vector DB");
        assert_eq!(
            graph
                .links
                .iter()
                .filter(|l| l.id == "link:ent:alice:instance_of:class:person")
                .count(),
            1
        );
    }
}
