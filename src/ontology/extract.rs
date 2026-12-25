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

use crate::error::Result;
use crate::ontology::document::{
    atom_document_title, document_entity_id, document_path, is_code_atom,
};
use crate::store::Store;
use crate::types::{KnowledgeAtom, OntologyEntity, OntologyLink, OntologyLinkType};
use std::collections::BTreeMap;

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

/// Materialize extracted references for one atom as entities + `references`
/// links, from the instance of the atom's document (`anchor` is its first
/// chunk). Code files are not scanned: `@name` and `[[x]]` there are syntax.
/// Returns (entities_created, links_upserted).
pub async fn apply_extracted_edges(
    store: &dyn Store,
    atom: &KnowledgeAtom,
    anchor: &KnowledgeAtom,
    actor: &str,
) -> Result<(usize, usize)> {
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
    if mentions.is_empty() {
        return Ok((0, 0));
    }

    let from_id = document_entity_id(&atom.source, &document_path(atom));
    if store.get_ontology_entity(&from_id).await?.is_none() {
        store
            .upsert_ontology_entity(&OntologyEntity {
                id: from_id.clone(),
                kind: "instance".into(),
                name: atom_document_title(anchor),
                atom_id: Some(anchor.id.clone()),
                attributes: serde_json::json!({"auto": "extract"}),
            })
            .await?;
    }

    let mut entities = 0usize;
    let mut links = 0usize;
    for (slug, name, is_person) in mentions {
        if slug.is_empty() {
            continue;
        }
        let to_id = format!("ent:{slug}");
        if to_id == from_id {
            continue; // self-reference
        }
        if store.get_ontology_entity(&to_id).await?.is_none() {
            store
                .upsert_ontology_entity(&OntologyEntity {
                    id: to_id.clone(),
                    kind: "instance".into(),
                    name: name.clone(),
                    atom_id: None,
                    attributes: serde_json::json!({"auto": "extract"}),
                })
                .await?;
            entities += 1;
        }
        store
            .upsert_ontology_link(&OntologyLink {
                id: format!("link:{from_id}:references:{to_id}"),
                from_id: from_id.clone(),
                to_id: to_id.clone(),
                rel: OntologyLinkType::References,
                confidence: 0.9,
                status: "approved".into(),
                actor: actor.to_string(),
            })
            .await?;
        links += 1;

        if is_person {
            store
                .upsert_ontology_link(&OntologyLink {
                    id: format!("link:{to_id}:instance_of:{}", super::CLASS_PERSON),
                    from_id: to_id.clone(),
                    to_id: super::CLASS_PERSON.into(),
                    rel: OntologyLinkType::InstanceOf,
                    confidence: 0.7,
                    status: "approved".into(),
                    actor: actor.to_string(),
                })
                .await?;
        }
    }
    Ok((entities, links))
}

pub(super) fn extracted(entity: &OntologyEntity) -> bool {
    entity.attributes.get("auto").and_then(|v| v.as_str()) == Some("extract")
}

/// Point a document's instance at its current first chunk. A full sync deletes
/// atoms first, which nulls `atom_id` through the foreign key.
pub async fn repoint_instance(store: &dyn Store, anchor: &KnowledgeAtom) -> Result<()> {
    let id = document_entity_id(&anchor.source, &document_path(anchor));
    let Some(mut entity) = store.get_ontology_entity(&id).await? else {
        return Ok(());
    };
    let dangling = match &entity.atom_id {
        Some(atom_id) => store.get(atom_id).await?.is_none(),
        None => true,
    };
    // An approved name stays; an extractor name follows the document.
    let title = atom_document_title(anchor);
    let renamed = extracted(&entity) && entity.name != title;
    if dangling || renamed {
        entity.atom_id = Some(anchor.id.clone());
        if renamed {
            entity.name = title;
        }
        store.upsert_ontology_entity(&entity).await?;
    }
    Ok(())
}

/// Delete the per-chunk `ent:<atom_id>` instances earlier extraction created,
/// when nothing but the extractor's own outgoing links touch them.
pub async fn drop_chunk_instances(store: &dyn Store, atoms: &[KnowledgeAtom]) -> Result<usize> {
    let mut found = Vec::new();
    for atom in atoms {
        let id = format!("ent:{}", atom.id);
        if store
            .get_ontology_entity(&id)
            .await?
            .is_some_and(|e| extracted(&e))
        {
            found.push(id);
        }
    }
    if found.is_empty() {
        return Ok(0);
    }
    let links = store.list_ontology_links(None).await?;
    let mut held = std::collections::HashSet::new();
    for l in &links {
        held.insert(l.to_id.as_str());
        if l.rel != OntologyLinkType::References {
            held.insert(l.from_id.as_str());
        }
    }
    let pending = pending_endpoints(store).await?;
    let mut removed = 0;
    for id in found {
        if !held.contains(id.as_str()) && !pending.contains(&id) {
            store.delete_ontology_entity(&id).await?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// Entity ids a pending proposal depends on.
async fn pending_endpoints(store: &dyn Store) -> Result<std::collections::HashSet<String>> {
    let mut ids = std::collections::HashSet::new();
    for p in store
        .list_ontology_proposals(Some(super::PROPOSAL_PENDING), 100_000)
        .await?
    {
        for key in ["from_id", "to_id"] {
            if let Some(id) = p.payload.get(key).and_then(|v| v.as_str()) {
                ids.insert(id.to_string());
            }
        }
        for key in ["from_atom_id", "to_atom_id"] {
            if let Some(id) = p.payload.get(key).and_then(|v| v.as_str()) {
                ids.insert(format!("ent:{id}"));
            }
        }
    }
    Ok(ids)
}

/// Delete extractor entities that have no source document and that nothing
/// references, such as the Person stubs earlier extraction created from code.
/// An entity with a link of any other shape, or a pending proposal, is kept.
pub async fn prune_orphan_stubs(store: &dyn Store) -> Result<usize> {
    let links = store.list_ontology_links(None).await?;
    let mut held = std::collections::HashSet::new();
    for l in &links {
        held.insert(l.to_id.as_str());
        let own = l.rel == OntologyLinkType::References
            || (l.rel == OntologyLinkType::InstanceOf
                && l.to_id == super::CLASS_PERSON
                && l.confidence < 1.0);
        if !own {
            held.insert(l.from_id.as_str());
        }
    }
    let pending = pending_endpoints(store).await?;
    let mut removed = 0;
    for e in store
        .list_ontology_entities_by_kind("instance", 100_000)
        .await?
    {
        if e.atom_id.is_none()
            && extracted(&e)
            && !held.contains(e.id.as_str())
            && !pending.contains(&e.id)
        {
            store.delete_ontology_entity(&e.id).await?;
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
}
