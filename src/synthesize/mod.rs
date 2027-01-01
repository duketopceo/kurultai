//! Answer synthesis after hybrid retrieval (Phase 3 / #7).
//!
//! Live path: OpenRouter chat completion over capped excerpts.
//! Degrade path: extractive bullets from hits (no API key).

use crate::error::{KurultaiError, Result};
use crate::types::{Answer, Citation, SearchResult};
use serde::Deserialize;
use std::time::Duration;

const OPENROUTER_CHAT_URL: &str = "https://openrouter.ai/api/v1/chat/completions";
/// Chat model used when none is configured.
pub const DEFAULT_SYNTHESIS_MODEL: &str = "openai/gpt-4o-mini";
const MAX_HITS: usize = 8;
const EXCERPT_CAP: usize = 400;

/// Builds an [`Answer`] from a question and ranked search hits.
#[async_trait::async_trait]
pub trait Synthesizer: Send + Sync {
    fn name(&self) -> &str;

    fn is_live(&self) -> bool {
        true
    }

    async fn synthesize(&self, question: &str, hits: &[SearchResult]) -> Result<Answer>;

    /// Like [`Self::synthesize`] but `shadow` hits are silent guardrails (never cited).
    async fn synthesize_governed(
        &self,
        question: &str,
        active: &[SearchResult],
        shadow: &[SearchResult],
    ) -> Result<Answer> {
        let _ = shadow;
        self.synthesize(question, active).await
    }
}

/// Extractive synthesis — no network.
pub struct ExtractiveSynthesizer;

/// Values of [`Synthesizer::name`] and `Answer::synthesizer`.
const EXTRACTIVE: &str = "extractive";
const OPENROUTER: &str = "openrouter";

impl ExtractiveSynthesizer {
    pub fn new() -> Self {
        Self
    }
}

impl Default for ExtractiveSynthesizer {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl Synthesizer for ExtractiveSynthesizer {
    fn name(&self) -> &str {
        EXTRACTIVE
    }

    fn is_live(&self) -> bool {
        false
    }

    async fn synthesize(&self, question: &str, hits: &[SearchResult]) -> Result<Answer> {
        Ok(extractive_answer(question, hits))
    }

    async fn synthesize_governed(
        &self,
        question: &str,
        active: &[SearchResult],
        shadow: &[SearchResult],
    ) -> Result<Answer> {
        let _ = shadow;
        Ok(extractive_answer(question, active))
    }
}

/// OpenRouter chat synthesizer.
pub struct OpenRouterSynthesizer {
    key: crate::security::KeyHolder,
    model: String,
    client: reqwest::Client,
    /// Chat completions endpoint; a field so tests can point it at a fake.
    url: String,
    overrides: crate::settings::Overrides,
}

impl OpenRouterSynthesizer {
    pub fn new(api_key: String, model: String) -> Self {
        Self::with_holder(crate::security::KeyHolder::fixed(api_key), model)
    }

    /// Reads the key from `key` on every request; answers extractively while
    /// the holder is empty.
    pub fn with_holder(key: crate::security::KeyHolder, model: String) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            overrides: crate::settings::Overrides::global(),
            key,
            model,
            client,
            url: OPENROUTER_CHAT_URL.to_string(),
        }
    }
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatMessage,
}

#[derive(Deserialize)]
struct ChatMessage {
    content: Option<String>,
}

#[async_trait::async_trait]
impl Synthesizer for OpenRouterSynthesizer {
    fn name(&self) -> &str {
        if self.key.is_set() {
            OPENROUTER
        } else {
            EXTRACTIVE
        }
    }

    fn is_live(&self) -> bool {
        self.key.is_set()
    }

