//! Classification at index time: proposals only, one instance per document,
//! no Person entities from code.

use kurultai::connectors::github::GitHubConnector;
use kurultai::connectors::markdown::MarkdownConnector;
use kurultai::connectors::Connector;
use kurultai::embed::{Embedder, NullEmbedder};
use kurultai::hashutil::sha256_hex;
use kurultai::ontology::classify::{candidates, propose_classes, ClassPicker};
use kurultai::ontology::document::{atom_document_title, document_entity_id};
use kurultai::ontology::{drop_chunk_instances, repoint_instances};
use kurultai::pipeline::IndexPipeline;
use kurultai::store::{SqliteVecStore, Store};
use kurultai::types::{
    KnowledgeAtom, OntologyConfig, OntologyEntity, OntologyLink, OntologyLinkType,
    OntologyProposal, SourceConfig, SourceKind,
};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct Fixture {
    dir: tempfile::TempDir,
    store: Arc<dyn Store>,
}

impl Fixture {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        let store: Arc<dyn Store> =
            Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
        let fixture = Self { dir, store };
        for (path, body) in files {
            fixture.write(path, body);
        }
        fixture
    }

    fn write(&self, path: &str, body: &str) {
        let path = self.dir.path().join("src").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    /// Removes a document, leaving an untagged one behind: a full index
    /// refuses to empty a source, and quarantined atoms get no proposals.
    fn remove(&self, path: &str) {
        std::fs::remove_file(self.dir.path().join("src").join(path)).unwrap();
        self.write("keeper.md", "untagged placeholder");
    }

    async fn index_with(
        &self,
        config: OntologyConfig,
        picker: Option<Arc<dyn ClassPicker>>,
        kind: SourceKind,
    ) {
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let mut pipeline = IndexPipeline::new(Arc::clone(&self.store), embedder);
        pipeline.with_classification(config, picker);
        let root = self.dir.path().join("src");
        let (mut connector, name): (Box<dyn Connector>, &str) = match kind {
            SourceKind::GitHub => (Box::new(GitHubConnector::new()), "repos"),
            _ => (Box::new(MarkdownConnector::new()), "notes"),
        };
        connector.init(&source(name, kind, &root)).await.unwrap();
        pipeline
            .index_connector(name, connector.as_ref(), true)
            .await
            .unwrap();
    }

    async fn index(&self) {
        self.index_with(OntologyConfig::default(), None, SourceKind::Markdown)
            .await;
    }

    async fn index_incremental(&self) {
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let mut pipeline = IndexPipeline::new(Arc::clone(&self.store), embedder);
        pipeline.with_classification(OntologyConfig::default(), None);
        let root = self.dir.path().join("src");
        let mut connector = MarkdownConnector::new();
        connector
            .init(&source("notes", SourceKind::Markdown, &root))
            .await
            .unwrap();
        pipeline
            .index_connector("notes", &connector, false)
            .await
            .unwrap();
    }

    async fn fresh_markdown_atoms(&self) -> Vec<KnowledgeAtom> {
        let mut connector = MarkdownConnector::new();
        let root = self.dir.path().join("src");
        connector
            .init(&source("notes", SourceKind::Markdown, &root))
            .await
            .unwrap();
        connector.poll().await.unwrap()
    }

    async fn rows(&self, source: &str) -> Vec<KnowledgeAtom> {
        let mut atoms = Vec::new();
        for row in self.store.source_rows(source).await.unwrap() {
            if let Some(atom) = self.store.get(&row.id).await.unwrap() {
                atoms.push(atom);
            }
        }
        atoms
    }

    async fn proposals(&self, status: Option<&str>) -> Vec<OntologyProposal> {
        self.store
            .list_ontology_proposals(status, 1000)
            .await
            .unwrap()
    }

    async fn instances(&self) -> Vec<OntologyEntity> {
        self.store
            .list_ontology_entities_by_kind("instance", 1000)
            .await
            .unwrap()
    }

    async fn decide(&self, id: &str, action: &str) {
        kurultai::ontology::decide_proposal(self.store.as_ref(), id, action == "approved", "owner")
            .await
            .unwrap();
    }
}

fn source(name: &str, kind: SourceKind, root: &Path) -> SourceConfig {
    SourceConfig {
        name: name.into(),
        kind,
        enabled: true,
        poll_interval_secs: 60,
        extra: HashMap::from([("root_path".into(), root.to_string_lossy().into_owned())]),
    }
}

fn note(title: &str, body: &str) -> String {
    format!("---\ntags: [ops]\n---\n# {title}\n\n{body} This note has enough operational detail about the service, its owner, and how to run it safely to pass the quality gate.\n")
}

fn multi_section_note(verify: &str) -> String {
    format!(
        "{}\n## Rollback\n\nRestore the previous image and verify health.\n\n## Verify\n\n{verify}\n",
        note("Deploy Runbook", "Ship it.")
    )
}

fn first_chunk(rows: &[KnowledgeAtom]) -> KnowledgeAtom {
    rows.iter()
        .find(|row| row.metadata.get("chunk_index").map(String::as_str) == Some("0"))
        .expect("document has a first chunk")
        .clone()
}

fn payload_str<'a>(p: &'a OntologyProposal, key: &str) -> &'a str {
    p.payload.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

