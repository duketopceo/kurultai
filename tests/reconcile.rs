//! Deleted files leave a folder source only after two scans and a day, into an
//! archive (#607). Scenarios run against SQLite, and against Postgres when
//! `KURULTAI_TEST_DATABASE_URL` is set.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use kurultai::connectors::github::GitHubConnector;
use kurultai::connectors::json::JsonConnector;
use kurultai::connectors::markdown::MarkdownConnector;
use kurultai::connectors::{Connector, ConnectorRegistry};
use kurultai::embed::{embed_input, Embedder};
use kurultai::hashutil::sha256_hex;
use kurultai::pipeline::{
    clear_reconcile, reconcile_overview, IndexPipeline, ReconcileMode, ReconcileReport,
    ReconcileSettings,
};
use kurultai::store::{SearchFilter, SqliteVecStore, Store};
use kurultai::types::{KnowledgeAtom, SourceConfig, SourceKind, TrustLane, VisibilityScope};
use kurultai::Result;

struct Vectors;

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
        Ok(texts.iter().map(|_| vec![1.0, 0.0, 0.0, 0.0]).collect())
    }
}

struct Run {
    store: Arc<dyn Store>,
    /// Unique per run, and in every file: the Postgres database is shared.
    tag: String,
    source: String,
    root: tempfile::TempDir,
    start: DateTime<Utc>,
    _db: tempfile::TempDir,
}

/// Postgres is a shared store and refuses personal atoms.
fn pipeline(store: &Arc<dyn Store>, source: &str) -> IndexPipeline {
    let mut pipeline = IndexPipeline::new(Arc::clone(store), Arc::new(Vectors));
    pipeline.register_sources(&[config(
        SourceKind::Markdown,
        source,
        Path::new("."),
        &[("default_visibility_scope", "company")],
    )]);
    pipeline
}

fn config(kind: SourceKind, name: &str, root: &Path, extra: &[(&str, &str)]) -> SourceConfig {
    let mut map = HashMap::from([("root_path".into(), root.to_string_lossy().into_owned())]);
    map.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    SourceConfig {
        name: name.into(),
        kind,
        enabled: true,
        poll_interval_secs: 60,
        extra: map,
    }
}

async fn markdown(name: &str, root: &Path) -> MarkdownConnector {
    let mut connector = MarkdownConnector::new();
    connector
        .init(&config(SourceKind::Markdown, name, root, &[]))
        .await
        .unwrap();
    connector
}

impl Run {
    fn body(&self, text: &str) -> String {
        format!(
            "---\ntags: [ops]\n---\n\n{text} {} operational notes about deployments, \
             migrations, rollbacks and checksum verification for the cluster.\n",
            self.tag
        )
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.root.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, self.body(text)).unwrap();
    }

    fn remove(&self, name: &str) {
        fs::remove_file(self.root.path().join(name)).unwrap();
    }

    /// Files that stay, so a removal stays under the caps.
    fn filler(&self) {
        for i in 0..4 {
            self.write(&format!("keep{i}.md"), &format!("filler number {i}"));
        }
    }

    async fn index_with(
        &self,
        connector: &dyn Connector,
        full: bool,
        settings: ReconcileSettings,
    ) -> Option<ReconcileReport> {
        let mut pipeline = pipeline(&self.store, &self.source);
        pipeline.with_reconcile(&self.source, settings);
        pipeline
            .index_connector(&self.source, connector, full)
            .await
            .unwrap()
            .reconcile
    }

    fn apply(&self, hours: i64) -> ReconcileSettings {
        ReconcileSettings {
            mode: ReconcileMode::Apply,
            allow_mass_delete: false,
            now: Some(self.start + Duration::hours(hours)),
        }
    }

    /// A full index in apply mode, `hours` after the run began.
    async fn index(&self, hours: i64) -> ReconcileReport {
        let connector = markdown(&self.source, self.root.path()).await;
        self.index_with(&connector, true, self.apply(hours))
            .await
            .unwrap()
    }

    async fn atoms(&self) -> Vec<KnowledgeAtom> {
        let mut out = Vec::new();
        for row in self.store.source_rows(&self.source).await.unwrap() {
            out.push(self.store.get(&row.id).await.unwrap().unwrap());
        }
        out
    }

    async fn at(&self, path: &str) -> Option<KnowledgeAtom> {
        self.atoms()
            .await
            .into_iter()
            .find(|a| a.metadata.get("rel_path").is_some_and(|p| p == path))
    }

    /// Paths of this source a default text search for `word` returns.
    async fn found(&self, word: &str) -> Vec<String> {
        let hits = self
            .store
            .fts_search(
                &format!("{word} {}", self.tag),
                50,
                SearchFilter::trusted(true),
            )
            .await
            .unwrap();
        let mut paths: Vec<String> = hits
            .into_iter()
            .filter(|h| h.0.source == self.source)
            .filter(|h| h.0.content.contains(word))
            .map(|h| h.0.metadata["rel_path"].clone())
            .collect();
        paths.sort();
        paths
    }

    async fn pending(&self) -> usize {
        let pending = self.store.pending_removal_ids().await.unwrap();
        let rows = self.store.source_rows(&self.source).await.unwrap();
        rows.iter().filter(|r| pending.contains(&r.id)).count()
    }
}

async fn runs() -> Vec<Run> {
    fn run(store: Arc<dyn Store>, prefix: &str, db: tempfile::TempDir) -> Run {
        let tag = format!("{prefix}{}", Utc::now().timestamp_nanos_opt().unwrap());
        Run {
            store,
            source: format!("src{tag}"),
            tag,
            root: tempfile::tempdir().unwrap(),
            start: Utc::now(),
            _db: db,
        }
    }
    let db = tempfile::tempdir().unwrap();
    let store = SqliteVecStore::open(db.path().join("store.db"), 4).unwrap();
    #[allow(unused_mut)]
    let mut out = vec![run(Arc::new(store), "lite", db)];
    #[cfg(feature = "postgres")]
    match std::env::var("KURULTAI_TEST_DATABASE_URL") {
        Ok(url) if !url.is_empty() => {
            let store = kurultai::store::postgres::PostgresStore::connect(&url, 4)
                .await
                .expect("connect postgres");
            out.push(run(Arc::new(store), "pg", tempfile::tempdir().unwrap()));
        }
        _ => assert!(
            std::env::var("CI").is_err(),
            "KURULTAI_TEST_DATABASE_URL must be set in CI for --features postgres tests"
        ),
    }
    out
}

