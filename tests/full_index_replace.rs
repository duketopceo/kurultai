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
use kurultai::embed::{embed_input, Embedder, NullEmbedder};
use kurultai::hashutil::sha256_hex;
use kurultai::mcp::brain::BrainService;
use kurultai::pipeline::IndexPipeline;
use kurultai::rerank::NullReranker;
use kurultai::store::{SearchFilter, SqliteVecStore, Store};
use kurultai::synthesize::ExtractiveSynthesizer;
use kurultai::types::{KnowledgeAtom, SourceConfig, SourceKind, TrustLane, VisibilityScope};
use kurultai::write_policy::{WriteContext, WriteTransport};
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
                .has_fresh_embedding(
                    &atom.id,
                    &sha256_hex(&atom.content),
                    &sha256_hex(&embed_input(&atom))
                )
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

/// Another process indexes `0` while the scan is running.
struct WritesDuringScan(Vec<KnowledgeAtom>, Vec<KnowledgeAtom>, Arc<dyn Store>);

#[async_trait]
impl Connector for WritesDuringScan {
    fn name(&self) -> &str {
        "fixed"
    }
    async fn init(&mut self, _config: &SourceConfig) -> Result<()> {
        Ok(())
    }
    async fn poll(&self) -> Result<Vec<KnowledgeAtom>> {
        self.full_sync().await
    }
    async fn full_sync(&self) -> Result<Vec<KnowledgeAtom>> {
        let now = chrono::Utc::now();
        for atom in &self.0 {
            let mut atom = atom.clone();
            atom.indexed_at = now;
            self.2.upsert(&atom).await?;
        }
        Ok(self.1.clone())
    }
    fn listing(&self) -> Listing {
        Listing::Complete
    }
}

#[tokio::test]
async fn rows_written_after_the_scan_started_are_kept() {
    for b in backends().await {
        b.full(Listing::Complete, &["alpha", "bravo"]).await;
        let mut edited = b.atom("alpha");
        edited.content.push_str(" Edited by the poll.");
        let connector = WritesDuringScan(
            vec![edited.clone(), b.atom("late")],
            vec![b.atom("alpha")],
            Arc::clone(&b.store),
        );
        b.index(&connector, Arc::new(Vectors::default()))
            .await
            .unwrap();
        assert!(b.get("late").await.is_some(), "added row removed");
        assert_eq!(b.get("alpha").await.unwrap().content, edited.content);
        assert!(b.get("bravo").await.is_none());
    }
}

#[tokio::test]
async fn supersede_mark_keeps_its_first_time() {
    for b in backends().await {
        let mut newer = b.atom("newer");
        newer
            .metadata
            .insert("fm_supersedes".into(), b.atom("older").id);
        let run = |newer: KnowledgeAtom| Fixed(Listing::Complete, vec![b.atom("older"), newer]);
        b.index(&run(newer.clone()), Arc::new(Vectors::default()))
            .await
            .unwrap();
        let first = b.get("older").await.unwrap().superseded_at.unwrap();

        // Unchanged, then rewritten but still declaring the mark.
        let mut rewritten = newer.clone();
        rewritten.content.push_str(" Revised.");
        for next in [newer, rewritten] {
            b.index(&run(next), Arc::new(Vectors::default()))
                .await
                .unwrap();
            assert_eq!(b.get("older").await.unwrap().superseded_at, Some(first));
        }
    }
}

/// A SQLite store plus a second connection that counts row writes.
struct Watched {
    store: Arc<SqliteVecStore>,
    conn: rusqlite::Connection,
    _dir: tempfile::TempDir,
}

impl Watched {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.db");
        let store = Arc::new(SqliteVecStore::open(path.clone(), 4).unwrap());
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE writes (id TEXT);
             CREATE TRIGGER w_ins AFTER INSERT ON knowledge_atoms
                 BEGIN INSERT INTO writes VALUES (new.id); END;
             CREATE TRIGGER w_upd AFTER UPDATE ON knowledge_atoms
                 BEGIN INSERT INTO writes VALUES (new.id); END;
             CREATE TRIGGER w_del AFTER DELETE ON knowledge_atoms
                 BEGIN INSERT INTO writes VALUES (old.id); END;",
        )
        .unwrap();
        Self {
            store,
            conn,
            _dir: dir,
        }
    }

    /// Row writes since the last call.
    fn take_writes(&self) -> usize {
        self.conn.execute("DELETE FROM writes", []).unwrap()
    }

    fn fts_rows(&self) -> Vec<(i64, String)> {
        self.conn
            .prepare("SELECT rowid, id FROM atoms_fts ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap()
    }
}

