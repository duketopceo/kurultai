//! Long-running daemon: HTTP brain API + optional background poll / notify watch.

use crate::app::{IndexRuntime, LazyIndexRuntime};
use crate::connectors::ConnectorRegistry;
use crate::error::Result;
use crate::http;
use crate::mcp::BrainService;
use crate::pipeline::{IndexPipeline, ReconcileMode};
use crate::security::validate_readable_path;
use crate::types::{SourceConfig, SourceKind};
use chrono::Timelike;
use notify::{RecursiveMode, Watcher};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use tokio::task::{JoinError, JoinHandle};

/// Debounce window before a notify burst triggers one incremental index.
pub const WATCH_DEBOUNCE: Duration = Duration::from_millis(300);
/// Minimum spacing between watch-triggered index cycles. Debounce collapses
/// bursts, but a sustained event stream (sync loop, log writer) otherwise
/// re-indexes back-to-back forever — observed ~2,000 cycles/46min at 800%+ CPU.
pub const WATCH_MIN_INTERVAL: Duration = Duration::from_secs(30);

/// Delay before re-arming notify after the watch task ends unexpectedly.
const WATCH_REARM_DELAY: Duration = Duration::from_secs(2);

/// Background-index options for [`run`].
#[derive(Debug, Clone)]
pub struct DaemonOptions {
    pub port: u16,
    pub poll: bool,
    pub poll_interval_secs: u64,
    pub watch: bool,
    pub watch_roots: Vec<PathBuf>,
    /// Inbox tray roots for `/api/status` pending/failed counts.
    pub inbox_roots: Vec<PathBuf>,
    /// Local hour 0–23 for nightly full reindex; None disables (#73).
    pub nightly_full_sync_hour: Option<u8>,
    /// Skip incremental poll when idle this many hours (#73).
    pub inactivity_threshold_hours: Option<u64>,
    /// Shared secret for MCP HTTP/SSE (`POST /mcp`). None disables.
    pub mcp_http_secret: Option<String>,
    /// `--bind` override (e.g. `tailscale`, `0.0.0.0`, a literal IP). None = env/default.
    pub bind: Option<String>,
    /// Tier policy for the nightly consolidation sweep (U5). When set, a
    /// `sweep::run` pass follows each nightly full sync and posts to Hey.
    pub tier_policy: Option<crate::memory::TierPolicy>,
}

/// Live daemon scheduler state for `/api/status` (#73).
#[derive(Debug, Default)]
pub struct DaemonStatus {
    pub last_incremental_unix: std::sync::atomic::AtomicU64,
    pub last_full_unix: std::sync::atomic::AtomicU64,
    /// Last client query/ask (idle threshold); not updated by indexing alone.
    pub last_client_activity_unix: std::sync::atomic::AtomicU64,
    pub poll_enabled: std::sync::atomic::AtomicBool,
    pub watch_enabled: std::sync::atomic::AtomicBool,
    pub nightly_hour: std::sync::atomic::AtomicU8,
    /// Inbox tray roots for pending/failed counts in `/api/status`.
    pub inbox_roots: std::sync::Mutex<Vec<PathBuf>>,
    /// Reconcile mode of each source, for `/api/status`. Not in `snapshot`.
    pub reconcile_modes: std::sync::Mutex<Vec<(String, ReconcileMode)>>,
}

impl DaemonStatus {
    fn now_unix() -> u64 {
        chrono::Utc::now().timestamp().max(0) as u64
    }

    /// JSON snapshot for `/api/status` (`scheduler` object).
    pub fn snapshot(&self) -> serde_json::Value {
        use std::sync::atomic::Ordering;
        let h = self.nightly_hour.load(Ordering::Relaxed);
        let nightly = if h == 255 {
            serde_json::Value::Null
        } else {
            serde_json::Value::from(h)
        };
        serde_json::json!({
            "last_incremental_unix": self.last_incremental_unix.load(Ordering::Relaxed),
            "last_full_unix": self.last_full_unix.load(Ordering::Relaxed),
            "last_client_activity_unix": self.last_client_activity_unix.load(Ordering::Relaxed),
            "poll_enabled": self.poll_enabled.load(Ordering::Relaxed),
            "watch_enabled": self.watch_enabled.load(Ordering::Relaxed),
            "nightly_full_sync_hour": nightly,
        })
    }

    /// Record client query/ask activity (drives idle threshold).
    pub fn touch_client_activity(&self) {
        use std::sync::atomic::Ordering;
        self.last_client_activity_unix
            .store(Self::now_unix(), Ordering::Relaxed);
    }

    /// Record a completed incremental index cycle (does not refresh client activity).
    pub fn mark_incremental(&self) {
        use std::sync::atomic::Ordering;
        self.last_incremental_unix
            .store(Self::now_unix(), Ordering::Relaxed);
    }

    /// Record a completed full (nightly) index cycle (does not refresh client activity).
    pub fn mark_full(&self) {
        use std::sync::atomic::Ordering;
        self.last_full_unix
            .store(Self::now_unix(), Ordering::Relaxed);
    }

    /// Set inbox tray roots for status reporting.
    pub fn set_inbox_roots(&self, roots: Vec<PathBuf>) {
        if let Ok(mut guard) = self.inbox_roots.lock() {
            *guard = roots;
        }
    }