#[tokio::test]
async fn indexing_queues_one_named_proposal_per_document_and_writes_no_class_link() {
    let body = format!(
        "{}\n## Rollback\n\nRestore the previous image and verify health.\n\n## Verify\n\nCheck the dashboard for errors after rollback.\n",
        note("Deploy Runbook", "Ship it.")
    );
    let f = Fixture::new(&[
        ("runbooks/deploy.md", &body),
        (
            "decisions/store.md",
            &note("Use SQLite", "Chosen over Postgres."),
        ),
    ]);
    f.index().await;

    let pending = f.proposals(Some("pending")).await;
    let mut named: Vec<(&str, &str)> = pending
        .iter()
        .map(|p| (payload_str(p, "name"), payload_str(p, "class_id")))
        .collect();
    named.sort();
    assert_eq!(
        named,
        [
            ("Deploy Runbook", "class:system"),
            ("Use SQLite", "class:decision")
        ]
    );
    assert!(
        f.instances().await.is_empty(),
        "nothing is written directly"
    );

    f.index().await;
    assert_eq!(f.proposals(None).await.len(), 2, "re-index adds nothing");

    f.decide(&pending[0].id, "approved").await;
    f.decide(&pending[1].id, "rejected").await;
    f.write("decisions/store.md", &note("Use SQLite", "Edited text."));
    f.write("runbooks/deploy.md", &note("Deploy Runbook", "Edited too."));
    f.index().await;
    assert_eq!(
        f.proposals(None).await.len(),
        2,
        "rejected and approved stay decided after an edit"
    );
    let instance = f.instances().await.remove(0);
    let atom_id = instance.atom_id.expect("full sync keeps the source link");
    assert!(f.store.get(&atom_id).await.unwrap().is_some());
}

#[tokio::test]
async fn incremental_later_chunk_edit_keeps_full_document_candidate() {
    let f = Fixture::new(&[(
        "runbooks/deploy.md",
        &multi_section_note("Check the dashboard and service logs for errors after rollback."),
    )]);
    f.index().await;
    let pending = f.proposals(Some("pending")).await;
    assert_eq!(pending.len(), 1);
    f.decide(&pending[0].id, "approved").await;
    f.store
        .delete_ontology_marker(&document_entity_id("notes", "runbooks/deploy.md"))
        .await
        .unwrap();
    let before = f.rows("notes").await;
    assert!(before.len() > 1);
    let chunk0 = first_chunk(&before);

    f.write(
        "runbooks/deploy.md",
        &multi_section_note(
            "Check the dashboard and service logs for errors after rollback. Also inspect logs.",
        ),
    );
    f.index_incremental().await;

    let fresh = f.fresh_markdown_atoms().await;
    let refs: Vec<&KnowledgeAtom> = fresh.iter().collect();
    assert_eq!(candidates(&refs).len(), 1);
    let mut ordered = fresh;
    ordered.sort_by_key(|a| {
        a.metadata
            .get("chunk_index")
            .and_then(|v| v.parse::<u32>().ok())
    });
    let hashes: String = ordered.iter().map(|a| sha256_hex(&a.content)).collect();
    let expected_hash = sha256_hex(&hashes);
    let id = document_entity_id("notes", "runbooks/deploy.md");
    let mut markers = f.store.ontology_markers().await.unwrap();
    let marker = markers.remove(&id).expect("document marker");
    assert_eq!(marker.atom_id, chunk0.id);
    assert_eq!(marker.content_hash, expected_hash);
}

#[tokio::test]
async fn incremental_later_chunk_link_anchors_new_instance_to_first_chunk() {
    let f = Fixture::new(&[(
        "runbooks/deploy.md",
        &multi_section_note("Check the dashboard and service logs for errors after rollback."),
    )]);
    f.index().await;
    let id = document_entity_id("notes", "runbooks/deploy.md");
    assert!(f.store.get_ontology_entity(&id).await.unwrap().is_none());
    let chunk0 = first_chunk(&f.rows("notes").await);

    f.write(
        "runbooks/deploy.md",
        &multi_section_note(
            "Check [[Runbook Link]] and the dashboard and service logs for errors after rollback.",
        ),
    );
    f.index_incremental().await;

    let entity = f
        .store
        .get_ontology_entity(&id)
        .await
        .unwrap()
        .expect("link extraction creates the document instance");
    assert_eq!(entity.atom_id.as_deref(), Some(chunk0.id.as_str()));
}

#[tokio::test]
async fn pending_proposal_survives_an_edit_and_still_approves() {
    let f = Fixture::new(&[("a.md", &note("Alpha", "First."))]);
    f.index().await;
    f.write("a.md", &note("Alpha", "Second version."));
    f.index().await;
    let pending = f.proposals(Some("pending")).await;
    assert_eq!(pending.len(), 1);
    f.decide(&pending[0].id, "approved").await;
    let instance = f.instances().await.remove(0);
    let atom = f.store.get(&instance.atom_id.unwrap()).await.unwrap();
    assert!(atom.unwrap().content.contains("Second version"));
}

