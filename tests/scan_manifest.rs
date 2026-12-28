//! Folder scans report what they saw (#607). The baseline scenario runs against
//! SQLite, and against Postgres when `KURULTAI_TEST_DATABASE_URL` is set.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use kurultai::connectors::github::GitHubConnector;
use kurultai::connectors::inbox::InboxConnector;
use kurultai::connectors::json::JsonConnector;
use kurultai::connectors::markdown::MarkdownConnector;
use kurultai::connectors::{Connector, DeletionBlock, Manifest, RootIdentity};
use kurultai::embed::NullEmbedder;
use kurultai::pipeline::IndexPipeline;
use kurultai::store::{SqliteVecStore, Store};
use kurultai::types::{SourceConfig, SourceKind};

const BODY: &str = "---\ntags: [ops]\n---\n\nOperational notes about deployments, migrations, \
                    rollbacks and checksum verification for the cluster.\n";

fn config(kind: SourceKind, root: &Path, extra: &[(&str, &str)]) -> SourceConfig {
    let mut map = HashMap::from([("root_path".into(), root.to_string_lossy().into_owned())]);
    map.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    SourceConfig {
        name: "scan".into(),
        kind,
        enabled: true,
        poll_interval_secs: 60,
        extra: map,
    }
}

async fn markdown(root: &Path) -> MarkdownConnector {
    let mut connector = MarkdownConnector::new();
    connector
        .init(&config(SourceKind::Markdown, root, &[]))
        .await
        .unwrap();
    connector
}

async fn github(root: &Path, extra: &[(&str, &str)]) -> GitHubConnector {
    let mut connector = GitHubConnector::new();
    connector
        .init(&config(SourceKind::GitHub, root, extra))
        .await
        .unwrap();
    connector
}

async fn manifest(connector: &dyn Connector) -> Manifest {
    connector.scan().await.unwrap().manifest.unwrap()
}

fn paths<'a>(set: impl IntoIterator<Item = &'a String>) -> Vec<&'a str> {
    set.into_iter().map(String::as_str).collect()
}

#[tokio::test]
async fn dump_sources_list_read_files_and_leave_filtered_ones_out() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("sub")).unwrap();
    fs::create_dir_all(dir.path().join(".hidden")).unwrap();
    fs::write(dir.path().join("sub/note.md"), BODY).unwrap();
    fs::write(dir.path().join("empty.txt"), "").unwrap();
    fs::write(dir.path().join("image.png"), "png").unwrap();
    fs::write(dir.path().join(".hidden/note.md"), BODY).unwrap();

    let mut json = JsonConnector::new();
    json.init(&config(SourceKind::Json, dir.path(), &[]))
        .await
        .unwrap();
    let markdown = markdown(dir.path()).await;
    for connector in [&json as &dyn Connector, &markdown] {
        let scan = connector.scan().await.unwrap();
        let seen = scan.manifest.unwrap();
        assert_eq!(paths(&seen.present_paths), ["empty.txt", "sub/note.md"]);
        assert!(seen.skipped_paths.is_empty());
        assert!(seen.incomplete.is_empty());
        assert!(scan
            .atoms
            .iter()
            .all(|a| seen.present_paths.contains(&a.metadata["rel_path"])));
        assert_eq!(seen.root, Some(RootIdentity::observe(dir.path()).unwrap()));
    }
}

