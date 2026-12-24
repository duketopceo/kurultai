//! Typed collections acceptance tests (plan 2026-12-22-001 U1).
//!
//! Real SQLite store (no mocks): schema validation, property coercion,
//! visibility scope enforcement, idempotent row upsert by source_id, relation
//! links, HTTP CRUD, and MCP tool parity.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use chrono::Utc;
use kurultai::collections::{
    self, Collection, CollectionUpdate, CollectionsError, PropertyDef, PropertyType, RowFilter,
    RowInput, RowQuery,
};
use kurultai::daemon::DaemonStatus;
use kurultai::embed::NullEmbedder;
use kurultai::http::{build_app, HubGate};
use kurultai::mcp::brain::BrainService;
use kurultai::mcp::server::{handle_message, ToolSurface};
use kurultai::rerank::NullReranker;
use kurultai::store::{SqliteVecStore, Store};
use kurultai::synthesize::ExtractiveSynthesizer;
use kurultai::types::VisibilityScope;
use kurultai::write_policy::{WriteContext, WriteMode, WriteTransport};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

static N: AtomicU64 = AtomicU64::new(0);

fn store() -> Arc<SqliteVecStore> {
    let dir = std::env::temp_dir().join(format!(
        "kurultai-collections-{}-{}-{}",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or(0),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    Arc::new(SqliteVecStore::open(dir.join("store.db"), 4).unwrap())
}

fn brain(store: Arc<SqliteVecStore>) -> BrainService {
    let embedder: Arc<dyn kurultai::embed::Embedder> = Arc::new(NullEmbedder::new(4));
    BrainService::new(
        store,
        embedder,
        Arc::new(NullReranker::new()),
        Arc::new(ExtractiveSynthesizer::new()),
    )
}

fn prop(name: &str, kind: PropertyType) -> PropertyDef {
    PropertyDef {
        name: name.into(),
        kind,
        options: None,
        relation_collection: None,
    }
}

fn travel_collection() -> Collection {
    let mut status = prop("status", PropertyType::Select);
    status.options = Some(vec!["Visited".into(), "Planned".into()]);
    Collection {
        slug: "travel-places".into(),
        name: "Travel Places".into(),
        description: "Trip tracker places".into(),
        properties: vec![
            prop("city", PropertyType::Text),
            prop("nights", PropertyType::Number),
            status,
            prop("visited_on", PropertyType::Date),
            prop("booked", PropertyType::Checkbox),
        ],
        created_at: String::new(),
        updated_at: String::new(),
    }
}

fn ctx() -> WriteContext {
    WriteContext::solo(WriteTransport::Http)
}

#[tokio::test]
async fn schema_validation_round_trips_and_rejects_bad_schema() {
    let store = store();
    let created = collections::create_collection(store.as_ref(), travel_collection())
        .await
        .unwrap();
    assert_eq!(created.slug, "travel-places");
    assert!(!created.created_at.is_empty());

    assert!(matches!(
        collections::create_collection(store.as_ref(), travel_collection()).await,
        Err(CollectionsError::Conflict(_))
    ));

    let mut bad = travel_collection();
    bad.slug = "Bad Slug".into();
    assert!(matches!(
        collections::create_collection(store.as_ref(), bad).await,
        Err(CollectionsError::Validation(_))
    ));

    let loaded = collections::get_collection(store.as_ref(), "travel-places")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(loaded.properties.len(), 5);
    assert_eq!(loaded.properties[2].options.as_ref().unwrap()[0], "Visited");

    let updated = collections::update_collection(
        store.as_ref(),
        None,
        &ctx(),
        "travel-places",
        CollectionUpdate {
            name: Some("Travel".into()),
            description: None,
            properties: None,
            force: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(updated.name, "Travel");
    assert_eq!(updated.created_at, created.created_at);

    let listed = collections::list_collections(store.as_ref()).await.unwrap();
    assert_eq!(listed.len(), 1);
}

#[tokio::test]
async fn row_upsert_is_idempotent_by_source_id_and_coerces_properties() {
    let store = store();
    collections::create_collection(store.as_ref(), travel_collection())
        .await
        .unwrap();

    let input = RowInput {
        row_id: "warsaw".into(),
        title: "Warsaw".into(),
        properties: serde_json::from_value(json!({
            "city": "Warsaw",
            "nights": "4",
            "status": "Visited",
            "visited_on": "2026-07-01",
            "booked": "yes"
        }))
        .unwrap(),
        content: None,
        tags: Some(vec!["poland".into()]),
        visibility: None,
    };
    let first = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "travel-places",
        input.clone(),
    )
    .await
    .unwrap();
    assert_eq!(first.properties["nights"], json!(4));
    assert_eq!(first.properties["booked"], json!(true));
    assert_eq!(first.visibility, VisibilityScope::Personal);
    assert!(first.tags.contains(&"collection:travel-places".into()));

    let second =
        collections::upsert_row(store.as_ref(), None, &ctx(), None, "travel-places", input)
            .await
            .unwrap();
    assert_eq!(first.atom_id, second.atom_id);

    let changed = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "travel-places",
        RowInput {
            row_id: "warsaw".into(),
            title: "Warsaw".into(),
            properties: serde_json::from_value(json!({
                "city": "Warsaw",
                "nights": 5,
                "status": "Visited",
                "booked": false
            }))
            .unwrap(),
            content: None,
            tags: Some(vec![]),
            visibility: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(changed.row_id, "warsaw");
    assert_eq!(changed.properties["nights"], json!(5));

    let atoms = store
        .list_atoms_by_source("collection:travel-places", 100)
        .await
        .unwrap();
    assert_eq!(
        atoms.len(),
        1,
        "upsert by source_id must not duplicate rows"
    );
    assert_eq!(atoms[0].id, changed.atom_id);
    assert_ne!(atoms[0].id, first.atom_id);

    let bad = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "travel-places",
        RowInput {
            row_id: "warsaw".into(),
            title: "Warsaw".into(),
            properties: serde_json::from_value(json!({"status": "Dropped"})).unwrap(),
            content: None,
            tags: Some(vec![]),
            visibility: None,
        },
    )
    .await;
    assert!(matches!(bad, Err(CollectionsError::Validation(_))));
    let bad_prop = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "travel-places",
        RowInput {
            row_id: "warsaw".into(),
            title: "Warsaw".into(),
            properties: serde_json::from_value(json!({"unknown": "x"})).unwrap(),
            content: None,
            tags: Some(vec![]),
            visibility: None,
        },
    )
    .await;
    assert!(matches!(bad_prop, Err(CollectionsError::Validation(_))));
}

fn row_input(row_id: &str, visibility: &str) -> RowInput {
    RowInput {
        row_id: row_id.into(),
        title: row_id.to_string(),
        properties: serde_json::from_value(json!({"city": row_id})).unwrap(),
        content: None,
        tags: Some(vec![]),
        visibility: Some(visibility.into()),
    }
}

#[tokio::test]
async fn visibility_scope_enforcement_scopes_queries_and_writes() {
    let store = store();
    collections::create_collection(store.as_ref(), travel_collection())
        .await
        .unwrap();

    collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        Some("team-a"),
        "travel-places",
        row_input("private", "personal"),
    )
    .await
    .expect_err("personal rows must not be writable on a shared hub");

    let team_row = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        Some("team-a"),
        "travel-places",
        row_input("team-a-row", "team"),
    )
    .await
    .unwrap();
    collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        Some("team-a"),
        "travel-places",
        row_input("company-row", "company"),
    )
    .await
    .unwrap();
    collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "travel-places",
        row_input("personal-row", "personal"),
    )
    .await
    .unwrap();

    let query = RowQuery::default();
    let team_a = collections::query_rows(
        store.as_ref(),
        "travel-places",
        query.clone(),
        Some("team-a"),
    )
    .await
    .unwrap();
    assert_eq!(team_a.total, 2);
    let ids: Vec<&str> = team_a.rows.iter().map(|r| r.row_id.as_str()).collect();
    assert!(ids.contains(&"team-a-row"));
    assert!(ids.contains(&"company-row"));
    assert!(!ids.contains(&"personal-row"));

    let team_b = collections::query_rows(
        store.as_ref(),
        "travel-places",
        query.clone(),
        Some("team-b"),
    )
    .await
    .unwrap();
    assert_eq!(team_b.total, 1);
    assert_eq!(team_b.rows[0].row_id, "company-row");

    let local = collections::query_rows(store.as_ref(), "travel-places", query, None)
        .await
        .unwrap();
    assert_eq!(local.total, 3);

    assert!(collections::get_row(
        store.as_ref(),
        "travel-places",
        "personal-row",
        Some("team-a")
    )
    .await
    .unwrap()
    .is_none());
    assert!(collections::get_row(
        store.as_ref(),
        "travel-places",
        "team-a-row",
        Some("team-b")
    )
    .await
    .unwrap()
    .is_none());

    let theft = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        Some("team-b"),
        "travel-places",
        RowInput {
            row_id: "team-a-row".into(),
            title: "hijack".into(),
            properties: serde_json::from_value(json!({"city": "x"})).unwrap(),
            content: None,
            tags: Some(vec![]),
            visibility: Some("company".into()),
        },
    )
    .await;
    assert!(matches!(theft, Err(CollectionsError::NotFound(_))));
    assert_eq!(team_row.visibility, VisibilityScope::Team);

    assert!(matches!(
        collections::delete_row(
            store.as_ref(),
            "travel-places",
            "team-a-row",
            Some("team-b")
        )
        .await,
        Err(CollectionsError::NotFound(_))
    ));
    assert!(matches!(
        collections::delete_row(
            store.as_ref(),
            "travel-places",
            "personal-row",
            Some("team-a")
        )
        .await,
        Err(CollectionsError::NotFound(_))
    ));
    assert!(matches!(
        collections::delete_collection(store.as_ref(), "travel-places", true, Some("team-b")).await,
        Err(CollectionsError::Conflict(_))
    ));
    assert!(matches!(
        collections::delete_collection(store.as_ref(), "travel-places", false, None).await,
        Err(CollectionsError::Conflict(_))
    ));
    collections::delete_collection(store.as_ref(), "travel-places", true, None)
        .await
        .unwrap();
    assert!(store
        .list_atoms_by_source("collection:travel-places", 100)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn relation_properties_validate_targets_and_mirror_ontology_links() {
    let store = store();
    collections::create_collection(store.as_ref(), travel_collection())
        .await
        .unwrap();
    let trip = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "travel-places",
        row_input("trip", "personal"),
    )
    .await
    .unwrap();

    let mut trips = travel_collection();
    trips.slug = "trip-stops".into();
    trips.name = "Trip Stops".into();
    let mut parent = prop("parent", PropertyType::Relation);
    parent.relation_collection = Some("travel-places".into());
    trips.properties.push(parent);
    collections::create_collection(store.as_ref(), trips)
        .await
        .unwrap();

    let missing = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "trip-stops",
        RowInput {
            row_id: "stop-1".into(),
            title: "Stop 1".into(),
            properties: serde_json::from_value(json!({"parent": "missing"})).unwrap(),
            content: None,
            tags: Some(vec![]),
            visibility: None,
        },
    )
    .await;
    assert!(matches!(missing, Err(CollectionsError::Validation(_))));

    let stop = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "trip-stops",
        RowInput {
            row_id: "stop-1".into(),
            title: "Stop 1".into(),
            properties: serde_json::from_value(json!({"parent": "trip"})).unwrap(),
            content: None,
            tags: Some(vec![]),
            visibility: None,
        },
    )
    .await
    .unwrap();
    let stop_entity = "ent:collection:trip-stops:stop-1";
    let trip_entity = "ent:collection:travel-places:trip";
    assert_ne!(stop_entity, stop.atom_id);
    let links = store.list_ontology_links(Some(stop_entity)).await.unwrap();
    let outgoing: Vec<_> = links
        .iter()
        .filter(|l| l.from_id == stop_entity && l.id.starts_with("collrel:"))
        .collect();
    assert_eq!(outgoing.len(), 1);
    assert_eq!(outgoing[0].rel.as_str(), "references");
    assert_eq!(outgoing[0].to_id, trip_entity);

    let trip_entity_row = store
        .get_ontology_entity(trip_entity)
        .await
        .unwrap()
        .expect("relation target entity exists");
    assert_eq!(
        trip_entity_row.atom_id.as_deref(),
        Some(trip.atom_id.as_str())
    );

    let sweep = kurultai::sweep::run(
        store.as_ref(),
        &kurultai::memory::TierPolicy::default(),
        false,
        false,
    )
    .await
    .unwrap();
    assert_eq!(sweep.links_pruned, 0);
    assert_eq!(sweep.entities_pruned, 0);
    let links = store.list_ontology_links(Some(stop_entity)).await.unwrap();
    assert_eq!(
        links
            .iter()
            .filter(|l| l.from_id == stop_entity && l.id.starts_with("collrel:"))
            .count(),
        1,
        "nightly prune must keep collection links backed by row entities"
    );

    let trip_updated = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "travel-places",
        RowInput {
            row_id: "trip".into(),
            title: "Trip renamed".into(),
            properties: serde_json::from_value(json!({"city": "Krakow"})).unwrap(),
            content: None,
            tags: Some(vec![]),
            visibility: None,
        },
    )
    .await
    .unwrap();
    assert_ne!(trip_updated.atom_id, trip.atom_id);
    let refreshed = store
        .get_ontology_entity(trip_entity)
        .await
        .unwrap()
        .expect("target entity survives target update");
    assert_eq!(
        refreshed.atom_id.as_deref(),
        Some(trip_updated.atom_id.as_str())
    );
    let links = store.list_ontology_links(Some(stop_entity)).await.unwrap();
    assert!(links
        .iter()
        .any(|l| l.from_id == stop_entity && l.to_id == trip_entity));

    let sweep = kurultai::sweep::run(
        store.as_ref(),
        &kurultai::memory::TierPolicy::default(),
        false,
        false,
    )
    .await
    .unwrap();
    assert_eq!(sweep.links_pruned, 0);
    assert_eq!(sweep.entities_pruned, 0);

    collections::delete_row(store.as_ref(), "travel-places", "trip", None)
        .await
        .unwrap();
    let links = store.list_ontology_links(Some(stop_entity)).await.unwrap();
    assert!(
        links.is_empty(),
        "deleting a target row must remove inbound relation links: {links:?}"
    );
    assert!(store
        .get_ontology_entity(trip_entity)
        .await
        .unwrap()
        .is_none());

    collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "trip-stops",
        RowInput {
            row_id: "stop-1".into(),
            title: "Stop 1".into(),
            properties: serde_json::from_value(json!({"parent": null})).unwrap(),
            content: None,
            tags: Some(vec![]),
            visibility: None,
        },
    )
    .await
    .unwrap();
    let links = store.list_ontology_links(Some(stop_entity)).await.unwrap();
    assert!(links
        .iter()
        .all(|l| !(l.id.starts_with("collrel:") && l.from_id == stop_entity)));
    assert!(store
        .get_ontology_entity(stop_entity)
        .await
        .unwrap()
        .is_none());

    let hidden = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        Some("team-a"),
        "travel-places",
        RowInput {
            row_id: "team-a-secret".into(),
            title: "Secret".into(),
            properties: serde_json::from_value(json!({"city": "Oslo"})).unwrap(),
            content: None,
            tags: Some(vec![]),
            visibility: Some("team".into()),
        },
    )
    .await
    .unwrap();
    let hidden_ref = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        Some("team-b"),
        "trip-stops",
        RowInput {
            row_id: "stop-hidden".into(),
            title: "Hidden ref".into(),
            properties: serde_json::from_value(json!({"parent": hidden.row_id})).unwrap(),
            content: None,
            tags: Some(vec![]),
            visibility: Some("team".into()),
        },
    )
    .await;
    assert!(matches!(hidden_ref, Err(CollectionsError::Validation(_))));
}