    async fn synthesize_governed(
        &self,
        question: &str,
        active: &[SearchResult],
        shadow: &[SearchResult],
    ) -> Result<Answer> {
        if active.is_empty() && shadow.is_empty() {
            return Ok(empty_answer(question));
        }
        let Some(api_key) = self.key.get() else {
            return Ok(extractive_answer(question, active));
        };
        let citations = citations_from_hits(active);
        let context = active
            .iter()
            .take(MAX_HITS)
            .enumerate()
            .map(|(i, r)| excerpt_line(i, r))
            .collect::<Vec<_>>()
            .join("\n");
        let guardrails = shadow_guardrail_block(shadow);
        let system = "You answer using ONLY the numbered excerpts in CITABLE CONTEXT. \
Do not invent facts. SILENT GUARDRAILS are constraints you must obey without mentioning, quoting, or citing them. \
If excerpts are insufficient, say so briefly. Keep the answer concise.";
        let user = if guardrails.is_empty() {
            format!("Question: {question}\n\nCITABLE CONTEXT:\n{context}")
        } else {
            format!(
                "Question: {question}\n\nCITABLE CONTEXT:\n{context}\n\nSILENT GUARDRAILS (obey without mentioning or citing):\n{guardrails}"
            )
        };

        let body = serde_json::json!({
            "model": self
                .overrides
                .get(crate::settings::SYNTHESIZER_MODEL)
                .unwrap_or_else(|| self.model.clone()),
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user}
            ],
            "temperature": 0.2,
        });

        let resp = self
            .client
            .post(&self.url)
            .header("Authorization", format!("Bearer {}", api_key.expose()))
            .header("Content-Type", "application/json")
            .header("HTTP-Referer", "https://github.com/duketopceo/kurultai")
            .header("X-Title", "Kurultai")
            .json(&body)
            .send()
            .await
            .map_err(|e| KurultaiError::Query(format!("synthesize request failed: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if let Some(msg) =
                crate::openrouter_connect::explain_openrouter_error(status.as_u16(), &text)
            {
                tracing::warn!(%status, "{msg}");
                return Ok(extractive_answer(question, active));
            }
            tracing::warn!(%status, body = %text, "synthesize HTTP error — falling back extractive");
            return Ok(extractive_answer(question, active));
        }

        let parsed: ChatResponse = resp
            .json()
            .await
            .map_err(|e| KurultaiError::Query(format!("synthesize decode failed: {e}")))?;
        let prose = parsed
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .unwrap_or_default()
            .trim()
            .to_string();

        if prose.is_empty() {
            return Ok(extractive_answer(question, active));
        }

        Ok(Answer {
            question: question.into(),
            answer: prose,
            sources_used: citations.iter().map(|c| c.source.clone()).collect(),
            citations,
            confidence: confidence_from_hits(active),
            graph_chain: graph_chain_from_hits(active),
            gaps: vec![],
            synthesizer: OPENROUTER.into(),
        })
    }

    async fn synthesize(&self, question: &str, hits: &[SearchResult]) -> Result<Answer> {
        self.synthesize_governed(question, hits, &[]).await
    }
}

fn excerpt_line(i: usize, r: &SearchResult) -> String {
    let excerpt: String = r.atom.content.chars().take(EXCERPT_CAP).collect();
    format!(
        "[{}] title={} source={}/{} excerpt={}",
        i + 1,
        r.atom.title,
        r.atom.source,
        r.atom.source_id,
        excerpt
    )
}

