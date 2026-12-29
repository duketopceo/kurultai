use crate::config::{ensure_storage_parent, expand_path, load_config_with_env};
use crate::connectors::ConnectorRegistry;
use crate::embed::{Embedder, OpenRouterEmbedder};
use crate::environment::Environment;
use crate::error::{KurultaiError, Result};
use crate::pipeline::IndexPipeline;
use crate::rerank::Reranker;
use crate::security::api_key_from_env_optional;
use crate::store::{migrations, ReaderPoolMode, SqliteVecStore, Store};
use crate::synthesize::{synthesizer_with_holder, Synthesizer};
use crate::types::Config;
use std::path::Path;
use std::sync::Arc;

/// Top-level application context. Single wiring point for all subsystems.
pub struct App {
    pub config: Config,
    pub environment: Environment,
    pub store: Arc<dyn Store>,
    pub embedder: Arc<dyn Embedder>,
    pub reranker: Arc<dyn Reranker>,
    pub synthesizer: Arc<dyn Synthesizer>,
    pub connectors: ConnectorRegistry,
    pub pipeline: IndexPipeline,
}

impl App {
    /// Bootstrap from default config path.
    pub async fn bootstrap(env_override: Option<&str>) -> Result<Self> {
        let config = load_config_with_env(None, env_override)?;
        Self::from_config(config).await
    }

    /// Bootstrap from an explicit config file.
    pub async fn bootstrap_from(path: &Path, env_override: Option<&str>) -> Result<Self> {
        let config = load_config_with_env(Some(path), env_override)?;
        Self::from_config(config).await
    }

    /// Bootstrap the long-lived HTTP daemon from default config.
    pub async fn bootstrap_serve(env_override: Option<&str>) -> Result<Self> {
        let config = load_config_with_env(None, env_override)?;
        Self::from_config_with_reader_pool(config, ReaderPoolMode::Lazy).await
    }

    /// Bootstrap the long-lived HTTP daemon from an explicit config file.
    pub async fn bootstrap_from_serve(path: &Path, env_override: Option<&str>) -> Result<Self> {
        let config = load_config_with_env(Some(path), env_override)?;
        Self::from_config_with_reader_pool(config, ReaderPoolMode::Lazy).await
    }

    async fn from_config(config: Config) -> Result<Self> {
        Self::from_config_with_reader_pool(config, ReaderPoolMode::WriterOnly).await
    }

    async fn from_config_with_reader_pool(
        config: Config,
        reader_pool_mode: ReaderPoolMode,
    ) -> Result<Self> {
        let environment = config.environment;
        let mut lazy_reader_store: Option<Arc<SqliteVecStore>> = None;

        let store: Arc<dyn Store> = if crate::features::enabled("hub") {
            let url = crate::store::database_url_from_env().ok_or_else(|| {
                KurultaiError::config(
                    "KURULTAI_FEATURE_HUB=1 requires DATABASE_URL or KURULTAI_DATABASE_URL",
                )
            })?;
            tracing::info!(
                embed_dim = config.embed_dim,
                "initializing hub Postgres store"
            );
            crate::store::open_hub_store(&url, config.embed_dim).await?
        } else {
            let storage_path = expand_path(&config.storage_path)?;
            ensure_storage_parent(&storage_path)?;
            tracing::debug!(
                storage = %storage_path.display(),
                embed_dim = config.embed_dim,
                "initializing store"
            );
            let sqlite = Arc::new(SqliteVecStore::open(storage_path, config.embed_dim)?);
            if reader_pool_mode == ReaderPoolMode::Lazy {
                lazy_reader_store = Some(Arc::clone(&sqlite));
            }
            sqlite
        };

        let overrides = crate::settings::Overrides::global();
        match store.settings_list().await {
            Ok(rows) => overrides.load(rows),
            Err(e) => tracing::warn!(error = %e, "stored settings unavailable"),
        }

        let key = crate::security::KeyHolder::global();
        let embedder = build_embedder_with(&config, environment, key.clone())?;
        let late_embedder = build_late_embedder(&config)?;
        // Late-interaction lane replaces the LLM reranker when enabled; it is
        // a second-stage rescore over the same fused candidate set.
        let reranker = if late_embedder.is_live() {
            Arc::new(crate::rerank::LateInteractionReranker::new(
                Arc::clone(&late_embedder),
                Arc::clone(&store),
            )) as Arc<dyn Reranker>
        } else {
            Arc::new(crate::settings::LiveReranker::new(
                key.clone(),
                config.reranker_model.clone(),
                overrides,
            )) as Arc<dyn Reranker>
        };
        let class_picker = config.ontology.llm.then(|| {
            let model = config
                .ontology
                .llm_model
                .clone()
                .unwrap_or_else(|| crate::synthesize::DEFAULT_SYNTHESIS_MODEL.into());
            Arc::new(crate::ontology::classify::OpenRouterClassPicker::new(
                key.clone(),
                model,
            )) as Arc<dyn crate::ontology::classify::ClassPicker>
        });
        let synthesizer = synthesizer_with_holder(None, key);
        let connectors = ConnectorRegistry::from_config(&config).await?;
        let mut pipeline = IndexPipeline::new(Arc::clone(&store), Arc::clone(&embedder));
        pipeline.with_late_embedder(Arc::clone(&late_embedder));
        pipeline.register_sources(&config.sources);
        pipeline.configure_reconcile(&config.sources, crate::features::enabled("hub"))?;
        pipeline.warn_retained().await;
        pipeline.with_classification(config.ontology.clone(), class_picker);

        tracing::info!(
            env = %environment,
            sources = connectors.len(),
            embedder = embedder.name(),
            reranker = reranker.name(),
            synthesizer = synthesizer.name(),
            dim = embedder.dim(),
            "app initialized"
        );

        let app = Self {
            config,
            environment,
            store,
            embedder,
            reranker,
            synthesizer,
            connectors,
            pipeline,
        };
        if let Some(sqlite) = lazy_reader_store {
            sqlite.enable_lazy_reader_pool();
        }
        Ok(app)
    }

