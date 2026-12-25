//! Owner-editable settings persisted in the store and applied without restart.
//!
//! Precedence: store override > environment > config file > built-in default,
//! except that a feature switched off in the environment stays off.
//! Removing an override falls back to the next layer. Secrets never live here:
//! API keys stay in the environment or the 0600 key file.

use crate::error::{KurultaiError, Result};
use crate::eval::judge::{judge_from_env, DecisionAnswers, Judge, Question};
use crate::rerank::{OpenRouterReranker, Reranker};
use crate::security::KeyHolder;
use crate::web::{WebHit, WebSearcher};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock, RwLock};

pub const SYNTHESIZER_MODEL: &str = "synthesizer.model";
pub const RERANKER_MODEL: &str = "reranker.model";
pub const JUDGE_MODEL: &str = "judge.model";
pub const JUDGE_ENABLED: &str = "judge.enabled";
pub const FEATURE_WEB_SEARCH: &str = "feature.web_search";
pub const REPOS_PREFIX: &str = "repos.";

/// Feature ids that may be flipped live. Containment flags are deliberately absent.
pub const EDITABLE_FEATURES: &[&str] = &["web_search"];

const MAX_MODEL_LEN: usize = 128;
const MAX_REPOS: usize = 200;
/// GitHub's own limits.
const MAX_OWNER_LEN: usize = 39;
const MAX_REPO_LEN: usize = 100;

/// Store overrides shared by every consumer in this process.
#[derive(Clone, Default)]
pub struct Overrides(Arc<RwLock<BTreeMap<String, String>>>);

impl Overrides {
    pub fn global() -> Self {
        static GLOBAL: OnceLock<Overrides> = OnceLock::new();
        GLOBAL.get_or_init(Overrides::default).clone()
    }

    pub fn get(&self, key: &str) -> Option<String> {
        self.0
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .cloned()
    }

    /// `None` removes the override. A value that does not validate is refused.
    pub fn set(&self, key: &str, value: Option<&str>) -> Result<()> {
        self.apply(&[(key.to_string(), value.map(str::to_string))])
    }

