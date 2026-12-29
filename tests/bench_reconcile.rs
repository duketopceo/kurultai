//! Timing of a full index over a large synthetic folder source (#607). Ignored
//! by default:
//! `cargo test --test bench_reconcile -- --ignored --nocapture`.
//! `KURULTAI_BENCH_FILES` sets the size; Postgres is timed too with
//! `--features postgres` and `KURULTAI_TEST_DATABASE_URL`.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use kurultai::connectors::markdown::MarkdownConnector;
use kurultai::connectors::{Connector, ConnectorRegistry};
use kurultai::embed::Embedder;
use kurultai::pipeline::{IndexPipeline, ReconcileMode, ReconcileSettings};
use kurultai::store::{SqliteVecStore, Store};
use kurultai::types::{KnowledgeAtom, SourceConfig, SourceKind};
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

fn config(name: &str, root: &Path) -> SourceConfig {
    SourceConfig {
        name: name.into(),
        kind: SourceKind::Markdown,
        enabled: true,
        poll_interval_secs: 60,
        extra: HashMap::from([
            ("root_path".into(), root.to_string_lossy().into_owned()),
            ("default_visibility_scope".into(), "company".into()),
        ]),
    }
}

struct Bench {
    store: Arc<dyn Store>,
    label: &'static str,
    source: String,
    root: tempfile::TempDir,
    start: DateTime<Utc>,
}

impl Bench {
    fn pipeline(&self, mode: ReconcileMode, hours: i64) -> IndexPipeline {
        let mut pipeline = IndexPipeline::new(Arc::clone(&self.store), Arc::new(Vectors));
        pipeline.register_sources(&[config(&self.source, self.root.path())]);
        pipeline.with_reconcile(
            &self.source,
            ReconcileSettings {
                mode,
                allow_mass_delete: false,
                now: Some(self.start + Duration::hours(hours)),
            },
        );
        pipeline
    }

    async fn connector(&self) -> MarkdownConnector {
        let mut connector = MarkdownConnector::new();
        connector
            .init(&config(&self.source, self.root.path()))
            .await
            .unwrap();
        connector
    }

    async fn full(&self, phase: &str, mode: ReconcileMode, hours: i64) {
        let connector = self.connector().await;
        let pipeline = self.pipeline(mode, hours);
        let began = Instant::now();
        let stats = pipeline
            .index_connector(&self.source, &connector, true)
            .await
            .unwrap();
        let took = began.elapsed().as_secs_f64();
        let report = stats.reconcile.unwrap_or_default();
        println!(
            "BENCH {} {phase}: {took:.2}s (marked {}, purged {})",
            self.label, report.marked, report.purged
        );
    }

    async fn dry_run(&self, hours: i64) {
        let mut registry = ConnectorRegistry::new();
        registry.register(self.source.clone(), Box::new(self.connector().await));
        let pipeline = self.pipeline(ReconcileMode::Apply, hours);
        let began = Instant::now();
        let previews = pipeline.preview(&registry).await;
        let took = began.elapsed().as_secs_f64();
        let would_purge = previews[0].1.as_ref().unwrap().would_purge;
        println!(
            "BENCH {} dry-run: {took:.2}s (would purge {would_purge})",
            self.label
        );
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

/// A full index of a source that keeps history, over an eighth of the files.
async fn partial(store: Arc<dyn Store>, label: &'static str, files: usize) {
    let tag = format!("part{label}{}", Utc::now().timestamp_nanos_opt().unwrap());
    let bench = Bench {
        store,
        label,
        source: format!("src{tag}"),
        root: tempfile::tempdir().unwrap(),
        start: Utc::now(),
    };
    for i in 0..files / 8 {
        fs::write(bench.root.path().join(format!("f{i}.md")), note(i, &tag)).unwrap();
    }
    for phase in ["partial source, first", "partial source, unchanged"] {
        let connector = Partly(bench.connector().await);
        let pipeline = bench.pipeline(ReconcileMode::Off, 0);
        let began = Instant::now();
        pipeline
            .index_connector(&bench.source, &connector, true)
            .await
            .unwrap();
        println!(
            "BENCH {label} {phase}: {:.2}s",
            began.elapsed().as_secs_f64()
        );
    }
}

fn note(i: usize, tag: &str) -> String {
    format!(
        "---\ntags: [ops]\n---\n\nNote {i} of {tag}: operational notes about deployments, \
         migrations, rollbacks and checksum verification for the cluster.\n"
    )
}

async fn run(store: Arc<dyn Store>, label: &'static str, files: usize) {
    let tag = format!("{label}{}", Utc::now().timestamp_nanos_opt().unwrap());
    let bench = Bench {
        store,
        label,
        source: format!("src{tag}"),
        root: tempfile::tempdir().unwrap(),
        start: Utc::now(),
    };
    let name = |i: usize| bench.root.path().join(format!("d{:02}/f{i}.md", i % 100));
    for i in 0..100 {
        fs::create_dir_all(bench.root.path().join(format!("d{i:02}"))).unwrap();
    }
    for i in 0..files {
        fs::write(name(i), note(i, &tag)).unwrap();
    }

    bench.full("first index", ReconcileMode::Report, 0).await;
    bench
        .full("unchanged, report", ReconcileMode::Report, 0)
        .await;
    bench
        .full("unchanged, apply", ReconcileMode::Apply, 0)
        .await;
    // Under the mass-removal cap of a tenth.
    for i in 0..files / 11 {
        fs::remove_file(name(i)).unwrap();
    }
    bench
        .full("files gone, apply first", ReconcileMode::Apply, 1)
        .await;
    bench
        .full("files gone, apply again", ReconcileMode::Apply, 2)
        .await;
    bench
        .full("held rows, report", ReconcileMode::Report, 3)
        .await;
    bench.dry_run(30).await;
    partial(Arc::clone(&bench.store), label, files).await;
}

#[tokio::test]
#[ignore = "timing run over thousands of files"]
async fn full_index_timings() {
    let files = std::env::var("KURULTAI_BENCH_FILES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(17_700);
    let db = tempfile::tempdir().unwrap();
    let store = SqliteVecStore::open(db.path().join("store.db"), 4).unwrap();
    run(Arc::new(store), "sqlite", files).await;
    #[cfg(feature = "postgres")]
    if let Ok(url) = std::env::var("KURULTAI_TEST_DATABASE_URL") {
        let store = kurultai::store::postgres::PostgresStore::connect(&url, 4)
            .await
            .expect("connect postgres");
        run(Arc::new(store), "postgres", files).await;
    }
}