    pub async fn atom_count(&self) -> Result<u64> {
        self.store
            .count()
            .await
            .map_err(|e| KurultaiError::Store(e.to_string()))
    }

    pub fn schema_version(&self) -> i32 {
        migrations::CURRENT_SCHEMA_VERSION
    }
}

pub fn build_embedder(config: &Config, env: Environment) -> Result<Arc<dyn Embedder>> {
    build_embedder_with(config, env, crate::security::KeyHolder::resolve())
}

/// OpenRouter-backed embedder reading `key` per request. With no key yet it
/// reports not-live (FTS-only) and goes live as soon as a key is swapped in.
pub fn build_embedder_with(
    config: &Config,
    env: Environment,
    key: crate::security::KeyHolder,
) -> Result<Arc<dyn Embedder>> {
    if config
        .embed_backend
        .as_deref()
        .is_some_and(|b| b.eq_ignore_ascii_case("perplexity"))
    {
        return build_perplexity_embedder(config);
    }

    // An explicit `embed.backend = "local"` (config or KURULTAI_EMBED_BACKEND)
    // wins over a key that merely happens to be present: the model name and
    // dimension in config describe the local model, not an OpenRouter one.
    if wants_local_embed(config) {
        return build_local_embedder(config);
    }

    // Key resolution (env, then key file) lives in `KeyHolder`.
    if !key.is_set() {
        tracing::warn!(
            env = %env,
            "no OPENROUTER_API_KEY or KURULTAI_API_KEY — FTS-only until a key is connected"
        );
    }
    Ok(Arc::new(OpenRouterEmbedder::with_holder(
        key,
        config.embed_model.clone(),
        config.embed_dim,
    )))
}

fn build_perplexity_embedder(config: &Config) -> Result<Arc<dyn Embedder>> {
    let key = api_key_from_env_optional("PERPLEXITY_API_KEY").ok_or_else(|| {
        KurultaiError::config(
            "embed.backend = \"perplexity\" requires PERPLEXITY_API_KEY in the environment",
        )
    })?;
    tracing::info!(
        model = %config.embed_model,
        dim = config.embed_dim,
        "using Perplexity embedder"
    );
    Ok(Arc::new(crate::embed::PerplexityEmbedder::new(
        key.expose().to_string(),
        config.embed_model.clone(),
        config.embed_dim,
    )))
}

fn wants_local_embed(config: &Config) -> bool {
    config
        .embed_backend
        .as_deref()
        .is_some_and(|b| b.eq_ignore_ascii_case("local"))
}

#[cfg(feature = "local-embed")]
fn resolve_local_model(config: &Config) -> &str {
    if config.embed_model.starts_with("openai/") || config.embed_model.contains("text-embedding") {
        "AllMiniLML6V2"
    } else {
        config.embed_model.as_str()
    }
}