    /// Apply a committed batch so readers never see half of it. One invalid
    /// value refuses the whole batch.
    pub fn apply(&self, changes: &[(String, Option<String>)]) -> Result<()> {
        let checked = changes
            .iter()
            .map(|(key, value)| {
                let value = value.as_deref().map(|v| normalize(key, v)).transpose()?;
                Ok((key, value))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut map = self.0.write().unwrap_or_else(|e| e.into_inner());
        for (key, value) in checked {
            match value {
                Some(v) => map.insert(key.clone(), v),
                None => map.remove(key),
            };
        }
        Ok(())
    }

    /// Replace everything with what the store holds, dropping rows that no
    /// longer validate.
    pub fn load(&self, rows: Vec<(String, String)>) {
        let mut map = self.0.write().unwrap_or_else(|e| e.into_inner());
        map.clear();
        for (key, value) in rows {
            match normalize(&key, &value) {
                Ok(v) => {
                    map.insert(key, v);
                }
                Err(e) => tracing::warn!(%key, error = %e, "ignoring stored setting"),
            }
        }
    }
}

fn invalid(msg: impl Into<String>) -> KurultaiError {
    KurultaiError::config(msg.into())
}

fn model_shape(value: &str) -> Result<String> {
    let value = value.trim();
    // A pasted API key must never be persisted or echoed back as a model name.
    if value.to_ascii_lowercase().starts_with("sk-") || value.starts_with("pplx-api") {
        return Err(invalid("that looks like an API key, not a model id"));
    }
    let ok = !value.is_empty()
        && value.len() <= MAX_MODEL_LEN
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:/@-".contains(c));
    ok.then(|| value.to_string())
        .ok_or_else(|| invalid("model ids use letters, digits and . _ : / @ - (max 128)"))
}

fn repo_part(part: &str, max: usize) -> bool {
    !part.is_empty()
        && part.len() <= max
        && part != "."
        && part != ".."
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// Canonical stored form of `value` for `key`. Unknown keys are refused.
pub fn normalize(key: &str, value: &str) -> Result<String> {
    match key {
        SYNTHESIZER_MODEL | RERANKER_MODEL | JUDGE_MODEL => model_shape(value),
        JUDGE_ENABLED | FEATURE_WEB_SEARCH => match value.trim() {
            "true" => Ok("true".into()),
            "false" => Ok("false".into()),
            _ => Err(invalid(format!("{key} takes true or false"))),
        },
        _ if key
            .strip_prefix(REPOS_PREFIX)
            .is_some_and(|source| !source.is_empty()) =>
        {
            let mut repos: Vec<String> = Vec::new();
            for entry in value.split([',', '\n']).map(str::trim) {
                if entry.is_empty() {
                    continue;
                }
                let ok = entry.split_once('/').is_some_and(|(o, r)| {
                    repo_part(o, MAX_OWNER_LEN) && repo_part(r, MAX_REPO_LEN)
                });
                if !ok {
                    return Err(invalid("every repository must be owner/repo"));
                }
                repos.push(entry.to_ascii_lowercase());
            }
            repos.sort();
            repos.dedup();
            // An empty list would read as "sync everything"; reset instead.
            if repos.is_empty() || repos.len() > MAX_REPOS {
                return Err(invalid(
                    "list 1 to 200 repositories, or reset to the file value",
                ));
            }
            Ok(repos.join(","))
        }
        _ => Err(invalid(format!("{key} is not an editable setting"))),
    }
}

/// Reranker whose model can change at runtime; inert while none is set.
pub struct LiveReranker {
    key: KeyHolder,
    base_model: Option<String>,
    overrides: Overrides,
}

impl LiveReranker {
    pub fn new(key: KeyHolder, base_model: Option<String>, overrides: Overrides) -> Self {
        Self {
            key,
            base_model: base_model.filter(|m| !m.trim().is_empty()),
            overrides,
        }
    }

    fn current(&self) -> Option<OpenRouterReranker> {
        let model = self
            .overrides
            .get(RERANKER_MODEL)
            .or_else(|| self.base_model.clone())?;
        Some(OpenRouterReranker::with_holder(self.key.clone(), model))
    }
}

#[async_trait::async_trait]
impl Reranker for LiveReranker {
    fn name(&self) -> &str {
        match self.current() {
            Some(_) => "openrouter",
            None => "none",
        }
    }

    fn is_live(&self) -> bool {
        self.current().is_some_and(|r| r.is_live())
    }

    async fn rerank(&self, query: &str, candidates: &[(String, String)]) -> Result<Vec<String>> {
        match self.current() {
            Some(r) => r.rerank(query, candidates).await,
            None => Err(KurultaiError::Query("rerank disabled".into())),
        }
    }
}

/// Judge whose enablement and model can change at runtime.
pub struct LiveJudge {
    base_enabled: bool,
    base_model: Option<String>,
    overrides: Overrides,
}

impl LiveJudge {
    pub fn new(base_enabled: bool, base_model: Option<String>, overrides: Overrides) -> Self {
        Self {
            base_enabled,
            base_model,
            overrides,
        }
    }

    fn current(&self) -> Option<Arc<dyn Judge>> {
        let enabled = self
            .overrides
            .get(JUDGE_ENABLED)
            .map_or(self.base_enabled, |v| v == "true");
        enabled.then(|| {
            judge_from_env(
                self.overrides
                    .get(JUDGE_MODEL)
                    .or_else(|| self.base_model.clone()),
            )
        })
    }
}

#[async_trait::async_trait]
impl Judge for LiveJudge {
    fn name(&self) -> &'static str {
        self.current().map_or("null", |j| j.name())
    }

    fn is_live(&self) -> bool {
        self.current().is_some_and(|j| j.is_live())
    }

    async fn decide(
        &self,
        state: &serde_json::Value,
        questions: &[(String, Question)],
    ) -> anyhow::Result<DecisionAnswers> {
        match self.current() {
            Some(j) => j.decide(state, questions).await,
            None => Err(anyhow::anyhow!("judge disabled")),
        }
    }
}

/// Web search behind the live `web_search` feature switch.
pub struct GatedWebSearcher(pub Arc<dyn WebSearcher>);

#[async_trait::async_trait]
impl WebSearcher for GatedWebSearcher {
    fn name(&self) -> &'static str {
        self.0.name()
    }

    fn is_live(&self) -> bool {
        crate::features::enabled("web_search") && self.0.is_live()
    }

    async fn search(&self, query: &str, max_results: usize) -> anyhow::Result<Vec<WebHit>> {
        if !self.is_live() {
            return Ok(Vec::new());
        }
        self.0.search(query, max_results).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_accepts_known_keys_and_refuses_the_rest() {
        assert_eq!(
            normalize(SYNTHESIZER_MODEL, " openai/gpt-4o-mini ").unwrap(),
            "openai/gpt-4o-mini"
        );
        assert_eq!(normalize(JUDGE_ENABLED, "false").unwrap(), "false");
        assert_eq!(
            normalize("repos.code", "B/two\na/One, b/two").unwrap(),
            "a/one,b/two"
        );
        for (key, value) in [
            ("feature.shared_write", "false"),
            ("feature.hub", "true"),
            ("storage.path", "/tmp/x"),
            (JUDGE_ENABLED, "yes please"),
            ("repos.", "a/b"),
            ("repos.code", "../etc"),
            ("repos.code", "a/.."),
            ("repos.code", ""),
        ] {
            assert!(normalize(key, value).is_err(), "{key}={value}");
        }
    }

    #[test]
    fn repo_lists_are_bounded() {
        let ok = |v: &str| normalize("repos.code", v).is_ok();
        assert!(ok(&format!("{}/{}", "o".repeat(39), "r".repeat(100))));
        assert!(!ok(&format!("{}/r", "o".repeat(40))));
        assert!(!ok(&format!("o/{}", "r".repeat(101))));
        let list = |n: usize| {
            (0..n)
                .map(|i| format!("o/r{i}"))
                .collect::<Vec<_>>()
                .join(",")
        };
        assert!(ok(&list(200)));
        assert!(!ok(&list(201)));
    }

    #[test]
    fn model_values_that_look_like_keys_are_refused_without_echo() {
        let err = normalize(SYNTHESIZER_MODEL, "sk-or-v1-abcdef0123456789")
            .unwrap_err()
            .to_string();
        assert!(!err.contains("abcdef"), "{err}");
    }

    #[test]
    fn load_drops_invalid_rows_and_set_none_removes() {
        let o = Overrides::default();
        o.load(vec![
            (JUDGE_ENABLED.into(), "true".into()),
            ("feature.hub".into(), "true".into()),
        ]);
        assert_eq!(o.get(JUDGE_ENABLED).as_deref(), Some("true"));
        assert_eq!(o.get("feature.hub"), None);
        o.set(JUDGE_ENABLED, None).unwrap();
        assert_eq!(o.get(JUDGE_ENABLED), None);
    }

    #[test]
    fn set_and_apply_refuse_what_load_would_drop() {
        let o = Overrides::default();
        for (key, value) in [
            (SYNTHESIZER_MODEL, "sk-or-v1-abcdef0123456789"),
            (JUDGE_ENABLED, "yes"),
            ("feature.hub", "true"),
        ] {
            assert!(o.set(key, Some(value)).is_err(), "{key}");
            assert_eq!(o.get(key), None, "set stored {key}");
            // One bad row refuses the whole batch.
            let batch = [
                (JUDGE_MODEL.into(), Some("some/model".into())),
                (key.into(), Some(value.into())),
            ];
            assert!(o.apply(&batch).is_err(), "{key}");
            assert_eq!(o.get(key), None, "apply stored {key}");
            assert_eq!(o.get(JUDGE_MODEL), None, "apply half-wrote");
        }
    }

    #[test]
    fn live_reranker_follows_the_override() {
        let o = Overrides::default();
        let r = LiveReranker::new(KeyHolder::fixed("k".into()), None, o.clone());
        assert!(!r.is_live());
        o.set(RERANKER_MODEL, Some("some/model")).unwrap();
        assert!(r.is_live());
        assert_eq!(r.name(), "openrouter");
    }
}
