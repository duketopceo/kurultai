//! Structured source contract (#133): optional atoms plus typed objects and
//! edges, registry wiring, reference catalog adapter, and default compatibility.

use async_trait::async_trait;
use kurultai::config::load_config_from;
use kurultai::connectors::markdown::MarkdownConnector;
use kurultai::connectors::{
    Connector, ConnectorRegistry, StructuredBatch, StructuredObject, StructuredSync,
};
use kurultai::embed::NullEmbedder;
use kurultai::error::Result;
use kurultai::pipeline::IndexPipeline;
use kurultai::store::{SqliteVecStore, Store};
use kurultai::types::{KnowledgeAtom, SourceConfig, SourceKind};
use std::fs;
use std::path::Path;
use std::sync::Arc;

fn pipeline(store: &Arc<SqliteVecStore>) -> IndexPipeline {
    IndexPipeline::new(
        Arc::clone(store) as Arc<dyn Store>,
        Arc::new(NullEmbedder::new(4)),
    )
}

fn catalog_config(path: &Path) -> SourceConfig {
    SourceConfig {
        name: "warehouse".into(),
        kind: SourceKind::Catalog,
        enabled: true,
        poll_interval_secs: 60,
        extra: std::collections::HashMap::from([(
            "path".into(),
            path.to_string_lossy().into_owned(),
        )]),
    }
}

fn write_config(dir: &Path, catalog: &Path, kind: &str) -> std::path::PathBuf {
    let path = dir.join("config.toml");
    let toml = format!(
        r#"environment = "dev"
[storage]
path = "{}"
[embed]
model = "test"
dimension = 4
[sources.warehouse]
kind = "{kind}"
enabled = true
path = "{}"
"#,
        dir.join("store.db").display(),
        catalog.display()
    );
    fs::write(&path, toml).unwrap();
    path
}

#[test]
fn structured_kind_alias_maps_to_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = dir.path().join("catalog.json");
    fs::write(&catalog, r#"{"objects":[],"edges":[]}"#).unwrap();
    let cfg = load_config_from(&write_config(dir.path(), &catalog, "structured")).unwrap();
    assert_eq!(cfg.sources[0].kind, SourceKind::Catalog);
}

#[tokio::test]
async fn catalog_registry_indexes_objects_and_edges_without_atoms() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = dir.path().join("catalog.json");
    fs::write(
        &catalog,
        r#"{
          "objects": [
            {"id": "public.users", "kind": "table", "name": "users",
             "attributes": {"schema": "public", "columns": ["id", "email"]}},
            {"id": "public.orders", "kind": "table", "name": "orders",
             "attributes": {"schema": "public"}}
          ],
          "edges": [
            {"from_id": "public.orders", "to_id": "public.users",
             "rel": "references", "confidence": 0.9}
          ]
        }"#,
    )
    .unwrap();

    let cfg = load_config_from(&write_config(dir.path(), &catalog, "catalog")).unwrap();
    assert_eq!(cfg.sources[0].kind, SourceKind::Catalog);
    let registry = ConnectorRegistry::from_config(&cfg).await.unwrap();
    let connector = registry.get("warehouse").expect("catalog registered");

    let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
    let pipe = pipeline(&store);
    let stats = pipe
        .index_connector("warehouse", connector, true)
        .await
        .unwrap();
    assert_eq!(stats.atoms_fetched, 0);
    assert_eq!(stats.atoms_indexed, 0);
    assert_eq!(store.count().await.unwrap(), 0);

    let users = store
        .get_ontology_entity("object:warehouse:public.users")
        .await
        .unwrap()
        .expect("users object stored");
    assert_eq!(users.kind, "table");
    assert_eq!(users.name, "users");
    assert_eq!(users.atom_id, None);
    assert_eq!(users.attributes["schema"], "public");
    assert_eq!(users.attributes["columns"][1], "email");
    assert!(store
        .get_ontology_entity("object:warehouse:public.orders")
        .await
        .unwrap()
        .is_some());

    let links = store
        .list_ontology_links(Some("object:warehouse:public.orders"))
        .await
        .unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(
        links[0].id,
        "link:object:warehouse:public.orders:references:object:warehouse:public.users"
    );
    assert_eq!(links[0].to_id, "object:warehouse:public.users");
    assert_eq!(links[0].rel, kurultai::types::OntologyLinkType::References);
    assert_eq!(links[0].confidence, 0.9);
    assert_eq!(links[0].status, "approved");
    assert_eq!(links[0].actor, "source:warehouse");

    // Incremental structured poll updates an object and edge without atoms.
    fs::write(
        &catalog,
        r#"{
          "objects": [
            {"id": "public.users", "kind": "table", "name": "users",
             "attributes": {"schema": "public", "columns": ["id", "email", "created_at"]}},
            {"id": "public.orders", "kind": "table", "name": "orders",
             "attributes": {"schema": "public"}}
          ],
          "edges": [
            {"from_id": "public.orders", "to_id": "public.users",
             "rel": "references", "confidence": 0.6}
          ]
        }"#,
    )
    .unwrap();
    pipe.index_connector("warehouse", connector, false)
        .await
        .unwrap();
    let users = store
        .get_ontology_entity("object:warehouse:public.users")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(users.attributes["columns"][2], "created_at");
    let links: Vec<_> = store
        .list_ontology_links(None)
        .await
        .unwrap()
        .into_iter()
        .filter(|l| l.actor == "source:warehouse")
        .collect();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].confidence, 0.6);
}