#[tokio::test]
async fn off_and_report_keep_the_old_replacement() {
    for mode in [ReconcileMode::Off, ReconcileMode::Report] {
        for run in runs().await {
            run.filler();
            run.write("gone.md", "walrus");
            let connector = markdown(&run.source, run.root.path()).await;
            let settings = ReconcileSettings {
                mode,
                ..Default::default()
            };
            run.index_with(&connector, true, settings).await;
            run.remove("gone.md");
            let report = run.index_with(&connector, true, settings).await;
            assert!(run.at("gone.md").await.is_none());
            assert_eq!(run.pending().await, 0);
            let stored = run.store.reconcile_status(&run.source).await.unwrap();
            match mode {
                ReconcileMode::Report => {
                    assert_eq!(report.unwrap().marked, 1);
                    assert!(stored.unwrap().contains("\"marked\":1"));
                }
                _ => assert!(report.is_none() && stored.is_none()),
            }
        }
    }
}

#[tokio::test]
async fn purge_needs_two_scans_and_a_day_and_can_be_restored() {
    for run in runs().await {
        run.filler();
        run.write("gone.md", "walrus");
        run.index(0).await;
        let before = run.at("gone.md").await.unwrap();
        run.remove("gone.md");

        assert_eq!(run.index(1).await.marked, 1);
        assert_eq!(run.found("walrus").await, ["gone.md"]);
        // The same scan time counts once, however often it is recorded.
        let ids = [before.id.clone()];
        let marked = run.start + Duration::hours(1);
        run.store.mark_pending_removal(&ids, marked).await.unwrap();
        let day_later = run.start + Duration::hours(30);
        assert!(run
            .store
            .pending_due(&ids, day_later)
            .await
            .unwrap()
            .is_empty());

        assert_eq!(run.index(2).await.purged, 0, "two scans, one hour");
        assert_eq!(run.index(26).await.purged, 1);
        assert!(run.at("gone.md").await.is_none());
        assert!(run.found("walrus").await.is_empty());

        assert!(run.store.restore_archived(&before.id).await.unwrap());
        let after = run.at("gone.md").await.unwrap();
        assert_eq!(after.content, before.content);
        assert_eq!(after.tags, before.tags);
        let mut metadata = after.metadata.clone();
        assert!(metadata.remove("reconcile_restored").is_some());
        assert_eq!(metadata, before.metadata);
        assert_eq!(after.indexed_at, before.indexed_at);
        assert_eq!(after.trust_lane, TrustLane::Trusted);
        assert_eq!(run.found("walrus").await, ["gone.md"]);
        assert!(run
            .store
            .has_fresh_embedding(
                &after.id,
                &sha256_hex(&after.content),
                &sha256_hex(&embed_input(&after))
            )
            .await
            .unwrap());
        assert!(!run.store.restore_archived(&before.id).await.unwrap());

        // The file is still gone, and the row stays.
        for hours in [40, 70, 100] {
            assert_eq!(run.index(hours).await.marked, 0);
        }
        assert_eq!(run.found("walrus").await, ["gone.md"]);
        run.write("gone.md", "walrus");
        run.index(130).await;
        let back = run.at("gone.md").await.unwrap();
        assert!(!back.metadata.contains_key("reconcile_restored"));
        run.remove("gone.md");
        assert_eq!(run.index(131).await.marked, 1);
    }
}

#[tokio::test]
async fn files_added_after_a_refusal_do_not_dilute_it() {
    for run in runs().await {
        for i in 0..10 {
            run.write(&format!("n{i}.md"), &format!("note number {i}"));
        }
        run.index(0).await;
        for i in 0..10 {
            run.remove(&format!("n{i}.md"));
        }
        for i in 0..11 {
            run.write(&format!("m{i}.md"), &format!("new number {i}"));
        }
        for hours in [1, 30, 60] {
            let report = run.index(hours).await;
            assert!(report.refused, "hour {hours}");
            assert_eq!(report.purged, 0);
        }
        assert_eq!(run.atoms().await.len(), 21);
        // The files come back, and with them the hold goes.
        for i in 0..10 {
            run.write(&format!("n{i}.md"), &format!("note number {i}"));
        }
        assert!(run.index(90).await.held.is_none());
    }
}

#[tokio::test]
async fn a_refused_rename_does_not_leave_the_copy_on_disk_to_be_folded_away() {
    for run in runs().await {
        run.write("before.md", "walrus");
        run.index(0).await;
        let before = run.at("before.md").await.unwrap().id;
        fs::rename(
            run.root.path().join("before.md"),
            run.root.path().join("after.md"),
        )
        .unwrap();
        assert!(run.index(1).await.refused);
        assert!(run
            .store
            .duplicate_content_groups()
            .await
            .unwrap()
            .iter()
            .all(|(_, ids)| !ids.contains(&before)));
        assert_eq!(run.found("walrus").await, ["after.md"]);
        fs::rename(
            run.root.path().join("after.md"),
            run.root.path().join("before.md"),
        )
        .unwrap();
        run.index(2).await;
        assert_eq!(run.found("walrus").await, ["before.md"]);
    }
}