#[tokio::test]
async fn unchanged_rows_are_not_rewritten() {
    let root = tempfile::tempdir().unwrap();
    let note = |name: &str, body: &str| {
        let text = format!(
            "---\ntags: [ops, infra]\nowner: team\n---\n# {name}\n\n{body} with enough \
             operational detail about the service and how to run it safely.\n"
        );
        std::fs::write(root.path().join(format!("{name}.md")), text).unwrap();
    };
    note("one", "First note");
    note("two", "Second note");
    let mut connector = MarkdownConnector::new();
    let extra = [("root_path", root.path().to_str().unwrap())];
    connector
        .init(&config("notes", SourceKind::Markdown, &extra))
        .await
        .unwrap();

    let w = Watched::new();
    let store: Arc<dyn Store> = w.store.clone();
    let pipeline = IndexPipeline::new(store, Arc::new(Vectors::default()));
    let index = || pipeline.index_connector("notes", &connector, true);
    index().await.unwrap();
    assert_eq!(w.take_writes(), 2);
    let fts = w.fts_rows();

    index().await.unwrap();
    assert_eq!(w.take_writes(), 0);
    assert_eq!(w.fts_rows(), fts);

    note("two", "Second note, revised");
    index().await.unwrap();
    // Markdown ids carry the content hash: the old row goes, a new one comes,
    // and `one` is still not touched.
    assert_eq!(w.take_writes(), 2);
    let after = w.fts_rows();
    assert_eq!(after.len(), 2);
    assert_eq!(fts.iter().filter(|row| after.contains(row)).count(), 1);
}

#[tokio::test]
async fn a_different_embedding_rewrites_the_row() {
    struct Other;
    #[async_trait]
    impl Embedder for Other {
        fn name(&self) -> &str {
            "other"
        }
        fn dim(&self) -> usize {
            4
        }
        fn is_live(&self) -> bool {
            true
        }
        async fn embed(&self, _text: &str) -> Result<Vec<f32>> {
            Ok(vec![0.0, 1.0, 0.0, 0.0])
        }
        async fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
            Ok(vec![vec![0.0, 1.0, 0.0, 0.0]; texts.len()])
        }
    }
    let w = Watched::new();
    let b = Backend {
        store: w.store.clone(),
        tag: "vec".into(),
        _dir: tempfile::tempdir().unwrap(),
    };
    b.full(Listing::Complete, &["alpha"]).await;
    w.take_writes();
    let same = Fixed(Listing::Complete, vec![b.atom("alpha")]);
    b.index(&same, Arc::new(Other)).await.unwrap();
    assert_eq!(w.take_writes(), 1);
    let hits = w
        .store
        .vector_search_ids(&[0.0, 1.0, 0.0, 0.0], 1, SearchFilter::default())
        .await
        .unwrap();
    assert!((hits[0].1 - 1.0).abs() < 1e-6, "{hits:?}");
}

#[tokio::test]
async fn touch_access_does_not_wait_for_another_writer() {
    let w = Watched::new();
    let b = Backend {
        store: w.store.clone(),
        tag: "touch".into(),
        _dir: tempfile::tempdir().unwrap(),
    };
    b.full(Listing::Complete, &["alpha", "bravo"]).await;
    let accessed = |name: &str| -> String {
        w.conn
            .query_row(
                "SELECT last_accessed_at FROM knowledge_atoms WHERE id = ?1",
                [b.atom(name).id],
                |r| r.get(0),
            )
            .unwrap()
    };
    let before = accessed("alpha");

    w.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    let started = std::time::Instant::now();
    b.store.touch_access(&b.atom("alpha").id).await.unwrap();
    b.assert_searchable("alpha").await;
    let waited = started.elapsed();
    w.conn.execute_batch("COMMIT").unwrap();
    assert!(waited.as_secs() < 2, "waited {waited:?}");
    assert_eq!(accessed("alpha"), before);

    // The held-back touch goes out with the next one.
    b.store.touch_access(&b.atom("bravo").id).await.unwrap();
    assert_ne!(accessed("alpha"), before);
    b.store.touch_access("missing").await.unwrap();
}

/// Records every text sent to it, and never returns the same vector twice, as
/// an embedding API with jitter would.
#[derive(Default)]
struct Jittery {
    model: &'static str,
    calls: Mutex<Vec<Vec<String>>>,
}