    /// Aggregate pending/failed dump counts across configured inbox trays.
    pub fn inbox_summary(&self) -> serde_json::Value {
        let roots = self
            .inbox_roots
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let mut pending = 0u64;
        let mut failed = 0u64;
        for root in &roots {
            let (p, f) = crate::connectors::inbox::inbox_tray_counts(root);
            pending += p;
            failed += f;
        }
        serde_json::json!({
            "pending": pending,
            "failed": failed,
            "roots": roots.len(),
        })
    }
}

/// Collect enabled inbox `root_path` directories (validated).
pub fn inbox_roots_from_sources(sources: &[SourceConfig]) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for src in sources {
        if !src.enabled || src.kind != SourceKind::Inbox {
            continue;
        }
        let Some(path) = src.extra.get("root_path") else {
            continue;
        };
        let Ok(resolved) = validate_readable_path(path, &src.name) else {
            continue;
        };
        if resolved.is_dir() && !roots.iter().any(|r| r == &resolved) {
            roots.push(resolved);
        }
    }
    roots
}

/// Clamp poll interval to at least 1 second (shared by CLI + daemon).
pub fn normalize_poll_interval_secs(secs: u64) -> u64 {
    secs.max(1)
}

/// Collect existing directories to watch from enabled markdown/github/json/inbox sources.
///
/// Uses `root_path`, falling back to deprecated markdown `vault_path`.
/// Paths go through [`validate_readable_path`] (canonicalize + traversal checks).
/// Skips rejected/missing/non-dir paths. Deduplicates on canonical form.
pub fn watch_roots_from_sources(sources: &[SourceConfig]) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for src in sources {
        if !src.enabled {
            continue;
        }
        if !matches!(
            src.kind,
            SourceKind::Markdown | SourceKind::GitHub | SourceKind::Json | SourceKind::Inbox
        ) {
            continue;
        }
        let path = src
            .extra
            .get("root_path")
            .or_else(|| src.extra.get("vault_path"));
        let Some(path) = path else {
            continue;
        };
        let Ok(resolved) = validate_readable_path(path, &src.name) else {
            tracing::warn!(
                source = %src.name,
                path,
                "skipping watch root (failed path validation)"
            );
            continue;
        };
        if !resolved.is_dir() {
            tracing::warn!(
                source = %src.name,
                path = %resolved.display(),
                "skipping watch root (not a directory)"
            );
            continue;
        }
        if !roots.iter().any(|r| r == &resolved) {
            roots.push(resolved);
        }
    }
    roots
}

/// Aborts background tasks if `run` is cancelled before explicit shutdown.
struct AbortOnDrop(Vec<JoinHandle<()>>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        for handle in self.0.drain(..) {
            handle.abort();
        }
    }
}

struct AbortTaskOnDrop(tokio::task::AbortHandle);

impl Drop for AbortTaskOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Clone)]
pub(crate) enum RuntimeHandle {
    Ready(Arc<IndexRuntime>),
    Lazy(Arc<LazyIndexRuntime>),
}

impl RuntimeHandle {
    #[cfg(test)]
    fn ready(pipeline: Arc<IndexPipeline>, connectors: Arc<ConnectorRegistry>) -> Self {
        Self::Ready(Arc::new(IndexRuntime::from_arcs(pipeline, connectors)))
    }

    async fn get(&self) -> Result<Arc<IndexRuntime>> {
        match self {
            Self::Ready(runtime) => Ok(Arc::clone(runtime)),
            Self::Lazy(runtime) => runtime.get().await,
        }
    }

    fn existing(&self) -> Option<Arc<IndexRuntime>> {
        match self {
            Self::Ready(runtime) => Some(Arc::clone(runtime)),
            Self::Lazy(runtime) => runtime.get_if_ready(),
        }
    }
}

fn join_error(context: &str, error: JoinError) -> crate::KurultaiError {
    crate::KurultaiError::Other(anyhow::anyhow!("{context}: {error}"))
}

/// Serve the brain HTTP API with optional incremental poll and notify watch loops.
///
/// When `opts.poll` is true, spawns a background task that calls [`poll_once`]
/// immediately, then every `poll_interval_secs` (clamped to ≥1s). When
/// `opts.watch` is true and `watch_roots` is non-empty, spawns a notify watcher
/// that debounces filesystem events and triggers the same incremental index.
/// Poll/watch share a single-flight lock. Errors soft-fail and do not stop HTTP.
/// Aborting this future cancels background tasks via [`AbortOnDrop`].
pub async fn run(
    brain: BrainService,
    pipeline: IndexPipeline,
    connectors: ConnectorRegistry,
    opts: DaemonOptions,
) -> Result<()> {
    let runtime = Arc::new(IndexRuntime::new(pipeline, connectors));
    let modes = runtime
        .pipeline
        .reconcile_modes(runtime.connectors.as_ref());
    let sweep_store = runtime.pipeline.store();
    serve_runtime(
        brain,
        RuntimeHandle::Ready(runtime),
        modes,
        sweep_store,
        opts,
    )
    .await
}

