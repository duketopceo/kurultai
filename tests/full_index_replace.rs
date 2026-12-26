//! A full index swaps a source in one step (#622). Every scenario runs against
//! SQLite, and against Postgres when `KURULTAI_TEST_DATABASE_URL` is set.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use kurultai::connectors::github::GitHubConnector;
use kurultai::connectors::inbox::InboxConnector;
use kurultai::connectors::json::JsonConnector;
use kurultai::connectors::markdown::MarkdownConnector;
use kurultai::connectors::pond::PondConnector;
use kurultai::connectors::{Connector, Listing};
use kurultai::embed::{Embedder, NullEmbedder};
use kurultai::hashutil::sha256_hex;
use kurultai::pipeline::IndexPipeline;
use kurultai::store::{SearchFilter, SqliteVecStore, Store};
use kurultai::types::{KnowledgeAtom, SourceConfig, SourceKind, TrustLane, VisibilityScope};
use kurultai::Result;

struct Backend {
    store: Arc<dyn Store>,
    /// Unique per run: the Postgres database is shared between tests.
    tag: String,
    _dir: tempfile::TempDir,
}

impl Backend {
    fn source(&self) -> String {
        format!("src{}", self.tag)
    }

    fn atom(&self, name: &str) -> KnowledgeAtom {
        let source = self.source();
        let mut atom = KnowledgeAtom {
            id: format!("{source}:{name}"),
            source_id: name.into(),
            title: name.into(),
            content: format!(
                "{name} {tag} operational notes about deployments, migrations, rollbacks, \
                 checksums and verification steps for the cluster.",
                tag = self.tag
            ),
            source,
            tags: vec!["ops".into()],
            visibility: VisibilityScope::Team,
            ..Default::default()
        };
        atom.metadata.insert("team_id".into(), "team-test".into());
        atom
    }

    async fn count(&self) -> usize {
        self.store
            .count_atoms_by_source(&self.source())
            .await
            .unwrap()
    }

    async fn get(&self, name: &str) -> Option<KnowledgeAtom> {
        self.store.get(&self.atom(name).id).await.unwrap()
    }

    /// The row, its full-text entry and its vector are all still there.
    async fn assert_searchable(&self, name: &str) {
        let atom = self.atom(name);
        let hits = self
            .store
            .fts_search_ids(&format!("{name} {}", self.tag), 10, SearchFilter::default())
            .await
            .unwrap();
        assert!(hits.iter().any(|h| h.0 == atom.id), "fts lost {name}");
        assert!(
            self.store
                .has_fresh_embedding(&atom.id, &sha256_hex(&atom.content))
                .await
                .unwrap(),
            "vector lost for {name}"
        );
    }

    async fn index(
        &self,
        connector: &dyn Connector,
        embedder: Arc<dyn Embedder>,
    ) -> Result<kurultai::pipeline::IndexStats> {
        IndexPipeline::new(Arc::clone(&self.store), embedder)
            .index_connector(&self.source(), connector, true)
            .await
    }

    async fn full(&self, listing: Listing, names: &[&str]) {
        let atoms = names.iter().map(|n| self.atom(n)).collect();
        self.index(&Fixed(listing, atoms), Arc::new(Vectors::default()))
            .await
            .unwrap();
    }
}

async fn backends() -> Vec<Backend> {
    let tag = |prefix: &str| {
        let nanos = chrono::Utc::now().timestamp_nanos_opt().unwrap();
        format!("{prefix}{nanos}")
    };
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap();
    #[allow(unused_mut)]
    let mut out = vec![Backend {
        store: Arc::new(store),
        tag: tag("lite"),
        _dir: dir,
    }];
    #[cfg(feature = "postgres")]
    match std::env::var("KURULTAI_TEST_DATABASE_URL") {
        Ok(url) if !url.is_empty() => out.push(Backend {
            store: Arc::new(
                kurultai::store::postgres::PostgresStore::connect(&url, 4)
                    .await
                    .expect("connect postgres"),
            ),
            tag: tag("pg"),
            _dir: tempfile::tempdir().unwrap(),
        }),
        _ => assert!(
            std::env::var("CI").is_err(),
            "KURULTAI_TEST_DATABASE_URL must be set in CI for --features postgres tests"
        ),
    }
    out
}

struct Fixed(Listing, Vec<KnowledgeAtom>);

#[async_trait]
impl Connector for Fixed {
    fn name(&self) -> &str {
        "fixed"
    }
    async fn init(&mut self, _config: &SourceConfig) -> Result<()> {
        Ok(())
    }
    async fn poll(&self) -> Result<Vec<KnowledgeAtom>> {
        Ok(self.1.clone())
    }
    async fn full_sync(&self) -> Result<Vec<KnowledgeAtom>> {
        Ok(self.1.clone())
    }
    fn listing(&self) -> Listing {
        self.0
    }
}