struct MixedConnector {
    valid: bool,
}

#[async_trait]
impl Connector for MixedConnector {
    fn name(&self) -> &str {
        "mixed"
    }

    async fn init(&mut self, _config: &SourceConfig) -> Result<()> {
        Ok(())
    }

    async fn poll(&self) -> Result<Vec<KnowledgeAtom>> {
        Ok(self.structured_sync(true, None).await?.batch.atoms)
    }

    async fn full_sync(&self) -> Result<Vec<KnowledgeAtom>> {
        self.poll().await
    }

    async fn structured_sync(&self, _full: bool, _cursor: Option<&str>) -> Result<StructuredSync> {
        let atom = KnowledgeAtom {
            id: "mixed:orders-note".into(),
            source: "mixed".into(),
            source_id: "orders-note".into(),
            title: "Orders note".into(),
            content:
                "Orders reference users. This prose is long enough for the document quality gate."
                    .into(),
            ..Default::default()
        };
        let attributes = if self.valid {
            serde_json::json!({"schema": "public"})
        } else {
            serde_json::json!(["not-object"])
        };
        Ok(StructuredSync {
            batch: StructuredBatch {
                atoms: vec![atom],
                objects: vec![StructuredObject {
                    id: "public.orders".into(),
                    kind: "table".into(),
                    name: "orders".into(),
                    attributes,
                }],
                edges: vec![],
            },
            manifest: None,
            cursor: None,
        })
    }
}

#[tokio::test]
async fn structured_batch_can_carry_atoms_and_objects_together() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
    let pipe = pipeline(&store);
    let mut connector = MixedConnector { valid: true };
    let config = SourceConfig {
        name: "mixed".into(),
        kind: SourceKind::Custom("mixed".into()),
        enabled: true,
        poll_interval_secs: 60,
        extra: Default::default(),
    };
    connector.init(&config).await.unwrap();
    let stats = pipe
        .index_connector("mixed", &connector, true)
        .await
        .unwrap();
    assert_eq!(stats.atoms_indexed, 1);
    assert!(store.get("mixed:orders-note").await.unwrap().is_some());
    assert!(store
        .get_ontology_entity("object:mixed:public.orders")
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn invalid_structured_data_rejects_whole_mixed_batch_before_writes() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
    let pipe = pipeline(&store);
    let mut connector = MixedConnector { valid: false };
    let config = SourceConfig {
        name: "mixed".into(),
        kind: SourceKind::Custom("mixed".into()),
        enabled: true,
        poll_interval_secs: 60,
        extra: Default::default(),
    };
    connector.init(&config).await.unwrap();
    let err = pipe
        .index_connector("mixed", &connector, true)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("attributes must be an object"),
        "{err}"
    );
    assert_eq!(store.count().await.unwrap(), 0);
    assert!(!store
        .list_ontology_entities(100)
        .await
        .unwrap()
        .iter()
        .any(|e| e.id.starts_with("object:mixed:")));
}

