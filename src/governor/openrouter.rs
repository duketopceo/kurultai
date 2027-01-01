//! OpenRouter fast-mode judge for memory partitioning.

use crate::config::FileGovernorConfig;
use crate::error::{KurultaiError, Result};
use crate::governor::prompts::{user_prompt, SYSTEM_PROMPT};
use crate::governor::{
    GovernorCandidate, GovernorOp, MemoryGovernor, RawMemoryPlan, ReconciledPlan, DEFAULT_MODEL,
    DEFAULT_TIMEOUT_MS, ENV_MODEL,
};
use serde::Deserialize;
use std::time::Duration;

const OPENROUTER_CHAT_URL: &str = "https://openrouter.ai/api/v1/chat/completions";

pub struct OpenRouterGovernor {
    key: crate::security::KeyHolder,
    model: String,
    timeout: Duration,
    max_candidates: usize,
    _excerpt_cap: usize,
    client: reqwest::Client,
    url: String,
}

impl OpenRouterGovernor {
    pub fn from_config(cfg: &FileGovernorConfig) -> Self {
        let model = std::env::var(ENV_MODEL)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| cfg.model.clone())
            .unwrap_or_else(|| DEFAULT_MODEL.into());
        let timeout_ms = cfg
            .timeout_ms
            .unwrap_or(DEFAULT_TIMEOUT_MS)
            .clamp(500, 10_000);
        let client = reqwest::Client::builder()
            .timeout(Duration::from_millis(timeout_ms))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            key: crate::security::KeyHolder::global(),
            model,
            timeout: Duration::from_millis(timeout_ms),
            max_candidates: cfg
                .max_candidates
                .unwrap_or(crate::governor::DEFAULT_MAX_CANDIDATES),
            _excerpt_cap: crate::governor::DEFAULT_EXCERPT_CAP_GOVERNOR,
            client,
            url: OPENROUTER_CHAT_URL.into(),
        }
    }

    /// Test hook: custom base URL (wiremock).
    pub fn with_url(mut self, url: String) -> Self {
        self.url = url;
        self
    }

    fn candidate_line(c: &GovernorCandidate) -> String {
        format!(
            "title={}; summary={}; tags={}; source={}; visibility={}; trust_lane={}; project={}",
            c.title,
            c.summary,
            c.tags.join(","),
            c.source,
            c.visibility,
            c.trust_lane,
            c.project
        )
    }

    async fn call_judge(
        &self,
        op: GovernorOp,
        task: &str,
        candidates: &[GovernorCandidate],
    ) -> Result<ReconciledPlan> {
        let slice = &candidates[..candidates.len().min(self.max_candidates)];
        let known_ids: Vec<String> = slice.iter().map(|c| c.id.clone()).collect();
        let pairs: Vec<(String, String)> = slice
            .iter()
            .map(|c| (c.id.clone(), Self::candidate_line(c)))
            .collect();
        let user = user_prompt(op.as_str(), task, &pairs);

        let body = serde_json::json!({
            "model": self.model,
            "messages": [
                {"role": "system", "content": SYSTEM_PROMPT},
                {"role": "user", "content": user}
            ],
            "temperature": 0,
            "response_format": {"type": "json_object"}
        });

        let api_key = self
            .key
            .get()
            .ok_or_else(|| KurultaiError::Query("no OpenRouter API key set".into()))?;

        let resp = self
            .client
            .post(&self.url)
            .bearer_auth(api_key.expose())
            .header("Content-Type", "application/json")
            .header("HTTP-Referer", "https://github.com/duketopceo/kurultai")
            .header("X-Title", "Kurultai")
            .header("X-Kurultai-Governor-Bypass", "1")
            .header("X-MemOrch-Bypass", "1")
            .timeout(self.timeout)
            .json(&body)
            .send()
            .await
            .map_err(|e| KurultaiError::Query(format!("governor request: {e}")))?;

        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| KurultaiError::Query(format!("governor body: {e}")))?;
        if !status.is_success() {
            return Err(KurultaiError::Query(format!(
                "governor HTTP {status}: {}",
                text.chars().take(200).collect::<String>()
            )));
        }

        let parsed: ChatResponse = serde_json::from_str(&text)
            .map_err(|e| KurultaiError::Query(format!("governor response json: {e}")))?;
        let content = parsed
            .choices
            .first()
            .and_then(|c| c.message.content.as_deref())
            .unwrap_or("");
        let raw = parse_plan_json(content)?;
        Ok(raw.reconcile(&known_ids))
    }
}

#[derive(Debug, Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatMessage,
}

#[derive(Debug, Deserialize)]
struct ChatMessage {
    content: Option<String>,
}

