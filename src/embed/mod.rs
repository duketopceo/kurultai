use crate::error::{KurultaiError, Result};
use serde::Deserialize;
use std::time::Duration;

#[cfg(feature = "local-embed")]
mod local;
#[cfg(feature = "local-embed")]
pub use local::LocalEmbedder;

mod late;
#[cfg(feature = "local-embed")]
pub use late::LateBgem3Embedder;
pub use late::{maxsim, LateHttpEmbedder, MultiVectorEmbedder, NullMultiVectorEmbedder};

mod perplexity;
pub use perplexity::PerplexityEmbedder;

/// The exact text every write path sends to the embedder for an atom. Stores
/// hash it to tell whether a vector still matches its row.
pub fn embed_input(atom: &crate::types::KnowledgeAtom) -> String {
    format!("{}\n{}", atom.title, atom.content)
}

/// How a vector's maker is recorded: `name@dim`.
pub fn embed_model_id(embedder: &dyn Embedder) -> String {
    format!("{}@{}", embedder.name(), embedder.dim())
}

/// Generates embeddings for text via an API or local model.
#[async_trait::async_trait]
pub trait Embedder: Send + Sync {
    fn name(&self) -> &str;
    fn dim(&self) -> usize;

    /// When false, the pipeline skips embedding (FTS-only / no API key).
    fn is_live(&self) -> bool {
        true
    }

    async fn embed(&self, text: &str) -> Result<Vec<f32>>;
    async fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>>;
}

const OPENROUTER_URL: &str = "https://openrouter.ai/api/v1/embeddings";
const BATCH_SIZE: usize = 32;
const MAX_RETRIES: u32 = 3;

pub(crate) fn reject_empty_embed_texts(texts: &[&str]) -> Result<()> {
    if texts.iter().any(|t| t.trim().is_empty()) {
        return Err(KurultaiError::Embed("empty text cannot be embedded".into()));
    }
    Ok(())
}

/// Uses OpenRouter API for embeddings (fast, no local GPU).
pub struct OpenRouterEmbedder {
    key: crate::security::KeyHolder,
    model: String,
    dimension: usize,
    client: reqwest::Client,
}

impl OpenRouterEmbedder {
    pub fn new(api_key: String, model: String, dimension: usize) -> Self {
        Self::with_holder(crate::security::KeyHolder::fixed(api_key), model, dimension)
    }

    /// Reads the key from `key` on every request, so a swapped key applies
    /// immediately. Not live (FTS-only) while the holder is empty.
    pub fn with_holder(key: crate::security::KeyHolder, model: String, dimension: usize) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            key,
            model,
            dimension,
            client,
        }
    }

    async fn embed_chunk(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(vec![]);
        }
        reject_empty_embed_texts(texts)?;

        let body = serde_json::json!({
            "model": self.model,
            "input": texts,
        });

        let api_key = self
            .key
            .get()
            .ok_or_else(|| KurultaiError::Embed("no OpenRouter API key set".into()))?;

        let mut last_err = String::new();
        for attempt in 0..MAX_RETRIES {
            let response = self
                .client
                .post(OPENROUTER_URL)
                .bearer_auth(api_key.expose())
                .header("Content-Type", "application/json")
                .header("HTTP-Referer", "https://github.com/duketopceo/kurultai")
                .header("X-Title", "Kurultai")
                .json(&body)
                .send()
                .await;

            match response {
                Ok(resp) => {
                    let status = resp.status();
                    if status.as_u16() == 429 || status.is_server_error() {
                        last_err = format!("OpenRouter {status}");
                        let backoff = Duration::from_millis(200 * 2u64.pow(attempt));
                        tracing::warn!(attempt, ?backoff, status = %status, "embed retry");
                        tokio::time::sleep(backoff).await;
                        continue;
                    }
                    if !status.is_success() {
                        let body = resp.text().await.unwrap_or_default();
                        if let Some(msg) = crate::openrouter_connect::explain_openrouter_error(
                            status.as_u16(),
                            &body,
                        ) {
                            return Err(KurultaiError::Embed(msg));
                        }
                        return Err(KurultaiError::Embed(format!(
                            "OpenRouter {status}: {}",
                            body.chars().take(200).collect::<String>()
                        )));
                    }

                    let parsed: EmbeddingsResponse = resp
                        .json()
                        .await
                        .map_err(|e| KurultaiError::Embed(format!("decode response: {e}")))?;

                    let mut by_index: Vec<(usize, Vec<f32>)> = parsed
                        .data
                        .into_iter()
                        .map(|d| (d.index, d.embedding))
                        .collect();
                    by_index.sort_by_key(|(i, _)| *i);

                    if by_index.len() != texts.len() {
                        return Err(KurultaiError::Embed(format!(
                            "expected {} embeddings, got {}",
                            texts.len(),
                            by_index.len()
                        )));
                    }

                    let mut out = Vec::with_capacity(by_index.len());
                    for (_, emb) in by_index {
                        if emb.len() != self.dimension {
                            return Err(KurultaiError::Embed(format!(
                                "expected dim {}, got {}",
                                self.dimension,
                                emb.len()
                            )));
                        }
                        out.push(emb);
                    }
                    return Ok(out);
                }
                Err(e) => {
                    last_err = e.to_string();
                    let backoff = Duration::from_millis(200 * 2u64.pow(attempt));
                    tracing::warn!(attempt, ?backoff, error = %last_err, "embed network retry");
                    tokio::time::sleep(backoff).await;
                }
            }
        }

        Err(KurultaiError::Embed(format!(
            "embed failed after {MAX_RETRIES} retries: {last_err}"
        )))
    }
}