#[tokio::test]
async fn deleted_text_stays_hidden_when_its_replacement_is_edited() {
    for run in runs().await {
        run.filler();
        run.write("old.md", "walrus");
        let newer = |word: &str| {
            run.body(word)
                .replace("tags: [ops]", "tags: [ops]\nsupersedes: [old.md]")
        };
        fs::write(run.root.path().join("new.md"), newer("narwhal")).unwrap();
        run.index(0).await;
        run.remove("old.md");
        fs::write(run.root.path().join("new.md"), newer("dugong")).unwrap();
        run.index(1).await;
        assert!(run.found("walrus").await.is_empty());
    }
}

#[tokio::test]
async fn archive_rows_are_dropped_after_thirty_days() {
    for run in runs().await {
        run.filler();
        run.write("gone.md", "walrus");
        run.index(0).await;
        let id = run.at("gone.md").await.unwrap().id;
        run.remove("gone.md");
        run.index(1).await;
        assert_eq!(run.index(26).await.purged, 1);
        run.index(26 + 31 * 24).await;
        assert!(!run.store.restore_archived(&id).await.unwrap());
    }
}

#[tokio::test]
async fn a_file_that_returns_is_no_longer_pending() {
    for run in runs().await {
        run.filler();
        run.write("flap.md", "walrus");
        run.index(0).await;
        run.remove("flap.md");
        run.index(1).await;
        assert_eq!(run.pending().await, 1);
        run.write("flap.md", "walrus");
        run.index(30).await;
        assert_eq!(run.pending().await, 0);
        assert_eq!(run.found("walrus").await, ["flap.md"]);
        run.remove("flap.md");
        assert_eq!(run.index(60).await.purged, 0, "the count starts again");
    }
}