/// Serve with index/connector setup deferred until the first ingest cycle.
pub async fn run_lazy(
    brain: BrainService,
    runtime: Arc<LazyIndexRuntime>,
    modes: Vec<(String, ReconcileMode)>,
    opts: DaemonOptions,
) -> Result<()> {
    let sweep_store = runtime.store();
    serve_runtime(
        brain,
        RuntimeHandle::Lazy(runtime),
        modes,
        sweep_store,
        opts,
    )
    .await
}

async fn serve_runtime(
    brain: BrainService,
    runtime: RuntimeHandle,
    modes: Vec<(String, ReconcileMode)>,
    sweep_store: Arc<dyn crate::store::Store>,
    opts: DaemonOptions,
) -> Result<()> {
    let interval = Duration::from_secs(normalize_poll_interval_secs(opts.poll_interval_secs));
    let flight = Arc::new(Mutex::new(()));
    let open_roots = opts.watch_roots.clone();

    let status = Arc::new(DaemonStatus::default());
    {
        use std::sync::atomic::Ordering;
        status.poll_enabled.store(opts.poll, Ordering::Relaxed);
        status.watch_enabled.store(opts.watch, Ordering::Relaxed);
        status.nightly_hour.store(
            opts.nightly_full_sync_hour.unwrap_or(255),
            Ordering::Relaxed,
        );
        status.touch_client_activity();
        status.set_inbox_roots(opts.inbox_roots.clone());
        if let Ok(mut stored) = status.reconcile_modes.lock() {
            *stored = modes;
        }
    }

    let serve_opts = http::ServeOptions {
        port: opts.port,
        mcp_http_secret: opts.mcp_http_secret,
        bind_all: http::resolve_bind_all_from_env(),
        bind: opts.bind,
        hub: http::resolve_hub_gate_from_env(),
        open_roots,
    };
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let server_status = Arc::clone(&status);
    let server = tokio::spawn(async move {
        http::serve_with_ready(brain, server_status, serve_opts, Some(ready_tx)).await
    });
    let _abort_server = AbortTaskOnDrop(server.abort_handle());
    if ready_rx.await.is_err() {
        return match server.await {
            Ok(result) => result,
            Err(error) => Err(join_error("http server task", error)),
        };
    }

    let mut bg = AbortOnDrop(Vec::new());
    if opts.poll {
        tracing::info!(
            secs = interval.as_secs(),
            "daemon poll loop enabled (incremental index)"
        );
        let runtime = runtime.clone();
        let flight = Arc::clone(&flight);
        let status = Arc::clone(&status);
        let idle_hours = opts.inactivity_threshold_hours;
        bg.0.push(tokio::spawn(async move {
            poll_loop(runtime, interval, flight, status, idle_hours).await;
        }));
    } else {
        tracing::info!("daemon poll loop disabled (--no-poll)");
    }

    if opts.watch {
        if opts.watch_roots.is_empty() {
            tracing::info!("daemon watch enabled but no watchable roots; skipping");
        } else {
            tracing::info!(
                roots = opts.watch_roots.len(),
                "daemon notify watch enabled (debounced incremental index)"
            );
            let runtime = runtime.clone();
            let flight = Arc::clone(&flight);
            let status = Arc::clone(&status);
            let watch_roots = opts.watch_roots;
            bg.0.push(tokio::spawn(async move {
                watch_loop(runtime, watch_roots, flight, status).await;
            }));
        }
    } else {
        tracing::info!("daemon notify watch disabled (--no-watch)");
    }

    if let Some(hour) = opts.nightly_full_sync_hour {
        if hour <= 23 {
            tracing::info!(hour, "daemon nightly full sync enabled");
            let flight = Arc::clone(&flight);
            let status = Arc::clone(&status);
            let tier_policy = opts.tier_policy.clone();
            bg.0.push(tokio::spawn(async move {
                nightly_full_loop(runtime, flight, status, hour, sweep_store, tier_policy).await;
            }));
        }
    }

    let serve_result = match server.await {
        Ok(result) => result,
        Err(error) => Err(join_error("http server task", error)),
    };

    for handle in bg.0.drain(..) {
        handle.abort();
        let _ = handle.await;
    }

    serve_result
}

async fn run_poll_cycle(
    runtime: &RuntimeHandle,
    flight: &Mutex<()>,
    status: &DaemonStatus,
    label: &'static str,
    full: bool,
) {
    let _guard = flight.lock().await;
    let runtime = match runtime.get().await {
        Ok(runtime) => runtime,
        Err(e) => {
            tracing::warn!(error = %e, label, "index runtime initialization failed; will retry");
            return;
        }
    };
    match if full {
        runtime
            .pipeline
            .index_all(runtime.connectors.as_ref(), true)
            .await
            .map(|s| s.len())
    } else {
        poll_once(runtime.pipeline.as_ref(), runtime.connectors.as_ref()).await
    } {
        Ok(n) => {
            if full {
                status.mark_full();
            } else {
                status.mark_incremental();
            }
            if n > 0 {
                tracing::info!(connectors = n, label, full, "index cycle complete");
            } else {
                tracing::debug!(label, full, "index cycle complete (no connectors)");
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, label, "index cycle failed; will retry");
        }
    }
}