impl Jittery {
    fn model(model: &'static str) -> Arc<Self> {
        Arc::new(Self {
            model,
            ..Default::default()
        })
    }

    /// Titles embedded per call since the last look.
    fn take(&self) -> Vec<Vec<String>> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }
}

#[async_trait]
impl Embedder for Jittery {
    fn name(&self) -> &str {
        self.model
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
        let mut calls = self.calls.lock().unwrap();
        let titles = texts.iter().map(|t| t.lines().next().unwrap().to_string());
        calls.push(titles.collect());
        let jitter = calls.len() as f32 * 0.01;
        Ok(vec![vec![1.0, jitter, 0.0, 0.0]; texts.len()])
    }
}

#[tokio::test]
async fn full_index_embeds_only_what_changed() {
    for listing in [Listing::Complete, Listing::Partial] {
        for b in backends().await {
            let embedder = Jittery::model("model-a");
            let atoms = |edit: &str, title: &str| {
                let mut alpha = b.atom("alpha");
                alpha.content.push_str(edit);
                let mut bravo = b.atom("bravo");
                bravo.title = title.into();
                Fixed(listing, vec![alpha, bravo])
            };
            b.index(&atoms("", "bravo"), embedder.clone())
                .await
                .unwrap();
            assert_eq!(embedder.take(), [["alpha", "bravo"]]);

            b.index(&atoms("", "bravo"), embedder.clone())
                .await
                .unwrap();
            assert!(embedder.take().is_empty(), "{listing:?}");
            b.assert_searchable("alpha").await;

            b.index(&atoms(" Edited.", "bravo"), embedder.clone())
                .await
                .unwrap();
            assert_eq!(embedder.take(), [["alpha"]]);

            // The title is part of what is embedded.
            b.index(&atoms(" Edited.", "renamed"), embedder.clone())
                .await
                .unwrap();
            assert_eq!(embedder.take(), [["renamed"]]);

            let other = Jittery::model("model-b");
            b.index(&atoms(" Edited.", "renamed"), other.clone())
                .await
                .unwrap();
            assert_eq!(other.take(), [["alpha", "renamed"]]);
            b.index(&atoms(" Edited.", "renamed"), other.clone())
                .await
                .unwrap();
            assert!(other.take().is_empty());
        }
    }
}

#[tokio::test]
async fn only_vectors_from_another_model_are_redone() {
    for b in backends().await {
        let first = Jittery::model("model-a");
        let one = Fixed(Listing::Complete, vec![b.atom("alpha")]);
        b.index(&one, first.clone()).await.unwrap();

        // A poll still skips unchanged content, whatever the model.
        let second = Jittery::model("model-b");
        let pipeline = IndexPipeline::new(Arc::clone(&b.store), second.clone());
        let both = Fixed(Listing::Complete, vec![b.atom("alpha"), b.atom("bravo")]);
        pipeline
            .index_connector(&b.source(), &both, false)
            .await
            .unwrap();
        assert_eq!(second.take(), [["bravo"]]);

        // Back on the first model, only `bravo` holds a vector it did not make.
        first.take();
        b.index(&both, first.clone()).await.unwrap();
        assert_eq!(first.take(), [["bravo"]]);
    }
}

#[tokio::test]
async fn an_unchanged_reindex_makes_no_calls_and_writes_nothing() {
    let w = Watched::new();
    let b = Backend {
        store: w.store.clone(),
        tag: "quiet".into(),
        _dir: tempfile::tempdir().unwrap(),
    };
    let embedder = Jittery::model("model-a");
    let atoms = Fixed(Listing::Complete, vec![b.atom("alpha"), b.atom("bravo")]);
    b.index(&atoms, embedder.clone()).await.unwrap();
    embedder.take();
    w.take_writes();
    b.index(&atoms, embedder.clone()).await.unwrap();
    assert!(embedder.take().is_empty());
    assert_eq!(w.take_writes(), 0);
}

/// `alpha` under another title, keeping its id and content.
fn retitled(b: &Backend) -> Fixed {
    let mut alpha = b.atom("alpha");
    alpha.title = "renamed".into();
    Fixed(Listing::Complete, vec![alpha])
}

async fn poll(b: &Backend, connector: &Fixed, embedder: Arc<dyn Embedder>) {
    IndexPipeline::new(Arc::clone(&b.store), embedder)
        .index_connector(&b.source(), connector, false)
        .await
        .unwrap();
}