#[tokio::test]
async fn structured_index_rejects_invalid_batches_before_writing() {
    let cases = [
        (
            r#"{"objects":[{"id":"a","kind":"table","name":"a","attributes":{}}],
                "edges":[{"from_id":"a","to_id":"a","rel":"owns"}]}"#,
            "unknown relation",
        ),
        (
            r#"{"objects":[{"id":"a","kind":"table","name":"a","attributes":{}},
                            {"id":"a","kind":"table","name":"again","attributes":{}}]}"#,
            "duplicate structured object id",
        ),
        (
            r#"{"objects":[{"id":"a","kind":"table","name":"a","attributes":{}}],
                "edges":[{"from_id":"a","to_id":"missing","rel":"references"}]}"#,
            "unknown object",
        ),
        (
            r#"{"objects":[{"id":"a","kind":"table","name":"a","attributes":["not-object"]}]}"#,
            "attributes must be an object",
        ),
    ];
    for (body, expected) in cases {
        let dir = tempfile::tempdir().unwrap();
        let catalog = dir.path().join("catalog.json");
        fs::write(&catalog, body).unwrap();
        let mut connector = kurultai::connectors::CatalogConnector::new();
        connector.init(&catalog_config(&catalog)).await.unwrap();
        let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
        let err = pipeline(&store)
            .index_connector("warehouse", &connector, true)
            .await
            .unwrap_err();
        assert!(err.to_string().contains(expected), "{err}");
        assert_eq!(store.count().await.unwrap(), 0);
        assert!(!store
            .list_ontology_entities(100)
            .await
            .unwrap()
            .iter()
            .any(|e| e.id.starts_with("object:warehouse:")));
    }
}

#[tokio::test]
async fn existing_connectors_default_to_atoms_only_structured_batches() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("note.md"),
        "# Note\n\nDefault structured wrappers must preserve prose atom indexing for existing connectors.\n",
    )
    .unwrap();
    let config = SourceConfig {
        name: "notes".into(),
        kind: SourceKind::Markdown,
        enabled: true,
        poll_interval_secs: 60,
        extra: std::collections::HashMap::from([(
            "root_path".into(),
            dir.path().to_string_lossy().into_owned(),
        )]),
    };
    let mut connector = MarkdownConnector::new();
    connector.init(&config).await.unwrap();
    let atom_scan = connector.scan().await.unwrap();
    let expected = atom_scan.atoms.len();
    assert!(expected > 0);
    let scan = connector.structured_sync(true, None).await.unwrap();
    assert_eq!(scan.batch.atoms.len(), expected);
    assert!(scan.batch.objects.is_empty());
    assert!(scan.batch.edges.is_empty());
    let expected_manifest = atom_scan.manifest.expect("markdown scan has manifest");
    let manifest = scan.manifest.expect("structured default keeps manifest");
    assert_eq!(manifest.present_paths, expected_manifest.present_paths);
    let atom_poll = connector.poll_with_cursor(None).await.unwrap();
    let poll = connector.structured_sync(false, None).await.unwrap();
    assert_eq!(poll.batch.atoms.len(), atom_poll.atoms.len());
    assert_eq!(poll.cursor, atom_poll.cursor);
    assert!(poll.batch.objects.is_empty());
    assert!(poll.batch.edges.is_empty());
}