#[tokio::test]
async fn github_separates_filtered_files_from_skipped_ones() {
    let dir = tempfile::tempdir().unwrap();
    for sub in ["node_modules", "generated"] {
        fs::create_dir_all(dir.path().join(sub)).unwrap();
        fs::write(dir.path().join(sub).join("lib.rs"), "fn a() {}\n").unwrap();
    }
    fs::write(dir.path().join("kept.rs"), "fn kept() {}\n").unwrap();
    fs::write(dir.path().join("empty.rs"), "").unwrap();
    fs::write(dir.path().join("notes.csv"), "a,b\n").unwrap();
    fs::write(dir.path().join("big.rs"), "// line\n".repeat(64)).unwrap();
    fs::write(dir.path().join("binary.rs"), [0xff, 0xfe, 0x00]).unwrap();
    fs::write(dir.path().join("minified.js"), "a();".repeat(200)).unwrap();

    let connector = github(dir.path(), &[("max_file_bytes", "400")]).await;
    let seen = manifest(&connector).await;
    assert_eq!(paths(&seen.present_paths), ["empty.rs", "kept.rs"]);
    assert_eq!(
        paths(&seen.skipped_paths),
        ["big.rs", "binary.rs", "minified.js"]
    );
    assert!(seen.incomplete.is_empty());

    let connector = github(dir.path(), &[]).await;
    let seen = manifest(&connector).await;
    assert_eq!(paths(&seen.skipped_paths), ["binary.rs", "minified.js"]);

    let connector = github(dir.path(), &[("extensions", "js")]).await;
    let seen = manifest(&connector).await;
    assert!(seen.present_paths.is_empty());
    assert_eq!(paths(&seen.skipped_paths), ["minified.js"]);
}

#[cfg(unix)]
#[tokio::test]
async fn unreadable_subdirectory_fails_the_scan() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    fs::create_dir_all(&locked).unwrap();
    fs::write(dir.path().join("note.md"), BODY).unwrap();
    fs::write(locked.join("note.md"), BODY).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    // A privileged user reads it anyway.
    if fs::read_dir(&locked).is_err() {
        assert!(markdown(dir.path()).await.scan().await.is_err());
        assert!(github(dir.path(), &[]).await.scan().await.is_err());
    }
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn unresolved_link_makes_a_dump_scan_incomplete() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("note.md"), BODY).unwrap();
    std::os::unix::fs::symlink("/nonexistent/volume", dir.path().join("linked")).unwrap();

    let seen = manifest(&markdown(dir.path()).await).await;
    assert_eq!(seen.incomplete.len(), 1);
    assert_eq!(
        seen.deletion_block(seen.root.as_ref()),
        Some(DeletionBlock::Incomplete)
    );
}

#[cfg(unix)]
#[tokio::test]
async fn github_links_are_skipped_not_absent() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    fs::write(elsewhere.path().join("a.rs"), "fn a() {}\n").unwrap();
    fs::write(dir.path().join("kept.rs"), "fn kept() {}\n").unwrap();
    symlink(elsewhere.path(), dir.path().join("docs")).unwrap();
    symlink(elsewhere.path().join("a.rs"), dir.path().join("linked.rs")).unwrap();
    symlink("/nonexistent/volume", dir.path().join("gone")).unwrap();
    symlink(elsewhere.path(), dir.path().join("node_modules")).unwrap();
    symlink(elsewhere.path().join("a.rs"), dir.path().join("linked.csv")).unwrap();

    let seen = manifest(&github(dir.path(), &[]).await).await;
    assert_eq!(paths(&seen.present_paths), ["kept.rs"]);
    assert_eq!(paths(&seen.skipped_paths), ["docs", "gone", "linked.rs"]);
    assert!(seen.is_skipped("docs/deep/a.rs"));
    assert!(seen.is_skipped("linked.rs"));
    assert!(!seen.is_skipped("docs.rs"));
}

#[tokio::test]
async fn missing_root_fails_the_scan() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("notes");
    fs::create_dir_all(&root).unwrap();
    let dump = markdown(&root).await;
    let code = github(&root, &[]).await;
    fs::remove_dir(&root).unwrap();
    assert!(dump.scan().await.is_err());
    assert!(code.scan().await.is_err());
}

#[tokio::test]
async fn empty_root_and_changed_device_block_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let connector = markdown(dir.path()).await;
    let empty = manifest(&connector).await;
    assert_eq!(
        empty.deletion_block(empty.root.as_ref()),
        Some(DeletionBlock::EmptyRoot)
    );

    fs::write(dir.path().join("note.md"), BODY).unwrap();
    let seen = manifest(&connector).await;
    let same = seen.root.clone().unwrap();
    assert_eq!(seen.deletion_block(Some(&same)), None);
    assert_eq!(seen.deletion_block(None), Some(DeletionBlock::NoBaseline));
    let other = RootIdentity {
        device: same.device.wrapping_add(1),
        ..same.clone()
    };
    assert_eq!(
        seen.deletion_block(Some(&other)),
        Some(DeletionBlock::RootChanged {
            baseline: other.clone(),
            seen: same
        })
    );
}