#[async_trait::async_trait]
impl Embedder for OpenRouterEmbedder {
    fn name(&self) -> &str {
        if self.key.is_set() {
            &self.model
        } else {
            "none"
        }
    }
    fn dim(&self) -> usize {
        self.dimension
    }
    fn is_live(&self) -> bool {
        self.key.is_set()
    }

    async fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let mut batch = self.embed_batch(&[text]).await?;
        batch
            .pop()
            .ok_or_else(|| KurultaiError::Embed("empty embed batch result".into()))
    }

    async fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        let mut results = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(BATCH_SIZE) {
            let mut part = self.embed_chunk(chunk).await?;
            results.append(&mut part);
        }
        Ok(results)
    }
}

/// FTS-first embedder when no API key is set — never produces vectors.
pub struct NullEmbedder {
    dimension: usize,
}

impl NullEmbedder {
    pub fn new(dimension: usize) -> Self {
        Self { dimension }
    }
}

#[async_trait::async_trait]
impl Embedder for NullEmbedder {
    fn name(&self) -> &str {
        "none"
    }
    fn dim(&self) -> usize {
        self.dimension
    }
    fn is_live(&self) -> bool {
        false
    }

    async fn embed(&self, _text: &str) -> Result<Vec<f32>> {
        Err(KurultaiError::Embed(
            "NullEmbedder: no API key — FTS-only mode".into(),
        ))
    }

    async fn embed_batch(&self, _texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        Err(KurultaiError::Embed(
            "NullEmbedder: no API key — FTS-only mode".into(),
        ))
    }
}

#[derive(Debug, Deserialize)]
struct EmbeddingsResponse {
    data: Vec<EmbeddingData>,
}

#[derive(Debug, Deserialize)]
struct EmbeddingData {
    embedding: Vec<f32>,
    index: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn null_embedder_is_not_live() {
        let e = NullEmbedder::new(3072);
        assert!(!e.is_live());
        assert_eq!(e.name(), "none");
        assert!(e.embed("hi").await.is_err());
    }

    #[tokio::test]
    async fn openrouter_rejects_empty_text() {
        let e =
            OpenRouterEmbedder::new("test-key".into(), "openai/text-embedding-3-large".into(), 4);
        let err = e.embed("   ").await.unwrap_err().to_string();
        assert!(err.contains("empty"), "{err}");
    }

    #[test]
    fn validate_accepts_local_backend_rejects_unknown() {
        let mut cfg = crate::types::Config {
            environment: crate::environment::Environment::Dev,
            sources: vec![],
            storage_path: "/tmp/x".into(),
            embed_model: "AllMiniLML6V2".into(),
            embed_dim: 384,
            embed_backend: Some("local".into()),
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
            governor: Default::default(),
        };
        assert!(crate::config::validate(&cfg).is_ok());
        cfg.embed_backend = Some("cloud".into());
        assert!(crate::config::validate(&cfg).is_err());
    }
}