#[tokio::test]
async fn caps_bound_the_queue() {
    let notes: Vec<(String, String)> = (0..6)
        .map(|i| {
            (
                format!("n{i}.md"),
                note(&format!("Note {i}"), &format!("Body {i}.")),
            )
        })
        .collect();
    let files: Vec<(&str, &str)> = notes
        .iter()
        .map(|(p, b)| (p.as_str(), b.as_str()))
        .collect();
    let f = Fixture::new(&files);
    let config = OntologyConfig {
        max_proposals_per_run: 2,
        max_pending: 3,
        ..Default::default()
    };
    f.index_with(config.clone(), None, SourceKind::Markdown)
        .await;
    assert_eq!(f.proposals(None).await.len(), 2);
    f.index_with(config.clone(), None, SourceKind::Markdown)
        .await;
    assert_eq!(f.proposals(None).await.len(), 3);
    f.index_with(config, None, SourceKind::Markdown).await;
    assert_eq!(f.proposals(None).await.len(), 3);

    let off = OntologyConfig {
        auto_classify: false,
        ..Default::default()
    };
    let g = Fixture::new(&files);
    g.index_with(off, None, SourceKind::Markdown).await;
    assert!(g.proposals(None).await.is_empty());
}

#[tokio::test]
async fn quarantined_documents_are_not_proposed() {
    let f = Fixture::new(&[(
        "untagged.md",
        "# Untagged\n\nThis text has no tags so the gate quarantines it.\n",
    )]);
    f.index().await;
    assert!(f.proposals(None).await.is_empty());
}

#[tokio::test]
async fn blocklisted_documents_are_not_proposed() {
    // Process-wide variable: the prefix matches nothing in other tests.
    std::env::set_var(
        kurultai::ontology::PROPOSAL_ID_BLOCKLIST_ENV,
        "ent:zz-blocked-",
    );
    let f = Fixture::new(&[
        (
            "zz-blocked-one.md",
            &note("Harmless Title", "Path matches."),
        ),
        ("b.md", &note("zz blocked two", "Title matches.")),
        ("zz-blocked-dir/c.md", &note("Gamma", "Folder matches.")),
        ("d.md", &note("Allowed", "Nothing matches.")),
    ]);
    f.index().await;
    let names: Vec<String> = f
        .proposals(None)
        .await
        .iter()
        .map(|p| payload_str(p, "name").to_string())
        .collect();
    assert_eq!(names, ["Allowed"]);
}

#[tokio::test]
async fn code_creates_no_person_and_is_only_ever_code() {
    let java = "package app;\n\n@Entity\npublic class Person {\n    @Override\n    public String toString() { return \"@alice\"; }\n}\n";
    let py = "from dataclasses import dataclass\n\n@dataclass\nclass Contact:\n    # ping @bob about [[contacts]]\n    name: str\n";
    let ts = "import type { Node } from '@types/node';\n@Component\nexport class Card {}\n";
    let f = Fixture::new(&[
        ("people/Person.java", java),
        ("contacts.py", py),
        ("card.ts", ts),
    ]);
    f.index_with(OntologyConfig::default(), None, SourceKind::GitHub)
        .await;
    assert!(f.instances().await.is_empty());
    let pending = f.proposals(None).await;
    assert_eq!(pending.len(), 3);
    assert!(pending
        .iter()
        .all(|p| payload_str(p, "class_id") == "class:code"));
}

#[tokio::test]
async fn reindex_removes_person_stubs_and_chunk_instances_from_code() {
    let f = Fixture::new(&[("App.java", "@Override\npublic void run() { go(); }\n")]);
    f.index_with(OntologyConfig::default(), None, SourceKind::GitHub)
        .await;
    let atom = f
        .store
        .get_by_source_id("repos", "App.java")
        .await
        .unwrap()
        .unwrap();

    // What the earlier extractor wrote.
    let legacy = format!("ent:{}", atom.id);
    for (id, name, atom_id) in [
        (legacy.as_str(), "App.java", Some(atom.id.clone())),
        ("ent:override", "Override", None),
        ("ent:kept", "Kept", None),
    ] {
        f.store
            .upsert_ontology_entity(&OntologyEntity {
                id: id.into(),
                kind: "instance".into(),
                name: name.into(),
                atom_id,
                attributes: serde_json::json!({"auto": "extract"}),
            })
            .await
            .unwrap();
    }
    for (from, to, rel, confidence) in [
        (
            legacy.as_str(),
            "ent:override",
            OntologyLinkType::References,
            0.9,
        ),
        (
            "ent:override",
            "class:person",
            OntologyLinkType::InstanceOf,
            0.7,
        ),
        (
            "ent:kept",
            "class:person",
            OntologyLinkType::InstanceOf,
            1.0,
        ),
    ] {
        f.store
            .upsert_ontology_link(&OntologyLink {
                id: format!("link:{from}:{}:{to}", rel.as_str()),
                from_id: from.into(),
                to_id: to.into(),
                rel,
                confidence,
                status: "approved".into(),
                actor: if from == "ent:kept" {
                    "owner".into()
                } else {
                    "extract:repos".into()
                },
            })
            .await
            .unwrap();
    }

    f.index_with(OntologyConfig::default(), None, SourceKind::GitHub)
        .await;
    let ids: Vec<String> = f.instances().await.into_iter().map(|e| e.id).collect();
    assert_eq!(ids, ["ent:kept"], "human-approved entity survives");
}

