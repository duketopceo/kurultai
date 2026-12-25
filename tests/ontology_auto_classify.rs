//! Classification at index time: proposals only, one instance per document,
//! no Person entities from code.

use kurultai::connectors::github::GitHubConnector;
use kurultai::connectors::markdown::MarkdownConnector;
use kurultai::connectors::Connector;
use kurultai::embed::{Embedder, NullEmbedder};
use kurultai::ontology::classify::ClassPicker;
use kurultai::ontology::document::document_entity_id;
use kurultai::pipeline::IndexPipeline;
use kurultai::store::{SqliteVecStore, Store};
use kurultai::types::{
    OntologyConfig, OntologyEntity, OntologyLink, OntologyLinkType, OntologyProposal, SourceConfig,
    SourceKind,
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
                actor: "repos".into(),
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
    std::fs::remove_file(f.dir.path().join("src/a.md")).unwrap();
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