fn parse_plan_json(content: &str) -> Result<RawMemoryPlan> {
    let trimmed = content
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    serde_json::from_str::<RawMemoryPlan>(trimmed).map_err(|e| {
        KurultaiError::Query(format!(
            "governor expected JSON plan: {e} (got {})",
            trimmed.chars().take(120).collect::<String>()
        ))
    })
}

#[async_trait::async_trait]
impl MemoryGovernor for OpenRouterGovernor {
    fn name(&self) -> &str {
        "openrouter"
    }

    fn is_live(&self) -> bool {
        self.key.is_set()
    }

    async fn plan(
        &self,
        op: GovernorOp,
        task: &str,
        candidates: &[GovernorCandidate],
    ) -> Result<ReconciledPlan> {
        if candidates.is_empty() {
            return Ok(RawMemoryPlan::default().reconcile(&[]));
        }
        self.call_judge(op, task, candidates).await
    }
}

/// Fail-open wrapper used by [`crate::mcp::brain::BrainService`].
pub async fn plan_fail_open(
    gov: &dyn MemoryGovernor,
    op: GovernorOp,
    task: &str,
    candidates: &[GovernorCandidate],
) -> Result<ReconciledPlan> {
    match gov.plan(op, task, candidates).await {
        Ok(plan) => Ok(plan),
        Err(e) => {
            tracing::warn!(
                op = op.as_str(),
                governor = gov.name(),
                error = %e,
                "memory governor fail-open"
            );
            let ids: Vec<String> = candidates.iter().map(|c| c.id.clone()).collect();
            Ok(RawMemoryPlan {
                active: ids.clone(),
                shadow: vec![],
                unused: vec![],
            }
            .reconcile(&ids))
        }
    }
}

pub fn governor_from_config(cfg: &FileGovernorConfig) -> std::sync::Arc<dyn MemoryGovernor> {
    let inner = OpenRouterGovernor::from_config(cfg);
    if inner.is_live() {
        std::sync::Arc::new(inner)
    } else {
        std::sync::Arc::new(crate::governor::NullGovernor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::governor::GovernorRole;

    fn cand(id: &str) -> GovernorCandidate {
        GovernorCandidate {
            id: id.into(),
            title: id.into(),
            summary: "s".into(),
            excerpt: "e".into(),
            tags: vec![],
            source: "notes".into(),
            visibility: "personal".into(),
            trust_lane: "trusted".into(),
            project: "default".into(),
        }
    }

    #[test]
    fn parse_markdown_fenced_json() {
        let raw =
            parse_plan_json("```json\n{\"active\":[\"a\"],\"shadow\":[],\"unused\":[\"b\"]}\n```")
                .unwrap();
        let plan = raw.reconcile(&["a".into(), "b".into()]);
        assert_eq!(plan.active_count, 1);
        assert_eq!(plan.unused_count, 1);
    }

    async fn fake_chat(status: u16, body: &'static str) -> String {
        let app = axum::Router::new().route(
            "/chat",
            axum::routing::post(move |headers: axum::http::HeaderMap| async move {
                assert_eq!(
                    headers
                        .get("X-Kurultai-Governor-Bypass")
                        .and_then(|v| v.to_str().ok()),
                    Some("1")
                );
                assert_eq!(
                    headers
                        .get("X-MemOrch-Bypass")
                        .and_then(|v| v.to_str().ok()),
                    Some("1")
                );
                (axum::http::StatusCode::from_u16(status).unwrap(), body)
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        format!("http://{addr}/chat")
    }

    fn gov_at(url: String) -> OpenRouterGovernor {
        let base = OpenRouterGovernor::from_config(&FileGovernorConfig::default());
        OpenRouterGovernor {
            key: crate::security::KeyHolder::fixed("sk-or-v1-testkey123".into()),
            url,
            ..base
        }
    }

    #[tokio::test]
    async fn outbound_bypass_headers_and_partition() {
        let url = fake_chat(
            200,
            r#"{"choices":[{"message":{"content":"{\"active\":[\"a\"],\"shadow\":[\"b\"],\"unused\":[]}"}}]}"#,
        )
        .await;
        let plan = gov_at(url)
            .plan(GovernorOp::Ask, "question", &[cand("a"), cand("b")])
            .await
            .unwrap();
        assert_eq!(plan.ordered[0].1, GovernorRole::Active);
        assert_eq!(plan.ordered[1].1, GovernorRole::Shadow);
    }

    #[tokio::test]
    async fn http_500_fail_open_via_wrapper() {
        let url = fake_chat(500, "boom").await;
        let gov = gov_at(url);
        let plan = plan_fail_open(&gov, GovernorOp::Recall, "q", &[cand("x")])
            .await
            .unwrap();
        assert_eq!(plan.active_count, 1);
    }
}