#[tokio::test]
async fn extracted_document_is_classed_by_link_under_its_title() {
    let f = Fixture::new(&[(
        "plan.md",
        &note("Cutover Plan", "Owner is @alice, see [[Deploy Runbook]]."),
    )]);
    f.index().await;
    let id = document_entity_id("notes", "plan.md");
    let entity = f.store.get_ontology_entity(&id).await.unwrap().unwrap();
    assert_eq!(entity.name, "Cutover Plan");
    let pending = f.proposals(Some("pending")).await;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].kind, "new_link");
    assert_eq!(payload_str(&pending[0], "from_id"), id);
    assert!(pending[0]
        .reason
        .as_deref()
        .unwrap()
        .contains("Cutover Plan"));
    f.decide(&pending[0].id, "approved").await;
    let classed = f
        .store
        .list_ontology_instances_of_class("class:note", 10)
        .await
        .unwrap();
    assert_eq!(classed.len(), 1);
    assert!(classed[0].atom_id.is_some());
    assert!(f
        .store
        .get_ontology_entity("ent:alice")
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn human_reference_links_survive_cleanup() {
    let f = Fixture::new(&[(
        "a.md",
        &note("Alpha", "See [[Deploy Runbook]] for the steps."),
    )]);
    f.index().await;
    let id = document_entity_id("notes", "a.md");
    kurultai::ontology::create_link(f.store.as_ref(), &id, "class:note", "references", "owner")
        .await
        .unwrap();
    f.remove("a.md");
    f.index().await;
    assert!(f.store.get_ontology_entity(&id).await.unwrap().is_some());
}

#[tokio::test]
async fn incremental_edit_moves_the_instance_to_the_new_content() {
    let f = Fixture::new(&[("a.md", &note("Alpha", "First."))]);
    let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
    let mut pipeline = IndexPipeline::new(Arc::clone(&f.store), embedder);
    pipeline.with_classification(OntologyConfig::default(), None);
    let mut connector = MarkdownConnector::new();
    let root = f.dir.path().join("src");
    connector
        .init(&source("notes", SourceKind::Markdown, &root))
        .await
        .unwrap();
    pipeline
        .index_connector("notes", &connector, false)
        .await
        .unwrap();
    let pending = f.proposals(Some("pending")).await;
    assert_eq!(pending.len(), 1);

    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    f.write("a.md", &note("Alpha", "Second version."));
    pipeline
        .index_connector("notes", &connector, false)
        .await
        .unwrap();
    f.decide(&pending[0].id, "approved").await;
    let instance = f.instances().await.remove(0);
    let atom = f.store.get(&instance.atom_id.unwrap()).await.unwrap();
    assert!(atom.unwrap().content.contains("Second version"));
    assert_eq!(f.proposals(None).await.len(), 1);
}

struct FixedPicker(&'static str, AtomicUsize);

#[async_trait::async_trait]
impl ClassPicker for FixedPicker {
    async fn pick(&self, _title: &str, _excerpt: &str, _classes: &[String]) -> Option<String> {
        self.1.fetch_add(1, Ordering::SeqCst);
        Some(self.0.into())
    }
}

#[tokio::test]
async fn model_is_used_only_when_on_and_only_for_known_classes() {
    for (llm, answer, expected, calls) in [
        (false, "class:decision", "class:note", 0),
        (true, "class:decision", "class:decision", 1),
        (true, "class:invented", "class:note", 1),
    ] {
        let f = Fixture::new(&[("a.md", &note("Alpha", "Text."))]);
        let picker = Arc::new(FixedPicker(answer, AtomicUsize::new(0)));
        let config = OntologyConfig {
            llm,
            ..Default::default()
        };
        f.index_with(config, Some(picker.clone()), SourceKind::Markdown)
            .await;
        let pending = f.proposals(None).await;
        assert_eq!(payload_str(&pending[0], "class_id"), expected);
        assert_eq!(picker.1.load(Ordering::SeqCst), calls);
    }
}

/// Index-time cost of classification on a synthetic corpus of about 17k atoms:
/// `cargo test --release --test ontology_auto_classify overhead -- --ignored --nocapture`
#[tokio::test]
#[ignore = "measurement, not a check"]
async fn overhead_on_synthetic_corpus() {
    let notes: Vec<(String, String)> = (0..2000)
        .map(|i| {
            let mut body = note(
                &format!("Note {i}"),
                &format!("Body {i}, owner @p{}.", i % 40),
            );
            for s in 0..4 {
                body.push_str(&format!(
                    "\n## Part {s}\n\nDetail {i}-{s} about the service and how to run it.\n"
                ));
            }
            (format!("area{}/n{i}.md", i % 20), body)
        })
        .collect();
    let code: Vec<(String, String)> = (0..7000)
        .map(|i| {
            (
                format!("src/m{}/f{i}.rs", i % 50),
                format!("//! Module {i}.\n\npub fn run_{i}() -> u32 {{\n    {i}\n}}\n"),
            )
        })
        .collect();
    let files: Vec<(&str, &str)> = notes
        .iter()
        .chain(&code)
        .map(|(p, b)| (p.as_str(), b.as_str()))
        .collect();

    let off = OntologyConfig {
        auto_classify: false,
        ..Default::default()
    };
    for (label, config) in [("off", off), ("on", OntologyConfig::default())] {
        let f = Fixture::new(&files);
        for pass in ["first", "reindex"] {
            let started = std::time::Instant::now();
            f.index_with(config.clone(), None, SourceKind::Markdown)
                .await;
            f.index_with(config.clone(), None, SourceKind::GitHub).await;
            println!(
                "classify {label} {pass}: {:?}, atoms {}, proposals {}",
                started.elapsed(),
                f.store.count().await.unwrap(),
                f.proposals(None).await.len()
            );
        }
    }
}

/// Removes `a.md` and its instance, so only the stub's own links can keep it.
async fn forget_mentioning_note(f: &Fixture) {
    f.remove("a.md");
    f.store
        .delete_ontology_entity(&document_entity_id("notes", "a.md"))
        .await
        .unwrap();
}

#[tokio::test]
async fn approved_agent_link_below_full_confidence_survives_cleanup() {
    let f = Fixture::new(&[("a.md", &note("Alpha", "See [[Deploy Runbook]]."))]);
    f.index().await;
    let proposal = kurultai::ontology::submit_proposal(
        f.store.as_ref(),
        "new_link",
        serde_json::json!({
            "from_id": "ent:deploy-runbook",
            "to_id": "class:system",
            "rel": "references",
            "confidence": 0.8,
        }),
        "scout",
        None,
        Default::default(),
    )
    .await
    .unwrap();
    f.decide(&proposal.id, "approved").await;
    forget_mentioning_note(&f).await;
    f.index().await;
    f.index().await;
    assert!(f
        .store
        .get_ontology_entity("ent:deploy-runbook")
        .await
        .unwrap()
        .is_some());
    let links = f
        .store
        .list_ontology_links(Some("ent:deploy-runbook"))
        .await
        .unwrap();
    assert!(links.iter().any(|l| l.to_id == "class:system"));
}

#[tokio::test]
async fn extractor_does_not_overwrite_a_human_link() {
    let f = Fixture::new(&[("a.md", &note("Alpha", "Nothing linked yet."))]);
    f.index().await;
    let id = document_entity_id("notes", "a.md");
    for (entity, name) in [(id.as_str(), "Alpha"), ("ent:deploy-runbook", "Runbook")] {
        f.store
            .upsert_ontology_entity(&OntologyEntity {
                id: entity.into(),
                kind: "instance".into(),
                name: name.into(),
                atom_id: None,
                attributes: serde_json::json!({}),
            })
            .await
            .unwrap();
    }
    kurultai::ontology::create_link(
        f.store.as_ref(),
        &id,
        "ent:deploy-runbook",
        "references",
        "owner",
    )
    .await
    .unwrap();
    f.write("a.md", &note("Alpha", "See [[Deploy Runbook]]."));
    f.index().await;
    let links = f.store.list_ontology_links(Some(&id)).await.unwrap();
    let link = links
        .iter()
        .find(|l| l.to_id == "ent:deploy-runbook")
        .unwrap();
    assert_eq!((link.actor.as_str(), link.confidence), ("owner", 1.0));
}

#[tokio::test]
async fn pending_proposal_keeps_an_orphan_stub() {
    let f = Fixture::new(&[("a.md", &note("Alpha", "See [[Deploy Runbook]]."))]);
    f.index().await;
    kurultai::ontology::submit_proposal(
        f.store.as_ref(),
        "new_link",
        serde_json::json!({
            "from_id": "ent:deploy-runbook",
            "to_id": "class:system",
            "rel": "instance_of",
        }),
        "scout",
        None,
        Default::default(),
    )
    .await
    .unwrap();
    forget_mentioning_note(&f).await;
    f.index().await;
    f.index().await;
    assert!(f
        .store
        .get_ontology_entity("ent:deploy-runbook")
        .await
        .unwrap()
        .is_some());
}

struct RecordingPicker(std::sync::Mutex<Vec<String>>);

#[async_trait::async_trait]
impl ClassPicker for RecordingPicker {
    async fn pick(&self, title: &str, _excerpt: &str, _classes: &[String]) -> Option<String> {
        self.0.lock().unwrap().push(title.into());
        None
    }
}

#[tokio::test]
async fn private_documents_never_reach_the_model() {
    let open = Fixture::new(&[("open.md", &note("Open Note", "Public text."))]);
    let secret = Fixture::new(&[("secret.md", &note("Secret Note", "Private text."))]);
    let picker = Arc::new(RecordingPicker(Default::default()));
    for (f, tier) in [(&open, "public"), (&secret, "private")] {
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let mut pipeline = IndexPipeline::new(Arc::clone(&f.store), embedder);
        pipeline.with_classification(
            OntologyConfig {
                llm: true,
                ..Default::default()
            },
            Some(picker.clone()),
        );
        let root = f.dir.path().join("src");
        let mut config = source("notes", SourceKind::Markdown, &root);
        config
            .extra
            .insert("default_corpus_tier".into(), tier.into());
        pipeline.register_sources(std::slice::from_ref(&config));
        let mut connector = MarkdownConnector::new();
        connector.init(&config).await.unwrap();
        pipeline
            .index_connector("notes", &connector, true)
            .await
            .unwrap();
        assert_eq!(f.proposals(None).await.len(), 1);
    }
    assert_eq!(*picker.0.lock().unwrap(), ["Open Note"]);
}

struct SlowPicker;

#[async_trait::async_trait]
impl ClassPicker for SlowPicker {
    async fn pick(&self, _title: &str, _excerpt: &str, _classes: &[String]) -> Option<String> {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        None
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_runs_respect_the_cap_without_duplicates() {
    let f = Fixture::new(&[]);
    let atoms: Vec<KnowledgeAtom> = (0..30)
        .map(|i| KnowledgeAtom {
            id: format!("atom-{i:02}"),
            source: "notes".into(),
            source_id: format!("n{i:02}.md"),
            title: format!("Note {i}"),
            content: format!("Body {i}."),
            ..Default::default()
        })
        .collect();
    f.store.upsert_batch(&atoms).await.unwrap();
    let config = OntologyConfig {
        llm: true,
        max_proposals_per_run: 10,
        max_pending: 10,
        ..Default::default()
    };
    let runs: Vec<_> = (0..4)
        .map(|_| {
            let documents = candidates(&atoms.iter().collect::<Vec<_>>());
            let (store, config, documents) = (Arc::clone(&f.store), config.clone(), documents);
            tokio::spawn(async move {
                propose_classes(store.as_ref(), &config, Some(&SlowPicker), documents)
                    .await
                    .unwrap()
            })
        })
        .collect();
    let mut submitted = 0;
    for run in runs {
        submitted += run.await.unwrap();
    }
    let pending = f.proposals(Some("pending")).await;
    let ids: std::collections::HashSet<&str> =
        pending.iter().map(|p| payload_str(p, "id")).collect();
    assert_eq!((pending.len(), ids.len(), submitted), (10, 10, 10));
}

#[tokio::test]
async fn renaming_an_approved_document_leaves_one_instance() {
    let body = note("Alpha", "Text.");
    let f = Fixture::new(&[("a.md", &body)]);
    f.index().await;
    let first = f.proposals(Some("pending")).await;
    f.decide(&first[0].id, "approved").await;
    std::fs::rename(f.dir.path().join("src/a.md"), f.dir.path().join("src/b.md")).unwrap();
    f.index().await;
    let second = f.proposals(Some("pending")).await;
    assert_eq!(second.len(), 1);
    f.decide(&second[0].id, "approved").await;
    let ids: Vec<String> = f.instances().await.into_iter().map(|e| e.id).collect();
    assert_eq!(ids, [document_entity_id("notes", "b.md")]);
}

#[tokio::test]
async fn pending_proposals_expire_when_their_document_goes() {
    let f = Fixture::new(&[("a.md", &note("Alpha", "Text."))]);
    let config = OntologyConfig {
        max_pending: 1,
        ..Default::default()
    };
    f.index_with(config.clone(), None, SourceKind::Markdown)
        .await;
    std::fs::rename(f.dir.path().join("src/a.md"), f.dir.path().join("src/b.md")).unwrap();
    f.index_with(config.clone(), None, SourceKind::Markdown)
        .await;
    let pending = f.proposals(Some("pending")).await;
    assert_eq!(pending.len(), 1);
    assert_eq!(
        payload_str(&pending[0], "id"),
        document_entity_id("notes", "b.md")
    );
    f.remove("b.md");
    f.index_with(config.clone(), None, SourceKind::Markdown)
        .await;
    assert!(f.proposals(Some("pending")).await.is_empty());

    // A document that comes back is proposed again.
    f.write("a.md", &note("Alpha", "Text."));
    f.index_with(config, None, SourceKind::Markdown).await;
    assert_eq!(f.proposals(Some("pending")).await.len(), 1);
}

#[tokio::test]
async fn chunk_cleanup_batches_lookup_and_keeps_held_or_human_rows() {
    let f = Fixture::new(&[
        ("a.md", &note("Alpha", "Text A.")),
        ("b.md", &note("Bravo", "Text B.")),
        ("c.md", &note("Charlie", "Text C.")),
    ]);
    f.index().await;
    let rows = f.rows("notes").await;
    let atom = |path: &str| {
        rows.iter()
            .find(|a| a.metadata.get("rel_path").map(String::as_str) == Some(path))
            .unwrap()
            .clone()
    };
    let (a, b, c) = (atom("a.md"), atom("b.md"), atom("c.md"));
    for (atom, attributes) in [
        (&a, serde_json::json!({"auto": "extract"})),
        (&b, serde_json::json!({"auto": "extract"})),
        (&c, serde_json::json!({})),
    ] {
        f.store
            .upsert_ontology_entity(&OntologyEntity {
                id: format!("ent:{}", atom.id),
                kind: "instance".into(),
                name: "Legacy chunk".into(),
                atom_id: Some(atom.id.clone()),
                attributes,
            })
            .await
            .unwrap();
    }
    f.store
        .upsert_ontology_link(&OntologyLink {
            id: format!("link:ent:keeper:references:ent:{}", b.id),
            from_id: "ent:keeper".into(),
            to_id: format!("ent:{}", b.id),
            rel: OntologyLinkType::References,
            confidence: 1.0,
            status: "approved".into(),
            actor: "owner".into(),
        })
        .await
        .unwrap();

    let removed = drop_chunk_instances(f.store.as_ref(), &[&a, &b, &c])
        .await
        .unwrap();
    assert_eq!(removed, 1);
    assert!(f
        .store
        .get_ontology_entity(&format!("ent:{}", a.id))
        .await
        .unwrap()
        .is_none());
    assert!(f
        .store
        .get_ontology_entity(&format!("ent:{}", b.id))
        .await
        .unwrap()
        .is_some());
    assert!(f
        .store
        .get_ontology_entity(&format!("ent:{}", c.id))
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn batch_repoint_moves_anchors_renames_extracted_and_skips_unchanged() {
    let f = Fixture::new(&[
        ("a.md", &note("Alpha", "Text A.")),
        ("b.md", &note("Bravo", "Text B.")),
        ("c.md", &note("Charlie", "Text C.")),
    ]);
    f.index().await;
    let rows = f.rows("notes").await;
    let atom = |path: &str| {
        rows.iter()
            .find(|a| a.metadata.get("rel_path").map(String::as_str) == Some(path))
            .unwrap()
            .clone()
    };
    let (a, b, c) = (atom("a.md"), atom("b.md"), atom("c.md"));
    let a_doc = document_entity_id("notes", "a.md");
    let b_doc = document_entity_id("notes", "b.md");
    let c_doc = document_entity_id("notes", "c.md");
    for entity in [
        OntologyEntity {
            id: a_doc.clone(),
            kind: "instance".into(),
            name: "Old Alpha".into(),
            atom_id: None,
            attributes: serde_json::json!({"auto": "extract"}),
        },
        OntologyEntity {
            id: b_doc.clone(),
            kind: "instance".into(),
            name: "Approved Bravo".into(),
            atom_id: None,
            attributes: serde_json::json!({}),
        },
        OntologyEntity {
            id: c_doc.clone(),
            kind: "instance".into(),
            name: atom_document_title(&c),
            atom_id: Some(c.id.clone()),
            attributes: serde_json::json!({"auto": "extract"}),
        },
    ] {
        f.store.upsert_ontology_entity(&entity).await.unwrap();
    }
    let db = rusqlite::Connection::open(f.dir.path().join("store.db")).unwrap();
    db.execute_batch(&format!(
        "CREATE TRIGGER no_noop_update BEFORE UPDATE ON ontology_entities
         WHEN OLD.id = '{c_doc}'
         BEGIN SELECT RAISE(ABORT, 'unchanged anchor was updated'); END;"
    ))
    .unwrap();

    repoint_instances(f.store.as_ref(), &[&a, &b, &c])
        .await
        .unwrap();
    let a_after = f.store.get_ontology_entity(&a_doc).await.unwrap().unwrap();
    assert_eq!(a_after.name, atom_document_title(&a));
    assert_eq!(a_after.atom_id.as_deref(), Some(a.id.as_str()));
    let b_after = f.store.get_ontology_entity(&b_doc).await.unwrap().unwrap();
    assert_eq!(b_after.name, "Approved Bravo");
    assert_eq!(b_after.atom_id.as_deref(), Some(b.id.as_str()));
    let c_after = f.store.get_ontology_entity(&c_doc).await.unwrap().unwrap();
    assert_eq!(c_after.atom_id.as_deref(), Some(c.id.as_str()));
}

#[tokio::test]
async fn batch_repoint_failure_rolls_back_every_anchor() {
    let f = Fixture::new(&[
        ("a.md", &note("Alpha", "Text A.")),
        ("b.md", &note("Bravo", "Text B.")),
    ]);
    f.index().await;
    let rows = f.rows("notes").await;
    let atom = |path: &str| {
        rows.iter()
            .find(|a| a.metadata.get("rel_path").map(String::as_str) == Some(path))
            .unwrap()
            .clone()
    };
    let (a, b) = (atom("a.md"), atom("b.md"));
    let a_doc = document_entity_id("notes", "a.md");
    let b_doc = document_entity_id("notes", "b.md");
    for (id, name) in [(&a_doc, "Old Alpha"), (&b_doc, "Old Bravo")] {
        f.store
            .upsert_ontology_entity(&OntologyEntity {
                id: id.clone(),
                kind: "instance".into(),
                name: name.into(),
                atom_id: None,
                attributes: serde_json::json!({"auto": "extract"}),
            })
            .await
            .unwrap();
    }
    let db = rusqlite::Connection::open(f.dir.path().join("store.db")).unwrap();
    db.execute_batch(&format!(
        "CREATE TRIGGER fail_repoint BEFORE UPDATE ON ontology_entities
         WHEN OLD.id = '{b_doc}'
         BEGIN SELECT RAISE(ABORT, 'forced repoint failure'); END;"
    ))
    .unwrap();
    let err = repoint_instances(f.store.as_ref(), &[&a, &b])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("forced repoint failure"), "{err}");
    for (id, name) in [(&a_doc, "Old Alpha"), (&b_doc, "Old Bravo")] {
        let entity = f.store.get_ontology_entity(id).await.unwrap().unwrap();
        assert_eq!(entity.name, name);
        assert_eq!(entity.atom_id, None);
    }
}

#[tokio::test]
async fn batch_repoint_deduplicates_repeated_anchors() {
    let f = Fixture::new(&[("a.md", &note("Alpha", "Text A."))]);
    f.index().await;
    let atom = f.rows("notes").await.remove(0);
    let a_doc = document_entity_id("notes", "a.md");
    f.store
        .upsert_ontology_entity(&OntologyEntity {
            id: a_doc.clone(),
            kind: "instance".into(),
            name: "Old Alpha".into(),
            atom_id: None,
            attributes: serde_json::json!({"auto": "extract"}),
        })
        .await
        .unwrap();
    let db = rusqlite::Connection::open(f.dir.path().join("store.db")).unwrap();
    db.execute_batch(&format!(
        "CREATE TABLE repoint_probe(n INTEGER NOT NULL);
         INSERT INTO repoint_probe VALUES(0);
         CREATE TRIGGER count_repoint AFTER UPDATE ON ontology_entities
         WHEN OLD.id = '{a_doc}'
         BEGIN UPDATE repoint_probe SET n = n + 1; END;"
    ))
    .unwrap();

    repoint_instances(f.store.as_ref(), &[&atom, &atom])
        .await
        .unwrap();
    let updates: i64 = db
        .query_row("SELECT n FROM repoint_probe", [], |row| row.get(0))
        .unwrap();
    assert_eq!(updates, 1);
    assert_eq!(
        f.store
            .get_ontology_entity(&a_doc)
            .await
            .unwrap()
            .unwrap()
            .atom_id
            .as_deref(),
        Some(atom.id.as_str())
    );
}

#[tokio::test]
async fn batch_extraction_matches_graph_rules_and_reindex_keeps_existing_rows() {
    let ops = "---\ntags: [ops]\nrelated: [Device Auth]\ndepends_on: [Embed Pipeline]\n---\n# Ops Guide\n\nSee [[Vector DB]] and [[vector-db|alias]], ping @alice. This guide covers deployments, migrations, rollbacks and checksum checks for the cluster.\n";
    let other = "---\ntags: [ops]\n---\n# Other Guide\n\nSee [[Vector DB]] and ping @bob. This guide covers restores, backups, retention and verification steps for the cluster.\n";
    let f = Fixture::new(&[("ops.md", ops), ("other.md", other)]);
    f.index().await;

    let ops_doc = document_entity_id("notes", "ops.md");
    let other_doc = document_entity_id("notes", "other.md");
    let entities = f.instances().await;
    let auto: HashMap<_, _> = entities
        .into_iter()
        .filter(|e| e.attributes.get("auto").and_then(|v| v.as_str()) == Some("extract"))
        .map(|e| (e.id.clone(), e))
        .collect();
    let expected_entities: std::collections::HashSet<String> = [
        ops_doc.clone(),
        other_doc.clone(),
        "ent:vector-db".into(),
        "ent:alice".into(),
        "ent:bob".into(),
        "ent:device-auth".into(),
        "ent:embed-pipeline".into(),
    ]
    .into_iter()
    .collect();
    let actual_entities: std::collections::HashSet<String> = auto.keys().cloned().collect();
    assert_eq!(actual_entities, expected_entities);
    assert_eq!(auto[&ops_doc].name, "Ops Guide");
    assert_eq!(auto[&other_doc].name, "Other Guide");
    assert!(auto[&ops_doc].atom_id.is_some());
    assert_eq!(auto["ent:vector-db"].name, "Vector DB");
    assert_eq!(auto["ent:vector-db"].atom_id, None);
    assert_eq!(auto["ent:alice"].name, "alice");
    assert_eq!(auto["ent:bob"].name, "bob");
    assert_eq!(auto["ent:device-auth"].name, "Device Auth");
    assert_eq!(auto["ent:embed-pipeline"].name, "Embed Pipeline");

    let links = f.store.list_ontology_links(None).await.unwrap();
    let mut extracted: Vec<&OntologyLink> = links
        .iter()
        .filter(|l| l.actor == "extract:notes")
        .collect();
    extracted.sort_by(|a, b| a.id.cmp(&b.id));
    let expected_links: std::collections::HashSet<String> = [
        format!("link:{ops_doc}:references:ent:vector-db"),
        format!("link:{ops_doc}:references:ent:alice"),
        format!("link:{ops_doc}:references:ent:device-auth"),
        format!("link:{ops_doc}:references:ent:embed-pipeline"),
        format!("link:{other_doc}:references:ent:vector-db"),
        format!("link:{other_doc}:references:ent:bob"),
        "link:ent:alice:instance_of:class:person".into(),
        "link:ent:bob:instance_of:class:person".into(),
    ]
    .into_iter()
    .collect();
    assert_eq!(extracted.len(), 8);
    let actual_links: std::collections::HashSet<String> =
        extracted.iter().map(|l| l.id.clone()).collect();
    assert_eq!(actual_links, expected_links);
    let vector_id = format!("link:{ops_doc}:references:ent:vector-db");
    let vector_link = extracted.iter().find(|l| l.id == vector_id).unwrap();
    assert_eq!(vector_link.rel, OntologyLinkType::References);
    assert_eq!(vector_link.confidence, 0.9);
    assert_eq!(vector_link.status, "approved");
    let alice_link = extracted
        .iter()
        .find(|l| l.id == "link:ent:alice:instance_of:class:person")
        .unwrap();
    assert_eq!(alice_link.rel, OntologyLinkType::InstanceOf);
    assert_eq!(alice_link.confidence, 0.7);
    assert_eq!(alice_link.status, "approved");

    let mut owner_link = links.iter().find(|l| l.id == vector_id).unwrap().clone();
    owner_link.actor = "owner:manual".into();
    f.store.upsert_ontology_link(&owner_link).await.unwrap();
    let mut custom_entity = f
        .store
        .get_ontology_entity("ent:vector-db")
        .await
        .unwrap()
        .unwrap();
    custom_entity.name = "Vector Database Custom".into();
    f.store
        .upsert_ontology_entity(&custom_entity)
        .await
        .unwrap();

    f.index().await;
    let after_links = f.store.list_ontology_links(None).await.unwrap();
    let preserved: Vec<&OntologyLink> = after_links.iter().filter(|l| l.id == vector_id).collect();
    assert_eq!(preserved.len(), 1);
    assert_eq!(preserved[0].actor, "owner:manual");
    assert_eq!(
        after_links
            .iter()
            .filter(|l| l.actor == "extract:notes")
            .count(),
        7
    );
    let after_entity = f
        .store
        .get_ontology_entity("ent:vector-db")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_entity.name, "Vector Database Custom");
    assert_eq!(
        after_entity.attributes.get("auto").and_then(|v| v.as_str()),
        Some("extract")
    );
}