/// A live embedder that can fail, return a wrong dimension for one text (so
/// the store rejects the write), or look at the store while the index runs.
#[derive(Default)]
struct Vectors {
    fail: bool,
    bad_dim_for: Option<&'static str>,
    probe: Option<(Arc<dyn Store>, String, Mutex<usize>)>,
}

#[async_trait]
impl Embedder for Vectors {
    fn name(&self) -> &str {
        "vectors"
    }
    fn dim(&self) -> usize {
        4
    }
    fn is_live(&self) -> bool {
        true
    }
    async fn embed(&self, text: &str) -> Result<Vec<f32>> {
        Ok(self.embed_batch(&[text]).await?.remove(0))
    }
    async fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        if self.fail {
            return Err(kurultai::KurultaiError::Embed("embedder down".into()));
        }
        if let Some((store, source, seen)) = &self.probe {
            *seen.lock().unwrap() = store.count_atoms_by_source(source).await?;
        }
        Ok(texts
            .iter()
            .map(|t| match self.bad_dim_for {
                Some(bad) if t.starts_with(bad) => vec![1.0; 3],
                _ => vec![1.0, 0.0, 0.0, 0.0],
            })
            .collect())
    }
}

#[tokio::test]
async fn full_index_replaces_the_source() {
    for b in backends().await {
        b.full(Listing::Complete, &["alpha", "bravo"]).await;
        b.full(Listing::Complete, &["bravo", "charlie"]).await;
        assert_eq!(b.count().await, 2);
        assert!(b.get("alpha").await.is_none());
        let gone = b
            .store
            .fts_search_ids(&format!("alpha {}", b.tag), 10, SearchFilter::default())
            .await
            .unwrap();
        assert!(gone.is_empty(), "{gone:?}");
        b.assert_searchable("bravo").await;
        b.assert_searchable("charlie").await;
    }
}

#[tokio::test]
async fn old_rows_stay_readable_while_embedding() {
    for b in backends().await {
        b.full(Listing::Complete, &["alpha", "bravo"]).await;
        let probe = Arc::new(Vectors {
            probe: Some((Arc::clone(&b.store), b.source(), Mutex::new(0))),
            ..Default::default()
        });
        let next = Fixed(Listing::Complete, vec![b.atom("charlie")]);
        b.index(&next, probe.clone()).await.unwrap();
        assert_eq!(*probe.probe.as_ref().unwrap().2.lock().unwrap(), 2);
        assert_eq!(b.count().await, 1);
    }
}

#[tokio::test]
async fn failing_embedder_leaves_the_source_untouched() {
    for b in backends().await {
        b.full(Listing::Complete, &["alpha", "bravo"]).await;
        let next = Fixed(Listing::Complete, vec![b.atom("charlie")]);
        let embedder = Arc::new(Vectors {
            fail: true,
            ..Default::default()
        });
        assert!(b.index(&next, embedder).await.is_err());
        assert_eq!(b.count().await, 2);
        b.assert_searchable("alpha").await;
        b.assert_searchable("bravo").await;
    }
}

#[tokio::test]
async fn failing_write_rolls_the_whole_swap_back() {
    for b in backends().await {
        b.full(Listing::Complete, &["alpha", "bravo"]).await;
        // `charlie` is written first, `delta` is rejected.
        let next = Fixed(Listing::Complete, vec![b.atom("charlie"), b.atom("delta")]);
        let embedder = Arc::new(Vectors {
            bad_dim_for: Some("delta"),
            ..Default::default()
        });
        let err = b.index(&next, embedder).await.unwrap_err().to_string();
        assert!(err.contains("replace_source"), "{err}");
        assert_eq!(b.count().await, 2);
        assert!(b.get("charlie").await.is_none());
        b.assert_searchable("alpha").await;
        b.assert_searchable("bravo").await;
    }
}

#[tokio::test]
async fn empty_full_sync_is_refused() {
    for b in backends().await {
        let empty = Fixed(Listing::Complete, vec![]);
        // Nothing stored: an empty source is not an error.
        b.index(&empty, Arc::new(Vectors::default())).await.unwrap();
        b.full(Listing::Complete, &["alpha"]).await;
        let err = b
            .index(&empty, Arc::new(Vectors::default()))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("refusing to empty"), "{err}");
        assert_eq!(b.count().await, 1);
        b.assert_searchable("alpha").await;
    }
}