#[tokio::test]
async fn query_filters_and_sorts_rows() {
    let store = store();
    collections::create_collection(store.as_ref(), travel_collection())
        .await
        .unwrap();
    for (id, city, nights, status) in [
        ("a", "Warsaw", 2, "Visited"),
        ("b", "Krakow", 5, "Planned"),
        ("c", "Gdansk", 3, "Visited"),
    ] {
        collections::upsert_row(
            store.as_ref(),
            None,
            &ctx(),
            None,
            "travel-places",
            RowInput {
                row_id: id.into(),
                title: city.into(),
                properties: serde_json::from_value(json!({
                    "city": city, "nights": nights, "status": status
                }))
                .unwrap(),
                content: None,
                tags: Some(vec![]),
                visibility: None,
            },
        )
        .await
        .unwrap();
    }

    let result = collections::query_rows(
        store.as_ref(),
        "travel-places",
        RowQuery {
            limit: Some(1),
            filters: vec![
                RowFilter {
                    property: "status".into(),
                    op: Some("eq".into()),
                    value: json!("Visited"),
                },
                RowFilter {
                    property: "nights".into(),
                    op: Some("gte".into()),
                    value: json!(3),
                },
            ],
            sort_by: Some("nights".into()),
            sort_dir: Some("desc".into()),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(result.total, 1);
    assert_eq!(result.rows[0].row_id, "c");
    assert_eq!(result.rows[0].title, "Gdansk");

    let unknown = collections::query_rows(
        store.as_ref(),
        "travel-places",
        RowQuery {
            filters: vec![RowFilter {
                property: "nope".into(),
                op: None,
                value: json!(1),
            }],
            ..Default::default()
        },
        None,
    )
    .await;
    assert!(matches!(unknown, Err(CollectionsError::Validation(_))));

    let mut empty = travel_collection();
    empty.slug = "empty-places".into();
    collections::create_collection(store.as_ref(), empty)
        .await
        .unwrap();
    let bad_op = collections::query_rows(
        store.as_ref(),
        "empty-places",
        RowQuery {
            filters: vec![RowFilter {
                property: "city".into(),
                op: Some("bogus".into()),
                value: json!("x"),
            }],
            ..Default::default()
        },
        None,
    )
    .await;
    assert!(matches!(bad_op, Err(CollectionsError::Validation(_))));
}

#[tokio::test]
async fn partial_upsert_preserves_unspecified_fields_and_null_clears() {
    let store = store();
    collections::create_collection(store.as_ref(), travel_collection())
        .await
        .unwrap();
    let created = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "travel-places",
        RowInput {
            row_id: "warsaw".into(),
            title: "Warsaw".into(),
            properties: serde_json::from_value(json!({
                "city": "Warsaw",
                "nights": 4,
                "status": "Visited"
            }))
            .unwrap(),
            content: Some("custom trip notes".into()),
            tags: Some(vec!["poland".into()]),
            visibility: None,
        },
    )
    .await
    .unwrap();

    let partial = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "travel-places",
        RowInput {
            row_id: "warsaw".into(),
            title: String::new(),
            properties: serde_json::from_value(json!({
                "status": "Planned",
                "nights": null
            }))
            .unwrap(),
            content: None,
            tags: None,
            visibility: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(partial.title, created.title);
    assert_eq!(partial.properties["city"], json!("Warsaw"));
    assert_eq!(partial.properties["status"], json!("Planned"));
    assert!(!partial.properties.contains_key("nights"));
    assert_eq!(partial.content, "custom trip notes");
    assert!(partial.tags.contains(&"poland".into()));
    assert!(partial.tags.contains(&"collection:travel-places".into()));

    let cleared = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "travel-places",
        RowInput {
            row_id: "warsaw".into(),
            title: String::new(),
            properties: serde_json::Map::new(),
            content: None,
            tags: Some(vec![]),
            visibility: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(cleared.tags, vec!["collection:travel-places".to_string()]);
    assert_eq!(cleared.content, "custom trip notes");
}

fn krakow_row(title: &str, props: Value) -> RowInput {
    RowInput {
        row_id: "krakow".into(),
        title: title.into(),
        properties: serde_json::from_value(props).unwrap(),
        content: None,
        tags: None,
        visibility: None,
    }
}

async fn store_with_krakow() -> Arc<SqliteVecStore> {
    let store = store();
    collections::create_collection(store.as_ref(), travel_collection())
        .await
        .unwrap();
    collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "travel-places",
        krakow_row("Krakow", json!({"city": "Krakow", "status": "Visited"})),
    )
    .await
    .unwrap();
    store
}

async fn patch_properties(
    store: &SqliteVecStore,
    properties: Vec<PropertyDef>,
    force: bool,
) -> Result<Collection, CollectionsError> {
    collections::update_collection(
        store,
        None,
        &ctx(),
        "travel-places",
        CollectionUpdate {
            properties: Some(properties),
            force,
            ..Default::default()
        },
    )
    .await
}

fn status_options(options: &[&str]) -> Vec<PropertyDef> {
    let mut properties = travel_collection().properties;
    for p in &mut properties {
        if p.name == "status" {
            p.options = Some(options.iter().map(|o| o.to_string()).collect());
        }
    }
    properties
}

async fn krakow(store: &SqliteVecStore) -> kurultai::collections::Row {
    collections::get_row(store, "travel-places", "krakow", None)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn narrowing_select_options_in_use_is_rejected_without_force() {
    let store = store_with_krakow().await;
    let err = patch_properties(store.as_ref(), status_options(&["Planned"]), false)
        .await
        .unwrap_err();
    assert!(matches!(err, CollectionsError::Conflict(_)), "{err}");
    let message = err.to_string();
    assert!(message.contains("1 row(s)"), "{message}");
    assert!(message.contains("row 'krakow': status"), "{message}");
    assert!(message.contains("force=true"), "{message}");

    let schema = collections::get_collection(store.as_ref(), "travel-places")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(schema.properties, travel_collection().properties);
    assert_eq!(
        krakow(store.as_ref()).await.properties["status"],
        json!("Visited")
    );
}

#[tokio::test]
async fn forced_narrowing_drops_only_the_conflicting_values() {
    let store = store_with_krakow().await;
    patch_properties(store.as_ref(), status_options(&["Planned"]), true)
        .await
        .unwrap();
    let row = krakow(store.as_ref()).await;
    assert!(!row.properties.contains_key("status"));
    assert_eq!(row.properties["city"], json!("Krakow"));
    assert!(!row.content.contains("Visited"), "{}", row.content);

    let renamed = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "travel-places",
        krakow_row("Krakow old town", json!({})),
    )
    .await
    .unwrap();
    assert_eq!(renamed.title, "Krakow old town");
    assert_eq!(renamed.properties["city"], json!("Krakow"));
}

#[tokio::test]
async fn removing_a_property_in_use_requires_force() {
    let store = store_with_krakow().await;
    let mut without_status = travel_collection().properties;
    without_status.retain(|p| p.name != "status");

    let err = patch_properties(store.as_ref(), without_status.clone(), false)
        .await
        .unwrap_err();
    assert!(matches!(err, CollectionsError::Conflict(_)), "{err}");
    assert!(err.to_string().contains("property removed"), "{err}");

    patch_properties(store.as_ref(), without_status, true)
        .await
        .unwrap();
    let row = krakow(store.as_ref()).await;
    assert!(!row.properties.contains_key("status"));
    assert_eq!(row.properties["city"], json!("Krakow"));
    assert!(!row.content.contains("status"), "{}", row.content);
}

#[tokio::test]
async fn widening_a_schema_with_rows_needs_no_force() {
    let store = store_with_krakow().await;
    let mut widened = status_options(&["Visited", "Planned", "Dropped"]);
    widened.push(prop("notes", PropertyType::Text));
    patch_properties(store.as_ref(), widened, false)
        .await
        .unwrap();
    assert_eq!(
        krakow(store.as_ref()).await.properties["status"],
        json!("Visited")
    );
}

#[tokio::test]
async fn row_edit_with_an_invalid_value_is_rejected() {
    let store = store_with_krakow().await;
    let rejected = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "travel-places",
        krakow_row("", json!({"status": "Nope"})),
    )
    .await;
    assert!(matches!(rejected, Err(CollectionsError::Validation(_))));
}

#[tokio::test]
async fn contained_agent_writes_quarantine_and_cannot_replace_trusted_rows() {
    let store = store();
    collections::create_collection(store.as_ref(), travel_collection())
        .await
        .unwrap();
    let trusted = collections::upsert_row(
        store.as_ref(),
        None,
        &ctx(),
        None,
        "travel-places",
        row_input("trusted-row", "personal"),
    )
    .await
    .unwrap();
    assert_eq!(trusted.trust_lane, kurultai::types::TrustLane::Trusted);

    let mut contained = WriteContext::solo(WriteTransport::Mcp);
    contained.mode = WriteMode::SharedClosed;
    let overwrite = collections::upsert_row(
        store.as_ref(),
        None,
        &contained,
        None,
        "travel-places",
        RowInput {
            row_id: "trusted-row".into(),
            title: "hijack".into(),
            properties: serde_json::from_value(json!({"city": "x"})).unwrap(),
            content: None,
            tags: None,
            visibility: None,
        },
    )
    .await;
    assert!(matches!(overwrite, Err(CollectionsError::Conflict(_))));
    let unchanged = collections::get_row(store.as_ref(), "travel-places", "trusted-row", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(unchanged.atom_id, trusted.atom_id);
    assert_eq!(unchanged.trust_lane, kurultai::types::TrustLane::Trusted);

    let quarantined = collections::upsert_row(
        store.as_ref(),
        None,
        &contained,
        None,
        "travel-places",
        row_input("agent-row", "personal"),
    )
    .await
    .unwrap();
    assert_eq!(
        quarantined.trust_lane,
        kurultai::types::TrustLane::Quarantine
    );
    assert_eq!(
        quarantined.quarantine_reason.as_deref(),
        Some(kurultai::write_policy::CONTAINED_REASON)
    );
}

#[tokio::test]
async fn concurrent_row_upserts_keep_one_live_atom_and_schema_patches_do_not_lose_fields() {
    let store = store();
    collections::create_collection(store.as_ref(), travel_collection())
        .await
        .unwrap();
    let first = RowInput {
        row_id: "race".into(),
        title: "First".into(),
        properties: serde_json::from_value(json!({"city": "Warsaw"})).unwrap(),
        content: None,
        tags: None,
        visibility: None,
    };
    let second = RowInput {
        title: "Second".into(),
        ..first.clone()
    };
    let write_ctx = ctx();
    let (a, b) = tokio::join!(
        collections::upsert_row(
            store.as_ref(),
            None,
            &write_ctx,
            None,
            "travel-places",
            first
        ),
        collections::upsert_row(
            store.as_ref(),
            None,
            &write_ctx,
            None,
            "travel-places",
            second
        )
    );
    a.unwrap();
    b.unwrap();
    let atoms = store
        .list_atoms_by_source("collection:travel-places", 100)
        .await
        .unwrap();
    assert_eq!(
        atoms.len(),
        1,
        "concurrent upserts must not duplicate row atoms"
    );

    let (rename, describe) = tokio::join!(
        collections::update_collection(
            store.as_ref(),
            None,
            &write_ctx,
            "travel-places",
            CollectionUpdate {
                name: Some("Renamed".into()),
                description: None,
                properties: None,
                force: false,
            }
        ),
        collections::update_collection(
            store.as_ref(),
            None,
            &write_ctx,
            "travel-places",
            CollectionUpdate {
                name: None,
                description: Some("Updated description".into()),
                properties: None,
                force: false,
            }
        )
    );
    rename.unwrap();
    describe.unwrap();
    let final_schema = collections::get_collection(store.as_ref(), "travel-places")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(final_schema.name, "Renamed");
    assert_eq!(final_schema.description, "Updated description");
}

#[tokio::test]
async fn sweep_dedupe_skips_collection_rows() {
    let store = store();
    collections::create_collection(store.as_ref(), travel_collection())
        .await
        .unwrap();
    for id in ["dup-a", "dup-b"] {
        collections::upsert_row(
            store.as_ref(),
            None,
            &ctx(),
            None,
            "travel-places",
            RowInput {
                row_id: id.into(),
                title: "Same Title".into(),
                properties: serde_json::from_value(json!({"city": "Warsaw", "nights": 2})).unwrap(),
                content: None,
                tags: None,
                visibility: None,
            },
        )
        .await
        .unwrap();
    }
    let report = kurultai::sweep::run(
        store.as_ref(),
        &kurultai::memory::TierPolicy::default(),
        false,
        false,
    )
    .await
    .unwrap();
    assert_eq!(report.dup_groups, 0);
    assert_eq!(report.dup_atoms_merged, 0);
    let query = collections::query_rows(store.as_ref(), "travel-places", RowQuery::default(), None)
        .await
        .unwrap();
    assert_eq!(query.total, 2);
    assert!(query.rows.iter().all(|r| r.superseded_at.is_none()));
}

#[tokio::test]
async fn collection_write_routes_use_shared_closed_guard_and_store_errors_are_unsupported() {
    use kurultai::http::write_route_decision;
    use kurultai::http::WriteRouteDecision;

    for path in [
        "/api/collections",
        "/api/collections/travel-places",
        "/api/collections/travel-places/rows",
        "/api/collections/travel-places/rows/warsaw",
    ] {
        assert_eq!(
            write_route_decision(&Method::POST, path, WriteMode::SharedClosed, None, None),
            WriteRouteDecision::NoTokenConfigured,
            "{path}"
        );
        assert_eq!(
            write_route_decision(
                &Method::POST,
                path,
                WriteMode::SharedClosed,
                Some("operator-token"),
                None
            ),
            WriteRouteDecision::Unauthorized,
            "{path}"
        );
        assert_eq!(
            write_route_decision(
                &Method::POST,
                path,
                WriteMode::SharedClosed,
                Some("operator-token"),
                Some("operator-token")
            ),
            WriteRouteDecision::Allow,
            "{path}"
        );
    }
    assert_eq!(
        write_route_decision(
            &Method::DELETE,
            "/api/collections/travel-places",
            WriteMode::Solo,
            None,
            None
        ),
        WriteRouteDecision::Allow
    );
    let unsupported = CollectionsError::from(kurultai::error::KurultaiError::Store(
        "collections are not supported on this store".into(),
    ));
    assert!(matches!(unsupported, CollectionsError::Unsupported(_)));
}

async fn send(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let req = Request::builder().method(method).uri(uri);
    let req = match body {
        Some(b) => req
            .header("content-type", "application/json")
            .body(Body::from(b.to_string()))
            .unwrap(),
        None => req.body(Body::empty()).unwrap(),
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

#[tokio::test]
async fn http_routes_cover_collection_and_row_crud() {
    let store = store();
    let brain = brain(Arc::clone(&store));
    let app = build_app(brain, Arc::new(DaemonStatus::default()), HubGate::default());

    let (status, created) = send(
        &app,
        Method::POST,
        "/api/collections",
        Some(serde_json::to_value(travel_collection()).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["slug"], "travel-places");

    let (status, listed) = send(&app, Method::GET, "/api/collections", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["collections"].as_array().unwrap().len(), 1);

    let (status, row) = send(
        &app,
        Method::POST,
        "/api/collections/travel-places/rows",
        Some(json!({
            "row_id": "warsaw",
            "title": "Warsaw",
            "properties": {"city": "Warsaw", "nights": "2", "status": "Visited"}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{row}");
    assert_eq!(row["properties"]["nights"], json!(2));
    assert_eq!(row["row_id"], "warsaw");

    let (status, got) = send(
        &app,
        Method::GET,
        "/api/collections/travel-places/rows/warsaw",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(got["atom_id"], row["atom_id"]);

    let (status, query) = send(
        &app,
        Method::GET,
        "/api/collections/travel-places/rows?sort_by=row_id&limit=10",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{query}");
    assert_eq!(query["total"], 1);

    let (status, bad) = send(
        &app,
        Method::POST,
        "/api/collections/travel-places/rows",
        Some(json!({"row_id": "x", "title": "X", "properties": {"status": "Nope"}})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");

    let (status, patched) = send(
        &app,
        Method::PATCH,
        "/api/collections/travel-places",
        Some(json!({"description": "updated"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{patched}");
    assert_eq!(patched["description"], "updated");

    let mut narrowed = travel_collection().properties;
    narrowed.retain(|p| p.name != "status");
    let (status, narrowing) = send(
        &app,
        Method::PATCH,
        "/api/collections/travel-places",
        Some(json!({"properties": narrowed})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{narrowing}");

    let (status, conflict) =
        send(&app, Method::DELETE, "/api/collections/travel-places", None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");

    let (status, deleted_row) = send(
        &app,
        Method::DELETE,
        "/api/collections/travel-places/rows/warsaw",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{deleted_row}");

    let (status, deleted) =
        send(&app, Method::DELETE, "/api/collections/travel-places", None).await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    let (status, missing) = send(&app, Method::GET, "/api/collections/travel-places", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
}

async fn mcp_call(brain: &BrainService, surface: ToolSurface, name: &str, args: Value) -> Value {
    handle_message(
        brain,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": name, "arguments": args}
        }),
        surface,
    )
    .await
    .unwrap()
    .expect("response")
}

#[tokio::test]
async fn mcp_tools_list_upsert_and_query_rows_with_readonly_gate() {
    let store = store();
    collections::create_collection(store.as_ref(), travel_collection())
        .await
        .unwrap();
    let brain = brain(Arc::clone(&store));

    let listed = mcp_call(&brain, ToolSurface::Full, "collection_list", json!({})).await;
    let schemas: Value =
        serde_json::from_str(listed["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(schemas[0]["slug"], "travel-places");

    let upserted = mcp_call(
        &brain,
        ToolSurface::Full,
        "row_upsert",
        json!({
            "collection": "travel-places",
            "row_id": "warsaw",
            "title": "Warsaw",
            "properties": {"city": "Warsaw", "nights": "2", "status": "Visited"}
        }),
    )
    .await;
    let row: Value =
        serde_json::from_str(upserted["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(row["row_id"], "warsaw");

    let queried = mcp_call(
        &brain,
        ToolSurface::ReadOnly,
        "collection_query",
        json!({"collection": "travel-places", "filters": [{"property": "nights", "op": "gte", "value": 2}]}),
    )
    .await;
    let result: Value =
        serde_json::from_str(queried["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(result["total"], 1);

    let rejected = mcp_call(
        &brain,
        ToolSurface::ReadOnly,
        "row_upsert",
        json!({"collection": "travel-places", "row_id": "x", "title": "X"}),
    )
    .await;
    assert!(rejected["error"]["message"]
        .as_str()
        .unwrap_or("")
        .contains("read-only"));
}

#[tokio::test]
async fn forced_cleanup_keeps_quarantined_rows_quarantined() {
    let store = store();
    collections::create_collection(store.as_ref(), travel_collection())
        .await
        .unwrap();
    let mut contained = WriteContext::solo(WriteTransport::Mcp);
    contained.mode = WriteMode::SharedClosed;
    collections::upsert_row(
        store.as_ref(),
        None,
        &contained,
        None,
        "travel-places",
        krakow_row("Krakow", json!({"status": "Visited"})),
    )
    .await
    .unwrap();

    patch_properties(store.as_ref(), status_options(&["Planned"]), true)
        .await
        .unwrap();
    let row = krakow(store.as_ref()).await;
    assert!(!row.properties.contains_key("status"));
    assert_eq!(row.trust_lane, kurultai::types::TrustLane::Quarantine);
}

#[tokio::test]
async fn retyping_to_a_relation_with_missing_targets_is_rejected() {
    let store = store_with_krakow().await;
    let mut retyped = travel_collection().properties;
    for p in &mut retyped {
        if p.name == "city" {
            p.kind = PropertyType::Relation;
            p.relation_collection = Some("travel-places".into());
        }
    }
    let err = patch_properties(store.as_ref(), retyped, false)
        .await
        .unwrap_err();
    assert!(matches!(err, CollectionsError::Conflict(_)), "{err}");
    assert!(err.to_string().contains("no row 'Krakow'"), "{err}");
}