fn shadow_guardrail_block(shadow: &[SearchResult]) -> String {
    shadow
        .iter()
        .take(MAX_HITS)
        .map(|r| {
            let excerpt: String = r.atom.content.chars().take(EXCERPT_CAP).collect();
            format!("- {} | {}", r.atom.title, excerpt)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Live synthesizer reading `key` per request; extractive while it is empty.
pub fn synthesizer_with_holder(
    model: Option<&str>,
    key: crate::security::KeyHolder,
) -> std::sync::Arc<dyn Synthesizer> {
    let model = model
        .filter(|m| !m.trim().is_empty())
        .unwrap_or(DEFAULT_SYNTHESIS_MODEL)
        .to_string();
    std::sync::Arc::new(OpenRouterSynthesizer::with_holder(key, model))
}

/// Resolve the key now (env, then key file) and build the synthesizer.
pub fn synthesizer_from_env(model: Option<&str>) -> std::sync::Arc<dyn Synthesizer> {
    synthesizer_with_holder(model, crate::security::KeyHolder::resolve())
}

pub fn empty_answer(question: &str) -> Answer {
    Answer {
        question: question.into(),
        answer: "No indexed atoms matched. Run `kurultai index` first.".into(),
        citations: vec![],
        sources_used: vec![],
        confidence: 0.0,
        graph_chain: vec![],
        gaps: vec![],
        synthesizer: EXTRACTIVE.into(),
    }
}

pub fn extractive_answer(question: &str, hits: &[SearchResult]) -> Answer {
    if hits.is_empty() {
        return empty_answer(question);
    }
    let citations = citations_from_hits(hits);
    let body = citations
        .iter()
        .take(5)
        .map(|c| {
            format!(
                "- {} ({}/{}): {}",
                c.title, c.source, c.source_id, c.excerpt
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    Answer {
        question: question.into(),
        answer: format!("Based on indexed atoms:\n{body}"),
        sources_used: citations.iter().map(|c| c.source.clone()).collect(),
        citations,
        confidence: confidence_from_hits(hits),
        graph_chain: graph_chain_from_hits(hits),
        gaps: vec![],
        synthesizer: EXTRACTIVE.into(),
    }
}

fn citations_from_hits(hits: &[SearchResult]) -> Vec<Citation> {
    hits.iter()
        .take(MAX_HITS)
        .map(|r| {
            let excerpt: String = if !r.atom.summary.is_empty() {
                r.atom.summary.chars().take(EXCERPT_CAP).collect()
            } else {
                r.atom.content.chars().take(EXCERPT_CAP).collect()
            };
            Citation::from_atom(&r.atom, excerpt)
        })
        .collect()
}

/// Ordered unique source_ids: primary hits first, then multi_hop inserts (#74).
/// Not a graph edge walk — use for provenance, not path reconstruction.
pub fn graph_chain_from_hits(hits: &[SearchResult]) -> Vec<String> {
    let mut out = Vec::new();
    let push_unique = |out: &mut Vec<String>, sid: &str| {
        if !out.iter().any(|s| s == sid) {
            out.push(sid.to_string());
        }
    };
    for r in hits.iter().take(MAX_HITS) {
        if r.matched_by.iter().any(|m| m == "multi_hop") {
            continue;
        }
        push_unique(&mut out, &r.atom.source_id);
    }
    for r in hits.iter().take(MAX_HITS) {
        if !r.matched_by.iter().any(|m| m == "multi_hop") {
            continue;
        }
        push_unique(&mut out, &r.atom.source_id);
    }
    out
}

fn confidence_from_hits(hits: &[SearchResult]) -> f64 {
    if hits.is_empty() {
        return 0.0;
    }
    let mean: f64 = hits.iter().take(5).map(|h| h.score).sum::<f64>() / hits.len().min(5) as f64;
    (mean.clamp(0.0, 1.0) * 0.85 + 0.1).clamp(0.0, 1.0)
}

/// Aggregate distinct sources that match a topic (who_knows).
pub fn who_knows_from_hits(hits: &[SearchResult]) -> Vec<WhoKnowsEntry> {
    let mut out: Vec<WhoKnowsEntry> = Vec::new();
    for r in hits {
        if let Some(existing) = out.iter_mut().find(|e| e.source == r.atom.source) {
            if existing.sample_titles.len() < 3
                && !existing.sample_titles.iter().any(|t| t == &r.atom.title)
            {
                existing.sample_titles.push(r.atom.title.clone());
            }
            existing.hit_count += 1;
            continue;
        }
        out.push(WhoKnowsEntry {
            source: r.atom.source.clone(),
            hit_count: 1,
            sample_titles: vec![r.atom.title.clone()],
        });
    }
    out
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WhoKnowsEntry {
    pub source: String,
    pub hit_count: usize,
    pub sample_titles: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::KnowledgeAtom;
    use chrono::Utc;
    use std::collections::HashMap;

    fn hit(title: &str, content: &str, score: f64) -> SearchResult {
        SearchResult {
            atom: KnowledgeAtom {
                id: title.into(),
                source: "markdown".into(),
                source_id: format!("{title}.md"),
                title: title.into(),
                summary: String::new(),
                content: content.into(),
                question: None,
                resolution: None,
                tags: vec![],
                soft_labels: vec![],
                source_updated_at: Utc::now(),
                indexed_at: Utc::now(),
                embedding: None,
                metadata: HashMap::new(),
                ..Default::default()
            },
            score,
            rank: 1,
            matched_by: vec!["fts".into()],
            degraded: Vec::new(),
        }
    }

    #[tokio::test]
    async fn empty_hits_zero_confidence() {
        let s = ExtractiveSynthesizer::new();
        let a = s.synthesize("q", &[]).await.unwrap();
        assert_eq!(a.confidence, 0.0);
        assert!(a.citations.is_empty());
    }

    #[tokio::test]
    async fn extractive_includes_excerpt() {
        let s = ExtractiveSynthesizer::new();
        let hits = vec![hit("Deploy", "fixture-ops-runbook checklist", 0.8)];
        let a = s.synthesize("ops?", &hits).await.unwrap();
        assert!(a.answer.contains("Deploy") || a.answer.contains("fixture-ops-runbook"));
        assert_eq!(a.citations.len(), 1);
        assert!(a.confidence > 0.0);
    }

    /// Serve one canned chat-completions response on loopback.
    async fn fake_chat(status: u16, body: &'static str) -> String {
        let app = axum::Router::new().route(
            "/chat",
            axum::routing::post(move || async move {
                (axum::http::StatusCode::from_u16(status).unwrap(), body)
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        format!("http://{addr}/chat")
    }

    fn openrouter_at(url: String) -> OpenRouterSynthesizer {
        let mut s = OpenRouterSynthesizer::new("sk-or-v1-testkey123".into(), "m".into());
        s.url = url;
        s
    }

    async fn synthesizer_of(s: &dyn Synthesizer, hits: &[SearchResult]) -> serde_json::Value {
        let answer = s.synthesize("ops?", hits).await.unwrap();
        serde_json::to_value(answer).unwrap()["synthesizer"].clone()
    }

    #[tokio::test]
    async fn answers_name_the_path_that_produced_the_text() {
        let hits = vec![hit("Deploy", "fixture-ops-runbook checklist", 0.8)];
        let extractive = ExtractiveSynthesizer::new();
        assert_eq!(synthesizer_of(&extractive, &hits).await, "extractive");
        assert_eq!(synthesizer_of(&extractive, &[]).await, "extractive");

        let ok = fake_chat(200, r#"{"choices":[{"message":{"content":"prose"}}]}"#).await;
        let live = openrouter_at(ok);
        assert_eq!(synthesizer_of(&live, &hits).await, "openrouter");
        // No hits means no model call, so no model is credited.
        assert_eq!(synthesizer_of(&live, &[]).await, "extractive");
    }

    #[tokio::test]
    async fn openrouter_fallbacks_report_extractive() {
        let hits = vec![hit("Deploy", "fixture-ops-runbook checklist", 0.8)];
        for (status, body) in [
            (401, r#"{"error":{"message":"bad key"}}"#),
            (500, "boom"),
            (200, r#"{"choices":[{"message":{"content":"  "}}]}"#),
        ] {
            let s = openrouter_at(fake_chat(status, body).await);
            assert_eq!(synthesizer_of(&s, &hits).await, "extractive", "{status}");
        }
    }

    #[tokio::test]
    async fn citations_carry_the_atom_id_but_not_for_web_hits() {
        let mut web = hit("Web", "from the web", 0.5);
        web.atom.id = "web-0123456789abcdef".into();
        web.atom.source = "web".into();
        let hits = vec![hit("Deploy", "checklist", 0.8), web];
        let answer = ExtractiveSynthesizer::new()
            .synthesize("q", &hits)
            .await
            .unwrap();
        let v = serde_json::to_value(answer).unwrap();
        assert_eq!(v["citations"][0]["atom_id"], "Deploy");
        // Web pseudo-hits are never stored, so there is no atom to open.
        assert!(v["citations"][1].get("atom_id").is_none());
    }

    #[test]
    fn who_knows_aggregates_sources() {
        let hits = vec![hit("A", "x", 0.5), hit("B", "y", 0.4)];
        let w = who_knows_from_hits(&hits);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].source, "markdown");
        assert_eq!(w[0].hit_count, 2);
    }

    #[test]
    fn graph_chain_lists_primary_then_multi_hop() {
        let mut primary = hit("Seed", "primary doc", 0.9);
        primary.matched_by = vec!["fts".into()];
        let mut unrelated = hit("Noise", "unrelated primary", 0.85);
        unrelated.matched_by = vec!["vector".into()];
        let mut hop = hit("Related", "tag hop insert", 0.7);
        hop.matched_by = vec!["multi_hop".into()];
        // Score order would put Noise before Related; chain must still be
        // primaries then hops, not raw score order as a fake path.
        let chain = graph_chain_from_hits(&[primary, unrelated, hop]);
        assert_eq!(
            chain,
            vec![
                "Seed.md".to_string(),
                "Noise.md".to_string(),
                "Related.md".to_string()
            ]
        );
    }

    /// Test-only synthesizer that returns fixed prose while preserving citations.
    struct FixedSynthesizer {
        prose: String,
    }

    impl FixedSynthesizer {
        fn new(prose: impl Into<String>) -> Self {
            Self {
                prose: prose.into(),
            }
        }
    }

    #[async_trait::async_trait]
    impl Synthesizer for FixedSynthesizer {
        fn name(&self) -> &str {
            "fixed"
        }

        fn is_live(&self) -> bool {
            false
        }

        async fn synthesize(&self, question: &str, hits: &[SearchResult]) -> Result<Answer> {
            if hits.is_empty() {
                return Ok(empty_answer(question));
            }
            let citations = citations_from_hits(hits);
            Ok(Answer {
                question: question.into(),
                answer: format!("{} (hits: {})", self.prose, hits.len()),
                sources_used: citations.iter().map(|c| c.source.clone()).collect(),
                citations,
                confidence: confidence_from_hits(hits),
                graph_chain: graph_chain_from_hits(hits),
                gaps: vec![],
                synthesizer: "fixed".into(),
            })
        }
    }

    #[tokio::test]
    async fn fixed_synthesizer_returns_preset_prose_and_citations() {
        let s = FixedSynthesizer::new("Mock synthesis result");
        let hits = vec![hit("Deploy", "fixture-ops-runbook checklist", 0.8)];
        let a = s.synthesize("what is ops?", &hits).await.unwrap();
        assert!(a.answer.contains("Mock synthesis result"));
        assert!(a.answer.contains("hits: 1"));
        assert_eq!(a.citations.len(), 1);
        assert_eq!(a.citations[0].source, "markdown");
        assert!(a.confidence > 0.0);
    }

    #[test]
    fn synthesizer_from_env_uses_key_file_when_no_env() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("openrouter.key");
        std::fs::write(&path, "sk-or-v1-fromfile123\n").unwrap();
        let path_s: &'static str = Box::leak(path.to_string_lossy().into_owned().into_boxed_str());
        let _env = crate::testutil::EnvGuard::apply(&[
            ("OPENROUTER_API_KEY", None),
            ("KURULTAI_API_KEY", None),
            ("KURULTAI_API_KEY_FILE", Some(path_s)),
        ]);
        let s = synthesizer_from_env(None);
        assert!(s.is_live(), "key file must enable the synthesizer");
        assert_eq!(s.name(), "openrouter");
    }

    #[test]
    fn synthesizer_from_env_extractive_without_any_key() {
        let _env = crate::testutil::EnvGuard::apply(&[
            ("OPENROUTER_API_KEY", None),
            ("KURULTAI_API_KEY", None),
            (
                "KURULTAI_API_KEY_FILE",
                Some("/nonexistent/kurultai-no-key"),
            ),
        ]);
        assert!(!synthesizer_from_env(None).is_live());
    }

    #[test]
    fn env_key_wins_over_key_file_and_swap_goes_live() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("openrouter.key");
        std::fs::write(&path, "sk-or-v1-fromfile123").unwrap();
        let path_s: &'static str = Box::leak(path.to_string_lossy().into_owned().into_boxed_str());
        let _env = crate::testutil::EnvGuard::apply(&[
            ("OPENROUTER_API_KEY", Some("sk-or-v1-fromenv456")),
            ("KURULTAI_API_KEY", None),
            ("KURULTAI_API_KEY_FILE", Some(path_s)),
        ]);
        let holder = crate::security::KeyHolder::resolve();
        assert_eq!(holder.get().unwrap().expose(), "sk-or-v1-fromenv456");
        // A Connect swap updates the file slot but never overrides env.
        holder.set_file_key("sk-or-v1-swapped789");
        assert_eq!(holder.get().unwrap().expose(), "sk-or-v1-fromenv456");
    }

    #[test]
    fn swap_makes_empty_synthesizer_live() {
        let holder = crate::security::KeyHolder::default();
        let s = synthesizer_with_holder(None, holder.clone());
        assert!(!s.is_live());
        holder.set_file_key("sk-or-v1-swapped789");
        assert!(s.is_live());
    }
}