#[tokio::test]
async fn unmounted_empty_or_swapped_roots_remove_nothing() {
    for run in runs().await {
        run.filler();
        run.write("sub/note.md", "walrus");
        run.index(0).await;
        let stored = run.atoms().await.len();

        // Another directory under the same source name.
        let other = tempfile::tempdir().unwrap();
        fs::write(other.path().join("else.md"), run.body("narwhal")).unwrap();
        let swapped = markdown(&run.source, other.path()).await;
        for hours in [1, 30, 60] {
            let report = run
                .index_with(&swapped, true, run.apply(hours))
                .await
                .unwrap();
            assert!(report.blocked.unwrap().starts_with("RootChanged"));
        }
        assert_eq!(run.atoms().await.len(), stored + 1);
        assert_eq!(run.pending().await, 0);

        // An empty directory, then none at all.
        let empty = tempfile::tempdir().unwrap();
        let connector = markdown(&run.source, empty.path()).await;
        let mut pipeline = pipeline(&run.store, &run.source);
        pipeline.with_reconcile(&run.source, run.apply(90));
        assert!(pipeline
            .index_connector(&run.source, &connector, true)
            .await
            .is_err());
        drop(empty);
        assert!(pipeline
            .index_connector(&run.source, &connector, true)
            .await
            .is_err());
        assert_eq!(run.atoms().await.len(), stored + 1);
        assert_eq!(run.pending().await, 0);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn an_unreadable_subdirectory_removes_nothing() {
    use std::os::unix::fs::PermissionsExt;
    for run in runs().await {
        run.filler();
        run.write("locked/note.md", "walrus");
        run.index(0).await;
        let locked = run.root.path().join("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        // A privileged user reads it anyway.
        if fs::read_dir(&locked).is_err() {
            let connector = markdown(&run.source, run.root.path()).await;
            let mut pipeline = pipeline(&run.store, &run.source);
            pipeline.with_reconcile(&run.source, run.apply(30));
            assert!(pipeline
                .index_connector(&run.source, &connector, true)
                .await
                .is_err());
            assert_eq!(run.pending().await, 0);
            assert_eq!(run.found("walrus").await, ["locked/note.md"]);
        }
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[tokio::test]
async fn rename_leaves_one_trusted_copy_with_or_without_a_sweep() {
    for sweep in [false, true] {
        for run in runs().await {
            run.filler();
            run.write("before.md", "walrus");
            run.index(0).await;
            fs::rename(
                run.root.path().join("before.md"),
                run.root.path().join("after.md"),
            )
            .unwrap();
            for hours in [1, 2, 27] {
                run.index(hours).await;
                if sweep {
                    for (hash, ids) in run.store.duplicate_content_groups().await.unwrap() {
                        let dups = &ids[1..];
                        let _ = hash;
                        run.store
                            .mark_superseded(dups, &ids[0], Utc::now())
                            .await
                            .unwrap();
                    }
                }
                assert_eq!(run.found("walrus").await, ["after.md"], "hour {hours}");
            }
            assert!(run.at("before.md").await.is_none());
        }
    }
}

#[tokio::test]
async fn deleting_either_of_two_identical_files_keeps_the_other_trusted() {
    for (gone, kept) in [("a.md", "b.md"), ("b.md", "a.md")] {
        for run in runs().await {
            run.filler();
            run.write("a.md", "walrus");
            run.write("b.md", "walrus");
            run.index(0).await;
            run.remove(gone);
            for hours in [1, 27] {
                run.index(hours).await;
                assert_eq!(run.found("walrus").await, [kept], "hour {hours}");
            }
            assert!(run.at(gone).await.is_none());
        }
    }
}

#[tokio::test]
async fn a_purge_releases_a_copy_held_in_a_source_that_is_only_polled() {
    for run in runs().await {
        run.filler();
        run.write("a.md", "walrus");
        run.index(0).await;

        let elsewhere = tempfile::tempdir().unwrap();
        fs::write(elsewhere.path().join("copy.md"), run.body("walrus")).unwrap();
        let other = format!("other{}", run.tag);
        let connector = markdown(&other, elsewhere.path()).await;
        pipeline(&run.store, &other)
            .index_connector(&other, &connector, false)
            .await
            .unwrap();
        let held = run.store.source_rows(&other).await.unwrap()[0].id.clone();
        let lane = |id: String| {
            let store = Arc::clone(&run.store);
            async move { store.get(&id).await.unwrap().unwrap().trust_lane }
        };
        assert_eq!(lane(held.clone()).await, TrustLane::Quarantine);

        run.remove("a.md");
        run.index(1).await;
        assert_eq!(lane(held.clone()).await, TrustLane::Quarantine);
        assert_eq!(run.index(27).await.purged, 1);
        assert_eq!(lane(held).await, TrustLane::Trusted);
    }
}

#[tokio::test]
async fn mass_absence_is_refused_unless_allowed() {
    for run in runs().await {
        for i in 0..10 {
            run.write(&format!("n{i}.md"), &format!("note number {i}"));
        }
        run.index(0).await;
        for i in 0..6 {
            run.remove(&format!("n{i}.md"));
        }
        for hours in [1, 30, 60] {
            let report = run.index(hours).await;
            assert!(report.refused);
            assert_eq!((report.absent_documents, report.documents), (6, 10));
            assert_eq!((report.marked, report.purged), (0, 0));
        }
        assert_eq!(run.atoms().await.len(), 10);
        assert_eq!(run.pending().await, 0);

        let connector = markdown(&run.source, run.root.path()).await;
        for hours in [90, 120] {
            let settings = ReconcileSettings {
                allow_mass_delete: true,
                ..run.apply(hours)
            };
            run.index_with(&connector, true, settings).await;
        }
        assert_eq!(run.atoms().await.len(), 4);
    }
}

#[tokio::test]
async fn an_oversize_file_keeps_its_atoms_and_a_malformed_one_fails_the_scan() {
    for run in runs().await {
        for i in 0..4 {
            fs::write(
                run.root.path().join(format!("k{i}.rs")),
                format!("// {} {i}\nfn kept{i}() {{}}\n", run.tag),
            )
            .unwrap();
        }
        let big = run.root.path().join("big.rs");
        fs::write(&big, format!("// {} big\nfn big() {{}}\n", run.tag)).unwrap();
        let mut code = GitHubConnector::new();
        code.init(&config(
            SourceKind::GitHub,
            &run.source,
            run.root.path(),
            &[("max_file_bytes", "400")],
        ))
        .await
        .unwrap();
        run.index_with(&code, true, run.apply(0)).await;
        fs::write(&big, "// line\n".repeat(200)).unwrap();
        for hours in [1, 30] {
            let report = run.index_with(&code, true, run.apply(hours)).await.unwrap();
            assert_eq!((report.marked, report.purged), (0, 0));
        }
        assert!(run.at("big.rs").await.is_some());

        let dumps = tempfile::tempdir().unwrap();
        let file = dumps.path().join("rows.json");
        let row = serde_json::json!([{ "content": run.body("walrus"), "tags": ["ops"] }]);
        fs::write(&file, row.to_string()).unwrap();
        let source = format!("json{}", run.tag);
        let mut json = JsonConnector::new();
        json.init(&config(SourceKind::Json, &source, dumps.path(), &[]))
            .await
            .unwrap();
        let mut pipeline = pipeline(&run.store, &source);
        pipeline.with_reconcile(&source, run.apply(0));
        pipeline
            .index_connector(&source, &json, true)
            .await
            .unwrap();
        fs::write(&file, "[{").unwrap();
        assert!(pipeline
            .index_connector(&source, &json, true)
            .await
            .is_err());
        assert_eq!(run.store.source_rows(&source).await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn rows_without_a_file_are_never_touched() {
    for run in runs().await {
        run.filler();
        run.write("gone.md", "walrus");
        run.index(0).await;
        let row = |source: &str, id: String| KnowledgeAtom {
            id,
            source: source.into(),
            source_id: "written-directly".into(),
            title: "remembered".into(),
            content: run.body(&format!("remembered in {source}")),
            tags: vec!["ops".into()],
            visibility: kurultai::types::VisibilityScope::Company,
            indexed_at: Utc::now(),
            source_updated_at: Utc::now(),
            ..Default::default()
        };
        let own = row(&run.source, format!("own{}", run.tag));
        let agent = row("agent", format!("agent{}", run.tag));
        run.store.upsert(&own).await.unwrap();
        run.store.upsert(&agent).await.unwrap();
        run.remove("gone.md");
        run.index(1).await;
        assert_eq!(run.index(27).await.purged, 1);
        for id in [&own.id, &agent.id] {
            assert!(run.store.get(id).await.unwrap().is_some());
        }
        assert_eq!(run.pending().await, 0);
    }
}

#[tokio::test]
async fn a_renamed_file_keeps_hiding_what_it_supersedes() {
    for run in runs().await {
        run.filler();
        run.write("old.md", "walrus");
        let newer = run
            .body("narwhal")
            .replace("tags: [ops]", "tags: [ops]\nsupersedes: [old.md]");
        fs::write(run.root.path().join("new.md"), &newer).unwrap();
        run.index(0).await;
        assert!(
            run.found("walrus").await.is_empty(),
            "setup: old is replaced"
        );

        fs::rename(
            run.root.path().join("new.md"),
            run.root.path().join("renamed.md"),
        )
        .unwrap();
        for hours in [1, 27] {
            run.index(hours).await;
            assert!(run.found("walrus").await.is_empty(), "hour {hours}");
        }
        let by = run.at("old.md").await.unwrap().superseded_by.unwrap();
        assert_eq!(by, run.at("renamed.md").await.unwrap().id);
    }
}

#[tokio::test]
async fn a_returned_file_is_not_hidden_by_a_replacement_that_is_gone() {
    for run in runs().await {
        run.filler();
        run.write("old.md", "walrus");
        let newer = run
            .body("narwhal")
            .replace("tags: [ops]", "tags: [ops]\nsupersedes: [old.md]");
        fs::write(run.root.path().join("new.md"), &newer).unwrap();
        run.index(0).await;
        run.remove("old.md");
        run.write("new.md", "dugong");
        run.index(1).await;
        run.write("old.md", "walrus");
        run.index(2).await;
        assert_eq!(run.found("walrus").await, ["old.md"]);
    }
}

#[tokio::test]
async fn a_restored_row_is_not_deleted_by_a_later_index() {
    for run in runs().await {
        run.filler();
        run.write("gone.md", "walrus");
        run.index(0).await;
        let id = run.at("gone.md").await.unwrap().id;
        run.remove("gone.md");
        run.index(1).await;
        run.index(26).await;
        assert!(run.store.restore_archived(&id).await.unwrap());

        let connector = markdown(&run.source, run.root.path()).await;
        run.index_with(&connector, true, ReconcileSettings::default())
            .await;
        assert!(run.store.get(&id).await.unwrap().is_some(), "off");
        run.write("gone.md", "narwhal");
        run.index(30).await;
        assert!(run.store.get(&id).await.unwrap().is_some(), "edited file");
    }
}

#[tokio::test]
async fn replaced_text_stays_hidden_when_both_files_are_deleted() {
    for run in runs().await {
        run.filler();
        run.write("a.md", "walrus");
        let newer = run
            .body("narwhal")
            .replace("tags: [ops]", "tags: [ops]\nsupersedes: [a.md]");
        fs::write(run.root.path().join("b.md"), newer).unwrap();
        run.index(0).await;
        assert!(run.found("walrus").await.is_empty(), "setup: a is replaced");

        run.remove("a.md");
        run.remove("b.md");
        assert_eq!(run.index(1).await.marked, 2);
        assert!(run.found("walrus").await.is_empty());
        assert_eq!(run.index(26).await.purged, 2);
        assert!(run.found("walrus").await.is_empty());
    }
}

async fn indexed_in(run: &Run, mode: ReconcileMode, hours: i64) {
    let connector = markdown(&run.source, run.root.path()).await;
    let settings = ReconcileSettings {
        mode,
        ..run.apply(hours)
    };
    run.index_with(&connector, true, settings).await;
}

#[tokio::test]
async fn leaving_apply_keeps_held_rows_until_cleared() {
    for mode in [ReconcileMode::Off, ReconcileMode::Report] {
        for run in runs().await {
            run.filler();
            run.write("gone.md", "walrus");
            run.index(0).await;
            run.remove("gone.md");
            assert_eq!(run.index(1).await.marked, 1);

            for hours in [30, 60] {
                indexed_in(&run, mode, hours).await;
                assert!(run.at("gone.md").await.is_some(), "{mode:?} {hours}");
                assert_eq!(run.pending().await, 1);
            }
            let modes = [(run.source.clone(), mode)];
            let state = reconcile_overview(run.store.as_ref(), &modes)
                .await
                .unwrap()
                .remove(0);
            assert_eq!((state.pending, state.kept_documents), (1, 1));

            assert_eq!(
                clear_reconcile(run.store.as_ref(), &run.source)
                    .await
                    .unwrap(),
                1
            );
            indexed_in(&run, mode, 90).await;
            assert!(run.at("gone.md").await.is_none());
            assert!(run
                .store
                .list_archived(Some(&run.source))
                .await
                .unwrap()
                .is_empty());
        }
    }
}

#[tokio::test]
async fn rows_a_refusal_kept_survive_leaving_apply() {
    for run in runs().await {
        for i in 0..4 {
            run.write(&format!("n{i}.md"), &format!("note number {i}"));
        }
        run.index(0).await;
        for i in 0..3 {
            run.remove(&format!("n{i}.md"));
        }
        assert!(run.index(1).await.refused);
        assert_eq!(run.pending().await, 0);
        indexed_in(&run, ReconcileMode::Report, 2).await;
        indexed_in(&run, ReconcileMode::Report, 3).await;
        assert_eq!(run.atoms().await.len(), 4);
    }
}

#[tokio::test]
async fn report_mode_still_removes_absent_rows_at_once() {
    for run in runs().await {
        run.filler();
        run.write("gone.md", "walrus");
        indexed_in(&run, ReconcileMode::Report, 0).await;
        run.remove("gone.md");
        indexed_in(&run, ReconcileMode::Report, 1).await;
        assert!(run.at("gone.md").await.is_none());
    }
}

#[tokio::test]
async fn a_preview_writes_nothing() {
    for run in runs().await {
        run.filler();
        run.write("gone.md", "walrus");
        let mut registry = ConnectorRegistry::new();
        registry.register(
            run.source.clone(),
            Box::new(markdown(&run.source, run.root.path()).await),
        );
        let mut pipeline = pipeline(&run.store, &run.source);
        pipeline.with_reconcile(&run.source, run.apply(30));

        let first = pipeline.preview(&registry).await.remove(0).1.unwrap();
        assert_eq!(first.report.blocked.as_deref(), Some("NoBaseline"));
        assert!(run.store.scan_root(&run.source).await.unwrap().is_none());
        assert!(run.atoms().await.is_empty());

        run.index(0).await;
        run.remove("gone.md");
        let status = run.store.reconcile_status(&run.source).await.unwrap();
        let preview = pipeline.preview(&registry).await.remove(0).1.unwrap();
        assert_eq!(preview.report.marked, 1);
        assert_eq!((preview.would_remove, preview.would_purge), (0, 0));
        assert_eq!(run.pending().await, 0);
        assert_eq!(run.atoms().await.len(), 5);
        assert_eq!(
            run.store.reconcile_status(&run.source).await.unwrap(),
            status
        );

        run.index(1).await;
        let preview = pipeline.preview(&registry).await.remove(0).1.unwrap();
        assert_eq!(preview.would_purge, 1);
        assert_eq!(run.atoms().await.len(), 5);

        pipeline.with_reconcile(&run.source, ReconcileSettings::default());
        let preview = pipeline.preview(&registry).await.remove(0).1.unwrap();
        assert_eq!((preview.would_remove, preview.kept), (0, 1));
    }
}

#[tokio::test]
async fn a_restored_row_can_be_listed_and_dropped_again() {
    for run in runs().await {
        run.filler();
        run.write("gone.md", "walrus");
        run.index(0).await;
        let id = run.at("gone.md").await.unwrap().id;
        assert!(!run.store.drop_restored(&id, Utc::now()).await.unwrap());
        run.remove("gone.md");
        run.index(1).await;
        run.index(26).await;

        let listed = run.store.list_archived(Some(&run.source)).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, id);
        assert_eq!(listed[0].rel_path.as_deref(), Some("gone.md"));
        assert!(run.store.restore_archived(&id).await.unwrap());
        assert!(run.store.drop_restored(&id, Utc::now()).await.unwrap());
        assert!(run.at("gone.md").await.is_none());
        assert_eq!(
            run.store
                .list_archived(Some(&run.source))
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(run.store.clear_scan_root(&run.source).await.unwrap());
        assert!(!run.store.clear_scan_root(&run.source).await.unwrap());
    }
}

#[test]
fn folder_sources_report_by_default_and_the_key_overrides() {
    let folder = config(SourceKind::Markdown, "notes", Path::new("."), &[]);
    let partial = config(SourceKind::Inbox, "inbox", Path::new("."), &[]);
    let applied = config(
        SourceKind::Json,
        "data",
        Path::new("."),
        &[("reconcile", "apply")],
    );
    let typo = config(
        SourceKind::Json,
        "data",
        Path::new("."),
        &[("reconcile", "aply")],
    );
    let mode = |c: &SourceConfig, shared| ReconcileMode::for_source(c, shared);
    assert_eq!(mode(&folder, false).unwrap(), ReconcileMode::Report);
    assert_eq!(mode(&folder, true).unwrap(), ReconcileMode::Off);
    assert_eq!(mode(&partial, false).unwrap(), ReconcileMode::Off);
    assert_eq!(mode(&applied, true).unwrap(), ReconcileMode::Apply);
    assert!(mode(&typo, false).is_err());
}

#[tokio::test]
async fn a_file_that_came_back_is_no_longer_held_outside_apply() {
    for mode in [ReconcileMode::Off, ReconcileMode::Report] {
        for run in runs().await {
            run.filler();
            run.write("gone.md", "walrus");
            run.index(0).await;
            run.remove("gone.md");
            run.index(1).await;
            run.write("gone.md", "walrus");
            indexed_in(&run, mode, 2).await;
            run.remove("gone.md");
            indexed_in(&run, mode, 3).await;
            assert!(run.at("gone.md").await.is_none(), "{mode:?}");
        }
    }
}

#[tokio::test]
async fn a_return_seen_only_by_a_poll_releases_the_path() {
    for run in runs().await {
        run.filler();
        run.write("gone.md", "walrus");
        run.index(0).await;
        run.remove("gone.md");
        run.index(1).await;
        indexed_in(&run, ReconcileMode::Report, 2).await;

        run.write("gone.md", "walrus");
        let connector = markdown(&run.source, run.root.path()).await;
        let settings = ReconcileSettings {
            mode: ReconcileMode::Report,
            ..run.apply(3)
        };
        run.index_with(&connector, false, settings).await;
        let modes = [(run.source.clone(), ReconcileMode::Report)];
        let state = reconcile_overview(run.store.as_ref(), &modes)
            .await
            .unwrap()
            .remove(0);
        assert_eq!((state.pending, state.kept_documents), (0, 0));

        run.remove("gone.md");
        indexed_in(&run, ReconcileMode::Report, 4).await;
        assert!(run.at("gone.md").await.is_none());
    }
}

#[tokio::test]
async fn dropping_a_restored_row_releases_the_copy_it_held_back() {
    let run = runs().await.remove(0);
    run.filler();
    run.write("gone.md", "walrus");
    run.index(0).await;
    let id = run.at("gone.md").await.unwrap().id;
    run.remove("gone.md");
    run.index(1).await;
    run.index(26).await;
    assert!(run.store.restore_archived(&id).await.unwrap());
    run.write("copy.md", "walrus");
    run.index(27).await;
    let copy = run.at("copy.md").await.unwrap();
    assert_eq!(copy.trust_lane, TrustLane::Quarantine);

    let pipeline = pipeline(&run.store, &run.source);
    assert!(pipeline.drop_restored(&id).await.unwrap());
    assert_eq!(
        run.at("copy.md").await.unwrap().trust_lane,
        TrustLane::Trusted
    );
    assert_eq!(run.found("walrus").await, ["copy.md"]);
    assert!(!pipeline.drop_restored(&id).await.unwrap());
}

fn atom(source: &str, name: &str, content: &str) -> KnowledgeAtom {
    KnowledgeAtom {
        id: format!("{source}:{name}"),
        source: source.into(),
        source_id: name.into(),
        title: name.into(),
        content: content.into(),
        tags: vec!["ops".into()],
        visibility: VisibilityScope::Company,
        ..Default::default()
    }
}

/// More rows than one `IN` list holds, so every batched step spans chunks.
#[tokio::test]
async fn batched_steps_cover_every_row_and_keep_one_copy() {
    for run in runs().await {
        let (source, tag, store) = (&run.source, &run.tag, &run.store);
        let other = format!("{source}-other");
        let text = |i: usize| format!("note {i} of {tag}");
        let mut atoms = Vec::new();
        let mut copies = HashSet::new();
        for i in 0..600 {
            atoms.push(atom(source, &format!("kept{i}"), &text(i)));
            let copy = atom(source, &format!("copy{i}"), &text(i));
            copies.insert(copy.id.clone());
            atoms.push(copy);
        }
        // Two copies of a text nothing else holds, and one of another source.
        let mut twins = Vec::new();
        for name in ["twin-a", "twin-b"] {
            let mut twin = atom(source, name, &format!("twins of {tag}"));
            twin.trust_lane = TrustLane::Quarantine;
            twin.quarantine_reason = Some("pending_duplicate:gone".into());
            twins.push(twin.id.clone());
            atoms.push(twin);
        }
        store.upsert_batch(&atoms).await.unwrap();
        let elsewhere = atom(&other, "elsewhere", &format!("elsewhere {tag}"));
        store.upsert(&elsewhere).await.unwrap();

        store.demote_duplicates(&copies).await.unwrap();
        for i in [0, 499, 500, 599] {
            let copy = store
                .get(&format!("{source}:copy{i}"))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(copy.trust_lane, TrustLane::Quarantine);
            assert_eq!(
                copy.quarantine_reason.as_deref(),
                Some(format!("pending_duplicate:{source}:kept{i}").as_str())
            );
            let kept = store
                .get(&format!("{source}:kept{i}"))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(kept.trust_lane, TrustLane::Trusted);
        }

        let mut ids: Vec<String> = copies.iter().cloned().collect();
        ids.extend(twins.clone());
        store.restore_demoted(&ids).await.unwrap();
        let lane = |id: String| async move { store.get(&id).await.unwrap().unwrap().trust_lane };
        assert_eq!(
            lane(format!("{source}:copy599")).await,
            TrustLane::Quarantine
        );
        assert_eq!(lane(twins[0].clone()).await, TrustLane::Trusted);
        assert_eq!(lane(twins[1].clone()).await, TrustLane::Quarantine);

        let mut ids: Vec<String> = atoms.iter().map(|a| a.id.clone()).collect();
        ids.push(elsewhere.id.clone());
        let first = run.start;
        store.mark_pending_removal(&ids, first).await.unwrap();
        let later = first + Duration::hours(25);
        assert_eq!(
            store.pending_would_purge(&ids, later).await.unwrap(),
            ids.len() as u64
        );
        assert_eq!(
            store.pending_would_purge(&ids, first).await.unwrap(),
            0,
            "too young to purge"
        );
        let scoped = store.pending_removal_ids_for(source).await.unwrap();
        assert_eq!(scoped.len(), atoms.len());
        assert!(!scoped.contains(&elsewhere.id));

        let cleared = store.clear_pending_removal(&ids).await.unwrap();
        assert_eq!(cleared.len(), ids.len());
        assert!(store.clear_pending_removal(&ids).await.unwrap().is_empty());
        store.delete_source(source).await.unwrap();
        store.delete_source(&other).await.unwrap();
    }
}

/// A markdown folder that does not claim to list everything.
struct Partly(MarkdownConnector);

#[async_trait]
impl Connector for Partly {
    fn name(&self) -> &str {
        self.0.name()
    }
    async fn init(&mut self, config: &SourceConfig) -> Result<()> {
        self.0.init(config).await
    }
    async fn poll(&self) -> Result<Vec<KnowledgeAtom>> {
        self.0.poll().await
    }
    async fn full_sync(&self) -> Result<Vec<KnowledgeAtom>> {
        self.0.full_sync().await
    }
}

#[tokio::test]
async fn a_full_index_rewrites_only_the_atoms_that_changed() {
    for partial in [false, true] {
        // SQLite only: the Postgres case reads row versions, in the store.
        let run = runs().await.remove(0);
        run.filler();
        let index = || async {
            let connector = markdown(&run.source, run.root.path()).await;
            if partial {
                run.index_with(&Partly(connector), true, run.apply(0)).await;
            } else {
                run.index_with(&connector, true, run.apply(0)).await;
            }
        };
        index().await;
        let db = rusqlite::Connection::open(run._db.path().join("store.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE writes (id TEXT);
             CREATE TRIGGER count_writes AFTER UPDATE ON knowledge_atoms
             BEGIN INSERT INTO writes VALUES (new.id); END;
             CREATE TRIGGER count_adds AFTER INSERT ON knowledge_atoms
             BEGIN INSERT INTO writes VALUES (new.id); END;",
        )
        .unwrap();
        let written = || {
            let ids: Vec<String> = db
                .prepare("SELECT id FROM writes")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .map(|r| r.unwrap())
                .collect();
            db.execute("DELETE FROM writes", []).unwrap();
            ids
        };

        index().await;
        assert!(written().is_empty(), "partial {partial}");

        let before = run.at("keep0.md").await.unwrap();
        run.write("keep0.md", "filler number zero, rewritten");
        index().await;
        // A Partial source keeps the old version too, so look for the new text.
        let after = run.atoms().await;
        let after = after
            .iter()
            .find(|a| a.content.contains("rewritten"))
            .unwrap();
        assert_eq!(written(), vec![after.id.clone()], "partial {partial}");
        assert!(!before.content.contains("rewritten"));

        // A change of tags alone is written too.
        let body = run.body("filler number 1").replace("[ops]", "[ops, infra]");
        fs::write(run.root.path().join("keep1.md"), body).unwrap();
        index().await;
        let retagged = run.atoms().await;
        let retagged = retagged
            .iter()
            .find(|a| a.tags.iter().any(|t| t == "infra"))
            .unwrap();
        assert_eq!(written(), vec![retagged.id.clone()], "partial {partial}");
    }
}

#[tokio::test]
async fn upsert_changed_writes_what_an_upsert_would_change() {
    let run = runs().await.remove(0);
    let store = &run.store;
    let mut first = atom(&run.source, "a", "first text");
    first.embedding = Some(vec![1.0, 0.0, 0.0, 0.0]);
    first.embed_model = Some("m".into());
    store.upsert(&first).await.unwrap();
    let vectors = || async { store.embedded_inputs(&run.source).await.unwrap().len() };
    assert_eq!(vectors().await, 1);

    // Unchanged, with no new vector: the stored one stays.
    let mut same = first.clone();
    same.embedding = None;
    let written = store
        .upsert_changed(std::slice::from_ref(&same))
        .await
        .unwrap();
    assert!(written.is_empty());
    assert_eq!(vectors().await, 1);

    // The last of two atoms with one id wins, though it equals the stored row.
    let mut other = same.clone();
    other.title = "other".into();
    let second = atom(&run.source, "b", "second text");
    let written = store
        .upsert_changed(&[other, same.clone(), second.clone()])
        .await
        .unwrap();
    assert_eq!(written, vec![second.id.clone()]);
    assert_eq!(store.get(&first.id).await.unwrap().unwrap().title, "a");
    assert_eq!(vectors().await, 1);
    assert_eq!(store.source_rows(&run.source).await.unwrap().len(), 2);

    // A vector made from other input is dropped, as an upsert drops it.
    let db = rusqlite::Connection::open(run._db.path().join("store.db")).unwrap();
    db.execute(
        "UPDATE knowledge_atoms SET embed_input_hash = 'older' WHERE id = ?1",
        [&first.id],
    )
    .unwrap();
    let written = store
        .upsert_changed(std::slice::from_ref(&same))
        .await
        .unwrap();
    assert_eq!(written, vec![first.id.clone()]);
    assert_eq!(vectors().await, 0);

    // With no vector left, a stale input hash is still cleared.
    db.execute(
        "UPDATE knowledge_atoms SET embed_input_hash = 'older' WHERE id = ?1",
        [&first.id],
    )
    .unwrap();
    let written = store
        .upsert_changed(std::slice::from_ref(&same))
        .await
        .unwrap();
    assert_eq!(written, vec![first.id.clone()]);
    let made_from: Option<String> = db
        .query_row(
            "SELECT embed_input_hash FROM knowledge_atoms WHERE id = ?1",
            [&first.id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(made_from, None);

    // A row with no content hash, or missing from text search, is written.
    for damage in [
        "UPDATE knowledge_atoms SET content_hash = '' WHERE id = ?1",
        "DELETE FROM atoms_fts WHERE id = ?1",
    ] {
        db.execute(damage, [&first.id]).unwrap();
        let written = store
            .upsert_changed(std::slice::from_ref(&same))
            .await
            .unwrap();
        assert_eq!(written, vec![first.id.clone()], "{damage}");
        let sound: bool = db
            .query_row(
                "SELECT content_hash != '' AND EXISTS (SELECT 1 FROM atoms_fts WHERE id = ?1)
                 FROM knowledge_atoms WHERE id = ?1",
                [&first.id],
                |r| r.get(0),
            )
            .unwrap();
        assert!(sound, "{damage}");
    }
}

#[tokio::test]
async fn batched_demotion_and_restore_pick_the_same_rows_as_one_at_a_time() {
    for run in runs().await {
        let (source, tag, store) = (&run.source, &run.tag, &run.store);
        let row = |name: &str, text: &str, age: i64, reason: Option<&str>| {
            let mut atom = atom(source, name, &format!("{text} of {tag}"));
            atom.indexed_at = run.start - Duration::hours(age);
            if let Some(reason) = reason {
                atom.trust_lane = TrustLane::Quarantine;
                atom.quarantine_reason = Some(reason.into());
            }
            atom
        };
        let atoms = [
            row("newer", "shared", 1, None),
            row("older", "shared", 2, None),
            row("gone", "shared", 3, None),
            row("junk", "shared", 0, Some("untagged")),
            row("lone", "alone", 0, None),
            // Superseded twins hold nothing, so both come back.
            row("old-a", "replaced", 0, Some("pending_duplicate:x")),
            row("old-b", "replaced", 0, Some("pending_duplicate:x")),
        ];
        store.upsert_batch(&atoms).await.unwrap();
        let id = |name: &str| format!("{source}:{name}");
        store
            .mark_superseded(&[id("old-a"), id("old-b")], &id("lone"), run.start)
            .await
            .unwrap();
        let state = |name: &'static str| {
            let id = id(name);
            async move {
                let atom = store.get(&id).await.unwrap().unwrap();
                (atom.trust_lane, atom.quarantine_reason)
            }
        };

        let absent = HashSet::from([id("gone"), id("junk"), id("lone")]);
        store.demote_duplicates(&absent).await.unwrap();
        // The oldest holder that is not itself absent.
        assert_eq!(
            state("gone").await,
            (
                TrustLane::Quarantine,
                Some(format!("pending_duplicate:{}", id("older")))
            )
        );
        assert_eq!(state("junk").await.1.as_deref(), Some("untagged"));
        assert_eq!(state("lone").await, (TrustLane::Trusted, None));

        store
            .restore_demoted(&[id("junk"), id("old-a"), id("old-b")])
            .await
            .unwrap();
        assert_eq!(state("junk").await.1.as_deref(), Some("untagged"));
        assert_eq!(state("old-a").await, (TrustLane::Trusted, None));
        assert_eq!(state("old-b").await, (TrustLane::Trusted, None));
        store.delete_source(source).await.unwrap();
    }
}

#[tokio::test]
async fn nothing_to_change_takes_no_write_lock() {
    let run = runs().await.remove(0);
    let store = &run.store;
    let lone = atom(&run.source, "lone", "text nothing else holds");
    let mut junk = atom(&run.source, "junk", "text held for another reason");
    junk.trust_lane = TrustLane::Quarantine;
    junk.quarantine_reason = Some("untagged".into());
    store
        .upsert_batch(&[lone.clone(), junk.clone()])
        .await
        .unwrap();
    // Something is pending, though none of the ids cleared below.
    let other = atom(&run.source, "other", "waiting for removal");
    store.upsert(&other).await.unwrap();
    store
        .mark_pending_removal(std::slice::from_ref(&other.id), run.start)
        .await
        .unwrap();

    // Another process holds the write lock; taking it would fail as busy.
    let db = rusqlite::Connection::open(run._db.path().join("store.db")).unwrap();
    db.execute_batch("BEGIN IMMEDIATE;").unwrap();
    let ids = [lone.id.clone(), junk.id.clone()];
    store
        .demote_duplicates(&HashSet::from(ids.clone()))
        .await
        .unwrap();
    store.restore_demoted(&ids).await.unwrap();
    assert!(store.clear_pending_removal(&ids).await.unwrap().is_empty());
    db.execute_batch("ROLLBACK;").unwrap();
}