#[tokio::test]
async fn partial_listing_keeps_history() {
    for b in backends().await {
        b.full(Listing::Partial, &["alpha", "bravo"]).await;
        b.full(Listing::Partial, &["charlie"]).await;
        b.full(Listing::Partial, &[]).await;
        assert_eq!(b.count().await, 3);
        b.assert_searchable("alpha").await;
    }
}

#[tokio::test]
async fn unchanged_atoms_are_not_their_own_duplicates() {
    for listing in [Listing::Complete, Listing::Partial] {
        for b in backends().await {
            let mut twin = b.atom("twin");
            twin.content = b.atom("alpha").content;
            let atoms = vec![b.atom("alpha"), twin.clone()];
            // Both listing orders must keep the same copy trusted.
            let reversed: Vec<_> = atoms.iter().rev().cloned().collect();
            for run in [atoms.clone(), reversed, atoms] {
                b.index(&Fixed(listing, run), Arc::new(Vectors::default()))
                    .await
                    .unwrap();
                let kept = b.get("alpha").await.unwrap();
                assert_eq!(kept.trust_lane, TrustLane::Trusted, "{listing:?}");
                let copy = b.store.get(&twin.id).await.unwrap().unwrap();
                assert_eq!(copy.trust_lane, TrustLane::Quarantine, "{listing:?}");
            }
        }
    }
}

#[tokio::test]
async fn renamed_document_is_trusted() {
    for b in backends().await {
        b.full(Listing::Complete, &["alpha"]).await;
        let mut moved = b.atom("moved");
        moved.content = b.atom("alpha").content;
        let next = Fixed(Listing::Complete, vec![moved.clone()]);
        b.index(&next, Arc::new(Vectors::default())).await.unwrap();
        let stored = b.store.get(&moved.id).await.unwrap().unwrap();
        assert_eq!(stored.trust_lane, TrustLane::Trusted);
    }
}

#[tokio::test]
async fn supersede_marks_follow_the_atom_that_made_them() {
    for b in backends().await {
        let mut newer = b.atom("newer");
        newer
            .metadata
            .insert("fm_supersedes".into(), b.atom("older").id);
        let embedder = || Arc::new(Vectors::default());
        let with = Fixed(Listing::Complete, vec![b.atom("older"), newer.clone()]);
        for _ in 0..2 {
            b.index(&with, embedder()).await.unwrap();
            let older = b.get("older").await.unwrap();
            assert_eq!(older.superseded_by.as_deref(), Some(newer.id.as_str()));
        }
        b.full(Listing::Complete, &["older"]).await;
        assert!(b.get("older").await.unwrap().superseded_by.is_none());
    }
}

fn config(name: &str, kind: SourceKind, extra: &[(&str, &str)]) -> SourceConfig {
    SourceConfig {
        name: name.into(),
        kind,
        enabled: true,
        poll_interval_secs: 60,
        extra: extra
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect::<HashMap<_, _>>(),
    }
}

#[test]
fn only_directory_walks_list_everything() {
    assert_eq!(MarkdownConnector::new().listing(), Listing::Complete);
    assert_eq!(JsonConnector::new().listing(), Listing::Complete);
    assert_eq!(GitHubConnector::new().listing(), Listing::Complete);
    assert_eq!(InboxConnector::new().listing(), Listing::Partial);
    assert_eq!(PondConnector::new().listing(), Listing::Partial);
}

async fn repos_connector(root: &str, repos: &str) -> GitHubConnector {
    let mut connector = GitHubConnector::new();
    let extra = [("root_path", root), ("repos", repos)];
    connector
        .init(&config("repos", SourceKind::GitHub, &extra))
        .await
        .unwrap();
    connector
}

/// `sync-and-reindex-repos.sh` relies on a full index dropping unlisted repos.
#[tokio::test]
async fn full_index_drops_repos_removed_from_the_allowlist() {
    let root = tempfile::tempdir().unwrap();
    for repo in ["keep", "drop"] {
        let dir = root.path().join("acme").join(repo);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("lib.rs"), format!("fn {repo}_entry() {{}}\n")).unwrap();
    }
    let root_path = root.path().to_str().unwrap();

    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn Store> =
        Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
    let pipeline = IndexPipeline::new(Arc::clone(&store), Arc::new(NullEmbedder::new(4)));

    let both = repos_connector(root_path, "acme/keep,acme/drop").await;
    pipeline
        .index_connector("repos", &both, true)
        .await
        .unwrap();
    assert_eq!(store.count_atoms_by_source("repos").await.unwrap(), 2);

    let one = repos_connector(root_path, "acme/keep").await;
    pipeline.index_connector("repos", &one, true).await.unwrap();
    let left = store.list_atoms_by_source("repos", 10).await.unwrap();
    assert_eq!(left.len(), 1);
    assert!(left[0].source_id.starts_with("acme/keep/"));
}