fn idle_skip(status: &DaemonStatus, inactivity_threshold_hours: Option<u64>) -> bool {
    let Some(hours) = inactivity_threshold_hours.filter(|h| *h > 0) else {
        return false;
    };
    use std::sync::atomic::Ordering;
    let last = status.last_client_activity_unix.load(Ordering::Relaxed);
    if last == 0 {
        return false;
    }
    let now = chrono::Utc::now().timestamp().max(0) as u64;
    now.saturating_sub(last) >= hours.saturating_mul(3600)
}

/// Immediate first poll, then sleep `interval` between cycles. Soft-fails on errors.
pub(crate) async fn poll_loop(
    runtime: RuntimeHandle,
    interval: Duration,
    flight: Arc<Mutex<()>>,
    status: Arc<DaemonStatus>,
    inactivity_threshold_hours: Option<u64>,
) {
    loop {
        if idle_skip(status.as_ref(), inactivity_threshold_hours) {
            tracing::debug!("daemon poll skipped (idle threshold)");
        } else {
            run_poll_cycle(
                &runtime,
                flight.as_ref(),
                status.as_ref(),
                "daemon poll",
                false,
            )
            .await;
        }
        if let Some(runtime) = runtime.existing() {
            if let Err(e) = runtime.pipeline.store().checkpoint_wal().await {
                tracing::warn!(error = %e, "wal checkpoint failed");
            }
        }
        tokio::time::sleep(interval).await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn nightly_full_loop(
    runtime: RuntimeHandle,
    flight: Arc<Mutex<()>>,
    status: Arc<DaemonStatus>,
    hour: u8,
    sweep_store: Arc<dyn crate::store::Store>,
    tier_policy: Option<crate::memory::TierPolicy>,
) {
    let mut last_run_day = String::new();
    loop {
        let now = chrono::Local::now();
        let day = now.format("%Y-%m-%d").to_string();
        // Catch up after sleep: run once per local day once the target hour is reached.
        if now.hour() as u8 >= hour && day != last_run_day {
            run_poll_cycle(
                &runtime,
                flight.as_ref(),
                status.as_ref(),
                "daemon nightly full",
                true,
            )
            .await;
            if let Some(policy) = &tier_policy {
                match crate::sweep::run(sweep_store.as_ref(), policy, false, true).await {
                    Ok(report) => tracing::info!(summary = %report.summary(), "nightly sweep done"),
                    Err(e) => tracing::warn!(error = %e, "nightly sweep failed"),
                }
            }
            last_run_day = day;
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

/// Watch `roots` with notify; debounce bursts then incremental index. Soft-fails.
///
/// Re-arms after watcher setup failures or channel close so a deleted/recreated
/// root (or transient inotify limit) does not permanently disable freshness.
pub(crate) async fn watch_loop(
    runtime: RuntimeHandle,
    roots: Vec<PathBuf>,
    flight: Arc<Mutex<()>>,
    status: Arc<DaemonStatus>,
) {
    loop {
        watch_session(
            runtime.clone(),
            &roots,
            Arc::clone(&flight),
            Arc::clone(&status),
        )
        .await;
        tracing::warn!(
            delay_secs = WATCH_REARM_DELAY.as_secs(),
            "daemon notify watch ended; re-arming"
        );
        tokio::time::sleep(WATCH_REARM_DELAY).await;
    }
}

async fn watch_session(
    runtime: RuntimeHandle,
    roots: &[PathBuf],
    flight: Arc<Mutex<()>>,
    status: Arc<DaemonStatus>,
) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut watcher = match notify::recommended_watcher(move |res| {
        let _ = tx.send(res);
    }) {
        Ok(w) => w,
        Err(e) => {
            tracing::warn!(error = %e, "daemon notify watcher failed to start");
            return;
        }
    };

    let mut watching = 0usize;
    for root in roots {
        match watcher.watch(root.as_path(), RecursiveMode::Recursive) {
            Ok(()) => {
                watching += 1;
                tracing::info!(path = %root.display(), "watching source root");
            }
            Err(e) => {
                tracing::warn!(path = %root.display(), error = %e, "failed to watch root");
            }
        }
    }
    if watching == 0 {
        tracing::warn!("daemon notify watch: no roots registered");
        return;
    }

    // Keep watcher alive for the duration of this session.
    let _watcher = watcher;

    // checked_sub: Instant's epoch may be boot-time — subtracting the floor
    // panics when uptime < WATCH_MIN_INTERVAL (early-boot daemon).
    let mut last_cycle = Instant::now()
        .checked_sub(WATCH_MIN_INTERVAL)
        .unwrap_or_else(Instant::now);
    loop {
        match rx.recv().await {
            Some(Ok(_event)) => {}
            Some(Err(e)) => {
                tracing::warn!(error = %e, "daemon notify event error");
                continue;
            }
            None => return,
        }

        let deadline = Instant::now() + WATCH_DEBOUNCE;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, rx.recv()).await {
                Ok(Some(Ok(_))) => {}
                Ok(Some(Err(e))) => {
                    tracing::warn!(error = %e, "daemon notify event error");
                }
                Ok(None) => return,
                Err(_) => break,
            }
        }

        // Rate-limit: events arriving during the wait stay buffered and all
        // collapse into this one cycle.
        let wait = WATCH_MIN_INTERVAL.saturating_sub(last_cycle.elapsed());
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        while rx.try_recv().is_ok() {}

        run_poll_cycle(
            &runtime,
            flight.as_ref(),
            status.as_ref(),
            "daemon watch",
            false,
        )
        .await;
        last_cycle = Instant::now();
    }
}

/// Run one incremental index (`full = false`) across all registered connectors.
///
/// Returns `Ok(connector_count)` where `connector_count` is the number of
/// connectors processed by [`IndexPipeline::index_all`]. Propagates the first
/// connector/pipeline error (callers that soft-fail should catch it).
pub async fn poll_once(pipeline: &IndexPipeline, connectors: &ConnectorRegistry) -> Result<usize> {
    let stats = pipeline.index_all(connectors, false).await?;
    Ok(stats.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::connectors::markdown::MarkdownConnector;
    use crate::connectors::Connector;
    use crate::embed::{Embedder, NullEmbedder};
    use crate::error::KurultaiError;
    use crate::mcp::BrainService;
    use crate::rerank::NullReranker;
    use crate::store::{SqliteVecStore, Store};
    use crate::synthesize::ExtractiveSynthesizer;
    use crate::types::{KnowledgeAtom, SourceConfig, SourceKind};
    use async_trait::async_trait;
    use std::collections::HashMap;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[test]
    fn idle_skip_tracks_client_activity_not_index_marks() {
        let status = DaemonStatus::default();
        assert!(!idle_skip(&status, Some(1)));

        status.mark_incremental();
        status.mark_full();
        // Indexing alone must not create a client-activity timestamp.
        assert_eq!(
            status
                .last_client_activity_unix
                .load(std::sync::atomic::Ordering::Relaxed),
            0
        );
        assert!(!idle_skip(&status, Some(1)));

        let past = chrono::Utc::now().timestamp().max(0) as u64 - 7200;
        status
            .last_client_activity_unix
            .store(past, std::sync::atomic::Ordering::Relaxed);
        assert!(idle_skip(&status, Some(1)));

        status.touch_client_activity();
        assert!(!idle_skip(&status, Some(1)));
    }

    #[tokio::test]
    async fn poll_once_indexes_markdown_fixture() {
        let root = format!("{}/tests/fixtures/vault", env!("CARGO_MANIFEST_DIR"));
        let mut connector = MarkdownConnector::new();
        connector
            .init(&SourceConfig {
                name: "notes".into(),
                kind: SourceKind::Markdown,
                enabled: true,
                poll_interval_secs: 60,
                extra: HashMap::from([("root_path".into(), root)]),
            })
            .await
            .unwrap();

        let mut registry = ConnectorRegistry::new();
        registry.register("notes".into(), Box::new(connector));

        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(SqliteVecStore::open(dir.path().join("s.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let pipeline = IndexPipeline::new(Arc::clone(&store) as Arc<dyn Store>, embedder);

        let n = poll_once(&pipeline, &registry).await.unwrap();
        assert_eq!(n, 1);
        assert!(store.count().await.unwrap() > 0);
    }

    struct CountingConnector {
        polls: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl Connector for CountingConnector {
        fn name(&self) -> &str {
            "count"
        }
        async fn init(&mut self, _config: &SourceConfig) -> Result<()> {
            Ok(())
        }
        async fn poll(&self) -> Result<Vec<KnowledgeAtom>> {
            self.polls.fetch_add(1, Ordering::SeqCst);
            Ok(vec![])
        }
        async fn full_sync(&self) -> Result<Vec<KnowledgeAtom>> {
            self.poll().await
        }
    }

    struct FailConnector;

    #[async_trait]
    impl Connector for FailConnector {
        fn name(&self) -> &str {
            "fail"
        }
        async fn init(&mut self, _config: &SourceConfig) -> Result<()> {
            Ok(())
        }
        async fn poll(&self) -> Result<Vec<KnowledgeAtom>> {
            Err(KurultaiError::connector("fail", "boom"))
        }
        async fn full_sync(&self) -> Result<Vec<KnowledgeAtom>> {
            self.poll().await
        }
    }

    fn empty_brain(store: Arc<dyn Store>, embedder: Arc<dyn Embedder>) -> BrainService {
        BrainService::new(
            store,
            embedder,
            Arc::new(NullReranker::new()),
            Arc::new(ExtractiveSynthesizer::new()),
        )
    }

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    fn opts(port: u16, poll: bool, watch: bool, watch_roots: Vec<PathBuf>) -> DaemonOptions {
        DaemonOptions {
            inbox_roots: Vec::new(),
            port,
            poll,
            poll_interval_secs: if poll { 1 } else { 60 },
            watch,
            watch_roots,
            nightly_full_sync_hour: None,
            inactivity_threshold_hours: None,
            mcp_http_secret: None,
            bind: None,
            tier_policy: None,
        }
    }

    async fn wait_healthy(port: u16) {
        let url = format!("http://127.0.0.1:{port}/health");
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Ok(resp) = reqwest::get(&url).await {
                if resp.status().is_success() {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("/health not ready on port {port}");
    }

    async fn wait_polls(polls: &AtomicUsize, min: usize, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if polls.load(Ordering::SeqCst) >= min {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!(
            "expected >= {min} polls within {:?}, got {}",
            timeout,
            polls.load(Ordering::SeqCst)
        );
    }

    #[tokio::test]
    async fn lazy_daemon_answers_health_before_initializing_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault");
        let cfg = dir.path().join("config.toml");
        fs::write(
            &cfg,
            format!(
                r#"
environment = "dev"
[storage]
path = "{}"
[embed]
model = "openai/text-embedding-3-large"
dimension = 4
[sources.notes]
kind = "markdown"
enabled = true
root_path = "{}"
"#,
                dir.path().join("store.db").display(),
                root.display()
            ),
        )
        .unwrap();
        let _env = crate::testutil::EnvGuard::apply(&[
            ("OPENROUTER_API_KEY", None),
            ("KURULTAI_API_KEY", None),
            ("KURULTAI_FEATURE_HUB", Some("0")),
            ("DATABASE_URL", None),
            ("KURULTAI_DATABASE_URL", None),
        ]);
        let app = App::bootstrap_from(&cfg, Some("dev")).await.unwrap();
        let modes = app.configured_reconcile_modes().unwrap();
        let lazy = Arc::new(app.lazy_index_runtime());
        lazy.set_build_delay(Duration::from_secs(4));
        let brain = BrainService::new(
            Arc::clone(&app.store),
            Arc::clone(&app.embedder),
            Arc::clone(&app.reranker),
            Arc::clone(&app.synthesizer),
        );
        let port = free_port();
        let handle = tokio::spawn(run_lazy(
            brain,
            Arc::clone(&lazy),
            modes,
            DaemonOptions {
                port,
                poll: true,
                poll_interval_secs: 60,
                watch: false,
                watch_roots: Vec::new(),
                inbox_roots: Vec::new(),
                nightly_full_sync_hour: None,
                inactivity_threshold_hours: None,
                mcp_http_secret: None,
                bind: Some("127.0.0.1".into()),
                tier_policy: None,
            },
        ));

        wait_healthy(port).await;
        assert_eq!(lazy.build_attempts(), 0);
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline && lazy.build_attempts() == 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(lazy.build_attempts() >= 1, "runtime never initialized");
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && app.atom_count().await.unwrap() == 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(lazy.build_attempts(), 1);
        assert_eq!(app.runtime_builds(), 1);
        assert_eq!(app.connectors_built(), 1);
        assert!(app.atom_count().await.unwrap() > 0);
        handle.abort();
        let _ = handle.await;
    }

    #[tokio::test]
    async fn poll_loop_runs_immediate_first_cycle() {
        let polls = Arc::new(AtomicUsize::new(0));
        let mut registry = ConnectorRegistry::new();
        registry.register(
            "count".into(),
            Box::new(CountingConnector {
                polls: Arc::clone(&polls),
            }),
        );
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(SqliteVecStore::open(dir.path().join("s.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let pipeline = Arc::new(IndexPipeline::new(
            Arc::clone(&store) as Arc<dyn Store>,
            embedder,
        ));
        let connectors = Arc::new(registry);
        let flight = Arc::new(Mutex::new(()));

        let handle = tokio::spawn(poll_loop(
            RuntimeHandle::ready(pipeline, connectors),
            Duration::from_secs(1),
            flight,
            Arc::new(DaemonStatus::default()),
            None,
        ));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(
            polls.load(Ordering::SeqCst),
            1,
            "expected exactly one immediate poll before interval elapses"
        );
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert!(
            polls.load(Ordering::SeqCst) >= 2,
            "expected a second poll after the 1s interval"
        );
        handle.abort();
        let _ = handle.await;
    }

    #[tokio::test]
    async fn poll_once_propagates_connector_error() {
        let mut registry = ConnectorRegistry::new();
        registry.register("fail".into(), Box::new(FailConnector));
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(SqliteVecStore::open(dir.path().join("s.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let pipeline = IndexPipeline::new(Arc::clone(&store) as Arc<dyn Store>, embedder);
        let err = poll_once(&pipeline, &registry).await.unwrap_err();
        assert!(err.to_string().contains("boom"));
    }

    #[tokio::test]
    async fn soft_fail_poll_keeps_http_health() {
        let mut registry = ConnectorRegistry::new();
        registry.register("fail".into(), Box::new(FailConnector));
        let dir = tempfile::tempdir().unwrap();
        let store: Arc<dyn Store> =
            Arc::new(SqliteVecStore::open(dir.path().join("s.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let pipeline = IndexPipeline::new(Arc::clone(&store), Arc::clone(&embedder));
        let brain = empty_brain(store, embedder);
        let port = free_port();

        let handle = tokio::spawn(async move {
            run(
                brain,
                pipeline,
                registry,
                opts(port, true, false, Vec::new()),
            )
            .await
        });
        wait_healthy(port).await;

        let url = format!("http://127.0.0.1:{port}/health");
        for _ in 0..2 {
            tokio::time::sleep(Duration::from_millis(400)).await;
            let body: serde_json::Value = reqwest::get(&url).await.unwrap().json().await.unwrap();
            assert_eq!(body["ok"], true);
        }

        handle.abort();
        let _ = handle.await;
    }

    #[tokio::test]
    async fn aborting_run_stops_further_polls() {
        let polls = Arc::new(AtomicUsize::new(0));
        let mut registry = ConnectorRegistry::new();
        registry.register(
            "count".into(),
            Box::new(CountingConnector {
                polls: Arc::clone(&polls),
            }),
        );
        let dir = tempfile::tempdir().unwrap();
        let store: Arc<dyn Store> =
            Arc::new(SqliteVecStore::open(dir.path().join("s.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let pipeline = IndexPipeline::new(Arc::clone(&store), Arc::clone(&embedder));
        let brain = empty_brain(store, embedder);
        let port = free_port();

        let handle = tokio::spawn(async move {
            run(
                brain,
                pipeline,
                registry,
                opts(port, true, false, Vec::new()),
            )
            .await
        });
        wait_polls(&polls, 1, Duration::from_secs(2)).await;
        let after_first = polls.load(Ordering::SeqCst);

        handle.abort();
        let _ = handle.await;
        let frozen = polls.load(Ordering::SeqCst);
        assert!(frozen >= after_first);
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(
            polls.load(Ordering::SeqCst),
            frozen,
            "poll loop must not continue after run is aborted"
        );
    }

    #[tokio::test]
    async fn no_poll_still_serves_health() {
        let registry = ConnectorRegistry::new();
        let dir = tempfile::tempdir().unwrap();
        let store: Arc<dyn Store> =
            Arc::new(SqliteVecStore::open(dir.path().join("s.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let pipeline = IndexPipeline::new(Arc::clone(&store), Arc::clone(&embedder));
        let brain = empty_brain(store, embedder);
        let port = free_port();

        let handle = tokio::spawn(async move {
            run(
                brain,
                pipeline,
                registry,
                opts(port, false, false, Vec::new()),
            )
            .await
        });
        wait_healthy(port).await;

        handle.abort();
        let _ = handle.await;
    }

    #[tokio::test]
    async fn notify_write_triggers_incremental_poll() {
        let watch_dir = tempfile::tempdir().unwrap();
        assert!(watch_dir.path().is_dir());

        let polls = Arc::new(AtomicUsize::new(0));
        let mut registry = ConnectorRegistry::new();
        registry.register(
            "count".into(),
            Box::new(CountingConnector {
                polls: Arc::clone(&polls),
            }),
        );
        let store_dir = tempfile::tempdir().unwrap();
        let store: Arc<dyn Store> =
            Arc::new(SqliteVecStore::open(store_dir.path().join("s.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let pipeline = IndexPipeline::new(Arc::clone(&store), Arc::clone(&embedder));
        let brain = empty_brain(store, embedder);
        let port = free_port();
        let root = watch_dir.path().canonicalize().unwrap();

        let handle = tokio::spawn(async move {
            run(
                brain,
                pipeline,
                registry,
                opts(port, false, true, vec![root]),
            )
            .await
        });
        wait_healthy(port).await;
        assert_eq!(
            polls.load(Ordering::SeqCst),
            0,
            "watch must not index until a filesystem event"
        );

        fs::write(watch_dir.path().join("note.md"), "hello watch").unwrap();
        wait_polls(&polls, 1, WATCH_DEBOUNCE + Duration::from_secs(2)).await;

        handle.abort();
        let _ = handle.await;
    }

    #[tokio::test]
    async fn aborting_run_stops_further_watch_polls() {
        let watch_dir = tempfile::tempdir().unwrap();
        let polls = Arc::new(AtomicUsize::new(0));
        let mut registry = ConnectorRegistry::new();
        registry.register(
            "count".into(),
            Box::new(CountingConnector {
                polls: Arc::clone(&polls),
            }),
        );
        let store_dir = tempfile::tempdir().unwrap();
        let store: Arc<dyn Store> =
            Arc::new(SqliteVecStore::open(store_dir.path().join("s.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let pipeline = IndexPipeline::new(Arc::clone(&store), Arc::clone(&embedder));
        let brain = empty_brain(store, embedder);
        let port = free_port();
        let root = watch_dir.path().canonicalize().unwrap();

        let handle = tokio::spawn(async move {
            run(
                brain,
                pipeline,
                registry,
                opts(port, false, true, vec![root]),
            )
            .await
        });
        wait_healthy(port).await;
        fs::write(watch_dir.path().join("a.md"), "one").unwrap();
        wait_polls(&polls, 1, WATCH_DEBOUNCE + Duration::from_secs(2)).await;

        handle.abort();
        let _ = handle.await;
        let frozen = polls.load(Ordering::SeqCst);
        fs::write(watch_dir.path().join("b.md"), "two").unwrap();
        tokio::time::sleep(WATCH_DEBOUNCE + Duration::from_millis(800)).await;
        assert_eq!(
            polls.load(Ordering::SeqCst),
            frozen,
            "watch loop must not continue after run is aborted"
        );
    }

    #[tokio::test]
    async fn notify_burst_keeps_http_and_soft_indexes() {
        let watch_dir = tempfile::tempdir().unwrap();
        let polls = Arc::new(AtomicUsize::new(0));
        let mut registry = ConnectorRegistry::new();
        registry.register(
            "count".into(),
            Box::new(CountingConnector {
                polls: Arc::clone(&polls),
            }),
        );
        let store_dir = tempfile::tempdir().unwrap();
        let store: Arc<dyn Store> =
            Arc::new(SqliteVecStore::open(store_dir.path().join("s.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let pipeline = IndexPipeline::new(Arc::clone(&store), Arc::clone(&embedder));
        let brain = empty_brain(store, embedder);
        let port = free_port();
        let root = watch_dir.path().canonicalize().unwrap();

        let handle = tokio::spawn(async move {
            run(
                brain,
                pipeline,
                registry,
                opts(port, false, true, vec![root]),
            )
            .await
        });
        wait_healthy(port).await;

        for i in 0..20 {
            fs::write(watch_dir.path().join(format!("n{i}.md")), format!("x{i}")).unwrap();
        }
        wait_polls(&polls, 1, WATCH_DEBOUNCE + Duration::from_secs(3)).await;
        wait_healthy(port).await;

        handle.abort();
        let _ = handle.await;
    }

    #[tokio::test]
    async fn no_watch_still_serves_health() {
        let registry = ConnectorRegistry::new();
        let dir = tempfile::tempdir().unwrap();
        let store: Arc<dyn Store> =
            Arc::new(SqliteVecStore::open(dir.path().join("s.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let pipeline = IndexPipeline::new(Arc::clone(&store), Arc::clone(&embedder));
        let brain = empty_brain(store, embedder);
        let port = free_port();
        let watch_dir = tempfile::tempdir().unwrap();

        let handle = tokio::spawn(async move {
            run(
                brain,
                pipeline,
                registry,
                opts(port, false, false, vec![watch_dir.path().to_path_buf()]),
            )
            .await
        });
        wait_healthy(port).await;

        handle.abort();
        let _ = handle.await;
    }

    #[test]
    fn normalize_poll_interval_clamps_zero() {
        assert_eq!(normalize_poll_interval_secs(0), 1);
        assert_eq!(normalize_poll_interval_secs(300), 300);
    }

    #[test]
    fn watch_roots_from_enabled_markdown_github_json_inbox() {
        let dir = tempfile::tempdir().unwrap();
        let md = dir.path().join("notes");
        let gh = dir.path().join("code");
        let vault = dir.path().join("vault");
        let json = dir.path().join("data");
        let inbox = dir.path().join("inbox");
        fs::create_dir_all(&md).unwrap();
        fs::create_dir_all(&gh).unwrap();
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&json).unwrap();
        fs::create_dir_all(&inbox).unwrap();
        let md = md.canonicalize().unwrap();
        let gh = gh.canonicalize().unwrap();
        let vault = vault.canonicalize().unwrap();
        let json = json.canonicalize().unwrap();
        let inbox = inbox.canonicalize().unwrap();
        let missing = dir.path().join("gone");

        let sources = vec![
            SourceConfig {
                name: "notes".into(),
                kind: SourceKind::Markdown,
                enabled: true,
                poll_interval_secs: 60,
                extra: HashMap::from([("root_path".into(), md.to_string_lossy().into())]),
            },
            SourceConfig {
                name: "code".into(),
                kind: SourceKind::GitHub,
                enabled: true,
                poll_interval_secs: 60,
                extra: HashMap::from([("root_path".into(), gh.to_string_lossy().into())]),
            },
            SourceConfig {
                name: "legacy".into(),
                kind: SourceKind::Markdown,
                enabled: true,
                poll_interval_secs: 60,
                extra: HashMap::from([("vault_path".into(), vault.to_string_lossy().into())]),
            },
            SourceConfig {
                name: "data".into(),
                kind: SourceKind::Json,
                enabled: true,
                poll_interval_secs: 60,
                extra: HashMap::from([("root_path".into(), json.to_string_lossy().into())]),
            },
            SourceConfig {
                name: "tray".into(),
                kind: SourceKind::Inbox,
                enabled: true,
                poll_interval_secs: 60,
                extra: HashMap::from([("root_path".into(), inbox.to_string_lossy().into())]),
            },
            SourceConfig {
                name: "pond".into(),
                kind: SourceKind::Pond,
                enabled: true,
                poll_interval_secs: 60,
                extra: HashMap::new(),
            },
            SourceConfig {
                name: "missing".into(),
                kind: SourceKind::Markdown,
                enabled: true,
                poll_interval_secs: 60,
                extra: HashMap::from([("root_path".into(), missing.to_string_lossy().into())]),
            },
            SourceConfig {
                name: "off".into(),
                kind: SourceKind::Markdown,
                enabled: false,
                poll_interval_secs: 60,
                extra: HashMap::from([("root_path".into(), md.to_string_lossy().into())]),
            },
        ];

        let roots = watch_roots_from_sources(&sources);
        assert_eq!(roots.len(), 5);
        assert!(roots.contains(&md));
        assert!(roots.contains(&gh));
        assert!(roots.contains(&vault));
        assert!(roots.contains(&json));
        assert!(roots.contains(&inbox));
    }
}