#[tokio::test]
async fn partial_sources_have_no_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let mut inbox = InboxConnector::new();
    inbox
        .init(&config(SourceKind::Inbox, dir.path(), &[]))
        .await
        .unwrap();
    assert!(inbox.scan().await.unwrap().manifest.is_none());
}

async fn stores() -> Vec<(Arc<dyn Store>, tempfile::TempDir)> {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap();
    #[allow(unused_mut)]
    let mut out: Vec<(Arc<dyn Store>, tempfile::TempDir)> = vec![(Arc::new(store), dir)];
    #[cfg(feature = "postgres")]
    match std::env::var("KURULTAI_TEST_DATABASE_URL") {
        Ok(url) if !url.is_empty() => out.push((
            Arc::new(
                kurultai::store::postgres::PostgresStore::connect(&url, 4)
                    .await
                    .expect("connect postgres"),
            ),
            tempfile::tempdir().unwrap(),
        )),
        _ => assert!(
            std::env::var("CI").is_err(),
            "KURULTAI_TEST_DATABASE_URL must be set in CI for --features postgres tests"
        ),
    }
    out
}

#[tokio::test]
async fn full_index_records_the_root_and_poll_does_not() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("note.md"), BODY).unwrap();
    let store_dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn Store> =
        Arc::new(SqliteVecStore::open(store_dir.path().join("store.db"), 4).unwrap());
    let pipeline = IndexPipeline::new(Arc::clone(&store), Arc::new(NullEmbedder::new(4)));
    let connector = markdown(dir.path()).await;

    pipeline
        .index_connector("scan", &connector, false)
        .await
        .unwrap();
    assert_eq!(store.scan_root("scan").await.unwrap(), None);
    pipeline
        .index_connector("scan", &connector, true)
        .await
        .unwrap();
    let recorded = store.scan_root("scan").await.unwrap().unwrap();
    assert_eq!(
        serde_json::from_str::<RootIdentity>(&recorded).unwrap(),
        RootIdentity::observe(dir.path()).unwrap()
    );
}

#[tokio::test]
async fn first_root_identity_is_kept() {
    for (store, _guard) in stores().await {
        let source = format!("scan{}", chrono::Utc::now().timestamp_nanos_opt().unwrap());
        let pipeline = IndexPipeline::new(Arc::clone(&store), Arc::new(NullEmbedder::new(4)));
        let dir = tempfile::tempdir().unwrap();
        let connector = markdown(dir.path()).await;

        let empty = manifest(&connector).await;
        assert_eq!(
            pipeline.deletion_block(&source, &empty).await,
            Some(DeletionBlock::EmptyRoot)
        );
        assert_eq!(store.scan_root(&source).await.unwrap(), None);

        fs::write(dir.path().join("note.md"), BODY).unwrap();
        let seen = manifest(&connector).await;
        assert_eq!(
            pipeline.deletion_block(&source, &seen).await,
            Some(DeletionBlock::NoBaseline)
        );
        let recorded = store.scan_root(&source).await.unwrap().unwrap();
        assert_eq!(pipeline.deletion_block(&source, &seen).await, None);

        let other = tempfile::tempdir().unwrap();
        fs::write(other.path().join("note.md"), BODY).unwrap();
        let moved = manifest(&markdown(other.path()).await).await;
        for _ in 0..2 {
            assert!(matches!(
                pipeline.deletion_block(&source, &moved).await,
                Some(DeletionBlock::RootChanged { .. })
            ));
        }
        assert_eq!(store.scan_root(&source).await.unwrap(), Some(recorded));
    }
}
