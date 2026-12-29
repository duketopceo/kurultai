//! Phase 4: Dayflow fixture index → FTS hit.

use kurultai::connectors::dayflow::DayflowConnector;
use kurultai::connectors::Connector;
use kurultai::embed::{Embedder, NullEmbedder};
use kurultai::mcp::interface::AgentRead;
use kurultai::mcp::BrainService;
use kurultai::pipeline::IndexPipeline;
use kurultai::rerank::NullReranker;
use kurultai::store::{SqliteVecStore, Store};
use kurultai::synthesize::ExtractiveSynthesizer;
use kurultai::types::{SourceConfig, SourceKind};
use rusqlite::Connection;
use std::collections::HashMap;
use std::sync::Arc;

fn dayflow_fixture_db() -> std::path::PathBuf {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chunks.sqlite");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE timeline_cards (
            id INTEGER PRIMARY KEY,
            start TEXT NOT NULL,
            end TEXT NOT NULL,
            start_ts INTEGER,
            end_ts INTEGER,
            day DATE NOT NULL,
            title TEXT NOT NULL,
            summary TEXT,
            category TEXT NOT NULL,
            subcategory TEXT,
            detailed_summary TEXT,
            metadata TEXT,
            is_deleted INTEGER NOT NULL DEFAULT 0
        );
        INSERT INTO timeline_cards
          (id, start, end, start_ts, day, title, summary, category, detailed_summary)
        VALUES
          (7, '1:00 PM', '2:00 PM', 1700000000, '2023-11-14',
           'Dayflow CI debug', 'summary', 'Work',
           'KNOWN_DAYFLOW_PHRASE_88 fixed the pipeline with enough detail for the quality gate');",
    )
    .unwrap();
    // Keep dir alive
    std::mem::forget(dir);
    path
}

#[tokio::test]
async fn phase4_dayflow_index_searchable() {
    let db_path = dayflow_fixture_db();
    let store_dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteVecStore::open(store_dir.path().join("store.db"), 4).unwrap());
    let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
    let pipeline = IndexPipeline::new(Arc::clone(&store) as Arc<dyn Store>, Arc::clone(&embedder));

    let mut connector = DayflowConnector::new();
    let mut extra = HashMap::new();
    extra.insert("db_path".into(), db_path.to_string_lossy().into_owned());
    connector
        .init(&SourceConfig {
            name: "activity".into(),
            kind: SourceKind::Dayflow,
            enabled: true,
            poll_interval_secs: 60,
            extra,
        })
        .await
        .unwrap();
    pipeline
        .index_connector("activity", &connector, true)
        .await
        .unwrap();

    let brain = BrainService::new(
        store,
        embedder,
        Arc::new(NullReranker::new()),
        Arc::new(ExtractiveSynthesizer::new()),
    );
    let hits = brain.search("KNOWN_DAYFLOW_PHRASE_88", 5).await.unwrap();
    assert!(!hits.is_empty());
    assert!(hits.iter().any(|h| h.atom.source == "activity"));
}

#[tokio::test]
async fn phase4_github_index_searchable() {
    use kurultai::connectors::github::GitHubConnector;

    let store_dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteVecStore::open(store_dir.path().join("store.db"), 4).unwrap());
    let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
    let pipeline = IndexPipeline::new(Arc::clone(&store) as Arc<dyn Store>, Arc::clone(&embedder));

    let root = format!("{}/tests/fixtures/code_repo", env!("CARGO_MANIFEST_DIR"));
    let mut connector = GitHubConnector::new();
    connector
        .init(&SourceConfig {
            name: "pace".into(),
            kind: SourceKind::GitHub,
            enabled: true,
            poll_interval_secs: 60,
            extra: HashMap::from([("root_path".into(), root)]),
        })
        .await
        .unwrap();
    pipeline
        .index_connector("pace", &connector, true)
        .await
        .unwrap();

    let brain = BrainService::new(
        store,
        embedder,
        Arc::new(NullReranker::new()),
        Arc::new(ExtractiveSynthesizer::new()),
    );
    let hits = brain.search("KNOWN_GITHUB_PHRASE_42", 5).await.unwrap();
    assert!(!hits.is_empty());
    assert!(hits.iter().any(|h| h.atom.source == "pace"));
    assert!(!hits
        .iter()
        .any(|h| h.atom.content.contains("SHOULD_NOT_INDEX_NODE_MODULES")));
}

#[tokio::test]
async fn repo_allowlist_full_reindex_prunes_excluded_and_bad_list_keeps_atoms() {
    use kurultai::connectors::github::GitHubConnector;

    let root = tempfile::tempdir().unwrap();
    for repo in ["o/kept", "o/stale"] {
        let dir = root.path().join(repo);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("notes.md"),
            format!(
                "# {repo}\n\nPROSE_ALLOWLIST_MARKER this checkout describes {repo}\n\
                 with enough detail to pass the quality gate.\n"
            ),
        )
        .unwrap();
    }

    let store_dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteVecStore::open(store_dir.path().join("store.db"), 4).unwrap());
    let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
    let pipeline = IndexPipeline::new(Arc::clone(&store) as Arc<dyn Store>, embedder);

    let index = |repos: Option<&'static str>| {
        let mut extra = HashMap::new();
        extra.insert(
            "root_path".into(),
            root.path().to_string_lossy().into_owned(),
        );
        if let Some(repos) = repos {
            extra.insert("repos".to_string(), repos.to_string());
        }
        let config = SourceConfig {
            name: "repos".into(),
            kind: SourceKind::GitHub,
            enabled: true,
            poll_interval_secs: 60,
            extra,
        };
        let pipeline = &pipeline;
        async move {
            let mut connector = GitHubConnector::new();
            connector.init(&config).await?;
            pipeline.index_connector("repos", &connector, true).await
        }
    };

    index(None).await.unwrap();
    assert_eq!(store.count().await.unwrap(), 2);

    index(Some("o/kept")).await.unwrap();
    assert_eq!(store.count().await.unwrap(), 1);

    let err = index(Some("o/typo")).await.unwrap_err();
    assert!(err.to_string().contains("matches no directory"), "{err}");
    assert_eq!(
        store.count().await.unwrap(),
        1,
        "refusal must delete nothing"
    );
}
