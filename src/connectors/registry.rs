use crate::connectors::dayflow::DayflowConnector;
use crate::connectors::github::GitHubConnector;
use crate::connectors::inbox::InboxConnector;
use crate::connectors::json::JsonConnector;
use crate::connectors::markdown::MarkdownConnector;
use crate::connectors::pond::PondConnector;
use crate::connectors::structured::CatalogConnector;
use crate::connectors::Connector;
use crate::error::{KurultaiError, Result};
use crate::types::{Config, SourceKind};
use std::collections::HashMap;

/// Factory + registry for source connectors.
///
/// New connectors register here — callers never match on `SourceKind` directly.
pub struct ConnectorRegistry {
    connectors: HashMap<String, Box<dyn Connector>>,
}

impl ConnectorRegistry {
    pub fn new() -> Self {
        Self {
            connectors: HashMap::new(),
        }
    }

    /// Validate enabled source configuration without constructing connectors.
    pub fn validate_config(config: &Config) -> Result<()> {
        for source in config.sources.iter().filter(|s| s.enabled) {
            match source.kind {
                SourceKind::Markdown => MarkdownConnector::validate_config(source)?,
                SourceKind::Dayflow => DayflowConnector::validate_config(source)?,
                SourceKind::Pond => {}
                SourceKind::GitHub => GitHubConnector::validate_config(source)?,
                SourceKind::Json => JsonConnector::validate_config(source)?,
                SourceKind::Inbox => InboxConnector::validate_config(source)?,
                SourceKind::Catalog => CatalogConnector::validate_config(source)?,
                SourceKind::Custom(ref name) => {
                    return Err(KurultaiError::connector(name, "unknown custom connector"));
                }
            }
        }
        Ok(())
    }

    /// Build connectors from config, initializing each enabled source.
    pub async fn from_config(config: &Config) -> Result<Self> {
        let mut registry = Self::new();

        for source in config.sources.iter().filter(|s| s.enabled) {
            let mut connector = build_connector(&source.kind)?;
            connector
                .init(source)
                .await
                .map_err(|e| KurultaiError::connector(&source.name, e.to_string()))?;
            registry.register(source.name.clone(), connector);
            tracing::info!(source = %source.name, kind = ?source.kind, "connector registered");
        }

        Ok(registry)
    }

    pub fn register(&mut self, name: String, connector: Box<dyn Connector>) {
        self.connectors.insert(name, connector);
    }

    pub fn get(&self, name: &str) -> Option<&dyn Connector> {
        self.connectors.get(name).map(|c| c.as_ref())
    }

    pub fn names(&self) -> Vec<&str> {
        self.connectors.keys().map(String::as_str).collect()
    }

    pub fn len(&self) -> usize {
        self.connectors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.connectors.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &dyn Connector)> {
        self.connectors
            .iter()
            .map(|(name, connector)| (name.as_str(), connector.as_ref()))
    }
}

impl Default for ConnectorRegistry {
    fn default() -> Self {
        Self::new()
    }
}

fn build_connector(kind: &SourceKind) -> Result<Box<dyn Connector>> {
    let connector: Box<dyn Connector> = match kind {
        SourceKind::Markdown => Box::new(MarkdownConnector::new()),
        SourceKind::Dayflow => Box::new(DayflowConnector::new()),
        SourceKind::Pond => Box::new(PondConnector::new()),
        SourceKind::GitHub => Box::new(GitHubConnector::new()),
        SourceKind::Json => Box::new(JsonConnector::new()),
        SourceKind::Inbox => Box::new(InboxConnector::new()),
        SourceKind::Catalog => Box::new(CatalogConnector::new()),
        SourceKind::Custom(name) => {
            return Err(KurultaiError::connector(name, "unknown custom connector"));
        }
    };
    Ok(connector)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environment::Environment;
    use crate::types::{Config, SourceConfig};
    use std::collections::HashMap;

    #[tokio::test]
    async fn from_config_registers_enabled_markdown_only() {
        let config = Config {
            environment: Environment::Dev,
            sources: vec![
                SourceConfig {
                    name: "notes".into(),
                    kind: SourceKind::Markdown,
                    enabled: true,
                    poll_interval_secs: 60,
                    extra: HashMap::from([(
                        "root_path".into(),
                        env!("CARGO_MANIFEST_DIR").to_string() + "/tests/fixtures/vault",
                    )]),
                },
                SourceConfig {
                    name: "disabled".into(),
                    kind: SourceKind::Markdown,
                    enabled: false,
                    poll_interval_secs: 60,
                    extra: HashMap::from([("root_path".into(), "/tmp".into())]),
                },
            ],
            storage_path: "/tmp/kurultai-test.db".into(),
            embed_model: "openai/text-embedding-3-large".into(),
            embed_dim: 4,
            embed_backend: None,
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

        let registry = ConnectorRegistry::from_config(&config).await.unwrap();
        assert_eq!(registry.len(), 1);
        assert!(registry.get("notes").is_some());
        assert!(registry.get("disabled").is_none());
    }

    #[test]
    fn validate_config_rejects_missing_root_only_when_enabled() {
        let source = |enabled| SourceConfig {
            name: "notes".into(),
            kind: SourceKind::Markdown,
            enabled,
            poll_interval_secs: 60,
            extra: HashMap::new(),
        };
        let mut config = Config {
            environment: Environment::Dev,
            sources: vec![source(false)],
            storage_path: "/tmp/kurultai-test.db".into(),
            embed_model: "m".into(),
            embed_dim: 4,
            embed_backend: None,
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
        ConnectorRegistry::validate_config(&config).unwrap();
        config.sources[0].enabled = true;
        assert!(ConnectorRegistry::validate_config(&config).is_err());
    }

    #[tokio::test]
    async fn from_config_registers_github() {
        let root = env!("CARGO_MANIFEST_DIR").to_string() + "/tests/fixtures/code_repo";
        let config = Config {
            environment: Environment::Dev,
            sources: vec![SourceConfig {
                name: "code".into(),
                kind: SourceKind::GitHub,
                enabled: true,
                poll_interval_secs: 60,
                extra: HashMap::from([("root_path".into(), root)]),
            }],
            storage_path: "/tmp/kurultai-test.db".into(),
            embed_model: "m".into(),
            embed_dim: 4,
            embed_backend: None,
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
        let registry = ConnectorRegistry::from_config(&config).await.unwrap();
        assert_eq!(registry.len(), 1);
        assert!(registry.get("code").is_some());
    }

    #[tokio::test]
    async fn from_config_rejects_unimplemented_kinds() {
        let config = Config {
            environment: Environment::Dev,
            sources: vec![SourceConfig {
                name: "tt".into(),
                kind: SourceKind::Custom("tt".into()),
                enabled: true,
                poll_interval_secs: 60,
                extra: HashMap::new(),
            }],
            storage_path: "/tmp/kurultai-test.db".into(),
            embed_model: "m".into(),
            embed_dim: 4,
            embed_backend: None,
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
        match ConnectorRegistry::from_config(&config).await {
            Ok(_) => panic!("expected unimplemented connector error"),
            Err(err) => assert!(err.to_string().contains("unknown custom connector")),
        }
    }
}