async fn has_vector(b: &Backend, name: &str) -> bool {
    b.store
        .embedded_inputs(&b.source())
        .await
        .unwrap()
        .contains_key(&b.atom(name).id)
}

#[tokio::test]
async fn a_retitle_by_poll_is_embedded_again() {
    for b in backends().await {
        let embedder = Jittery::model("model-a");
        let original = Fixed(Listing::Complete, vec![b.atom("alpha")]);
        b.index(&original, embedder.clone()).await.unwrap();
        embedder.take();

        // With a live embedder the poll does it, and the full index is quiet.
        poll(&b, &retitled(&b), embedder.clone()).await;
        assert_eq!(embedder.take(), [["renamed"]]);
        b.index(&retitled(&b), embedder.clone()).await.unwrap();
        assert!(embedder.take().is_empty());

        // Without one the old vector goes, and the full index makes it again.
        poll(&b, &original, Arc::new(NullEmbedder::new(4))).await;
        assert!(!has_vector(&b, "alpha").await);
        b.index(&original, embedder.clone()).await.unwrap();
        assert_eq!(embedder.take(), [["alpha"]]);
    }
}

#[tokio::test]
async fn fts_only_full_index_drops_a_vector_for_an_old_title() {
    for b in backends().await {
        b.full(Listing::Complete, &["alpha"]).await;
        assert!(has_vector(&b, "alpha").await);
        b.index(&retitled(&b), Arc::new(NullEmbedder::new(4)))
            .await
            .unwrap();
        assert!(!has_vector(&b, "alpha").await);
        let atom = b.get("alpha").await.unwrap();
        assert_eq!(atom.title, "renamed");
        assert!(!b
            .store
            .has_fresh_embedding(
                &atom.id,
                &sha256_hex(&atom.content),
                &sha256_hex(&embed_input(&atom))
            )
            .await
            .unwrap());
    }
}

/// A `Partial` source keeps rows a run did not list, with their old vectors.
#[tokio::test]
async fn an_old_row_listed_again_after_a_model_change_is_embedded_again() {
    for b in backends().await {
        let first = Jittery::model("model-a");
        let both = Fixed(Listing::Partial, vec![b.atom("alpha"), b.atom("bravo")]);
        b.index(&both, first).await.unwrap();

        let second = Jittery::model("model-b");
        let only_bravo = Fixed(Listing::Partial, vec![b.atom("bravo")]);
        b.index(&only_bravo, second.clone()).await.unwrap();
        assert_eq!(second.take(), [["bravo"]]);

        b.index(&both, second.clone()).await.unwrap();
        assert_eq!(second.take(), [["alpha"]]);
    }
}

#[tokio::test]
async fn a_vector_without_provenance_is_embedded_once_more() {
    let w = Watched::new();
    let b = Backend {
        store: w.store.clone(),
        tag: "legacy".into(),
        _dir: tempfile::tempdir().unwrap(),
    };
    b.full(Listing::Complete, &["alpha"]).await;
    w.conn
        .execute(
            "UPDATE knowledge_atoms SET embed_input_hash = NULL, embed_model = NULL",
            [],
        )
        .unwrap();
    let embedder = Jittery::model("model-a");
    let same = Fixed(Listing::Complete, vec![b.atom("alpha")]);
    b.index(&same, embedder.clone()).await.unwrap();
    assert_eq!(embedder.take(), [["alpha"]]);
    b.index(&same, embedder.clone()).await.unwrap();
    assert!(embedder.take().is_empty());
}

#[tokio::test]
async fn remember_records_what_made_its_vector() {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn Store> =
        Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
    let embedder = Jittery::model("model-a");
    let brain = BrainService::new(
        Arc::clone(&store),
        embedder,
        Arc::new(NullReranker::new()),
        Arc::new(ExtractiveSynthesizer::new()),
    );
    let ctx = WriteContext::resolve(WriteTransport::Mcp, None, None);
    let summary = "Operational notes about deployments, migrations, rollbacks, checksums and \
                   verification steps for the cluster.";
    let id = brain
        .remember_with("Runbook", summary, &["ops".into()], &[], &ctx)
        .await
        .unwrap();
    let atom = store.get(&id).await.unwrap().unwrap();
    let inputs = store.embedded_inputs(&atom.source).await.unwrap();
    assert_eq!(
        inputs.get(&id),
        Some(&(sha256_hex(&embed_input(&atom)), "model-a@4".to_string()))
    );
}