fn build_local_embedder(config: &Config) -> Result<Arc<dyn Embedder>> {
    #[cfg(feature = "local-embed")]
    {
        let model = resolve_local_model(config);
        tracing::info!(model, dim = config.embed_dim, "using local ONNX embedder");
        let local = crate::embed::LocalEmbedder::try_new(model, config.embed_dim)?;
        Ok(Arc::new(local))
    }
    #[cfg(not(feature = "local-embed"))]
    {
        let _ = config;
        Err(KurultaiError::config(
            "embed.backend = \"local\" requires building with --features local-embed",
        ))
    }
}

/// `[embed.late]` backend: `off` (default) → Null; `http` → sidecar
/// (`pplx-embed-v2-late-*` via `scripts/late-embed-server.py`); `local` →
/// BGE-M3 ColBERT head (feature `local-embed`).
fn build_late_embedder(config: &Config) -> Result<Arc<dyn crate::embed::MultiVectorEmbedder>> {
    match config.embed_late.backend.as_str() {
        "off" => Ok(Arc::new(crate::embed::NullMultiVectorEmbedder::new())),
        "http" => {
            let url = config.embed_late.url.clone().ok_or_else(|| {
                KurultaiError::config("embed.late.backend = \"http\" requires embed.late.url")
            })?;
            tracing::info!(
                url = %url,
                token_dim = config.embed_late.token_dim,
                "late-interaction lane via http sidecar"
            );
            Ok(Arc::new(crate::embed::LateHttpEmbedder::new(
                url,
                config.embed_late.token_dim,
                Some(config.embed_late.max_doc_tokens),
            )))
        }
        "local" => {
            #[cfg(feature = "local-embed")]
            {
                tracing::info!("late-interaction lane via local BGE-M3");
                let e = crate::embed::LateBgem3Embedder::try_new(Some(
                    config.embed_late.max_doc_tokens,
                ))?;
                return Ok(Arc::new(e));
            }
            #[cfg(not(feature = "local-embed"))]
            {
                Err(KurultaiError::config(
                    "embed.late.backend = \"local\" requires building with --features local-embed",
                ))
            }
        }
        other => Err(KurultaiError::config(format!(
            "unknown embed.late.backend {other:?} (off|http|local)"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embed::NullEmbedder;
    use crate::types::Config;

    fn sample_config(backend: Option<&str>) -> Config {
        Config {
            environment: Environment::Dev,
            sources: vec![],
            storage_path: "/tmp/kurultai-embed-test.db".into(),
            embed_model: "AllMiniLML6V2".into(),
            embed_dim: 384,
            embed_backend: backend.map(str::to_string),
            reranker_model: None,
            poll_interval_secs: 300,
            nightly_full_sync_hour: None,
            inactivity_threshold_hours: None,
            mcp_http_secret: None,
            banner: crate::art::BannerMode::Auto,
            tier_policy: crate::memory::TierPolicy::default(),
            judge_enabled: true,
            judge_model: None,
            broker: Default::default(),
            embed_late: Default::default(),
            ontology: Default::default(),
        }
    }

    #[test]
    fn wants_local_only_when_backend_local() {
        assert!(!wants_local_embed(&sample_config(None)));
        assert!(wants_local_embed(&sample_config(Some("local"))));
        assert!(wants_local_embed(&sample_config(Some("LOCAL"))));
        assert!(!wants_local_embed(&sample_config(Some("openrouter"))));
    }

    #[test]
    fn local_backend_without_feature_errors() {
        #[cfg(not(feature = "local-embed"))]
        {
            let res = build_local_embedder(&sample_config(Some("local")));
            let err = match res {
                Ok(_) => panic!("expected error without local-embed feature"),
                Err(e) => e,
            };
            assert!(err.to_string().contains("local-embed"), "got {err}");
        }
    }

    #[test]
    fn null_when_no_key_and_no_local() {
        let cfg = sample_config(None);
        assert!(!wants_local_embed(&cfg));
        let e = NullEmbedder::new(cfg.embed_dim);
        assert!(!e.is_live());
    }

    #[tokio::test]
    async fn hub_flag_without_database_url_is_config_error() {
        let _env = crate::testutil::EnvGuard::apply(&[
            ("KURULTAI_FEATURE_HUB", Some("1")),
            ("DATABASE_URL", None),
            ("KURULTAI_DATABASE_URL", None),
        ]);
        let err = match App::from_config(sample_config(None)).await {
            Ok(_) => panic!("expected config error without DATABASE_URL"),
            Err(e) => e,
        };
        let msg = err.to_string();
        assert!(msg.contains("DATABASE_URL"), "{msg}");
    }
}
