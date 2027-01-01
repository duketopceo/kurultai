mod file;
mod loader;

pub use file::{FileBrokerConfig, FileConfig, FileGovernorConfig};
pub use loader::{config_path, load_config, load_config_from, load_config_with_env};

/// Canonical on-disk default matching [`FileConfig`] section shape.
pub fn default_config_toml() -> &'static str {
    r#"environment = "dev"

[storage]
path = "~/.local/share/kurultai/dev/store.db"

[embed]
# OpenRouter / cloud (default when an API key is set):
model = "openai/text-embedding-3-large"
dimension = 3072
# Local ONNX alternative (requires: cargo build --features local-embed).
# Replace the two lines above — do not leave conflicting model/dimension active:
# backend = "local"
# model = "AllMiniLML6V2"
# dimension = 384

[runtime]
poll_interval_secs = 300
# mcp_http_secret = "…"   # optional; prefer env KURULTAI_MCP_HTTP_SECRET for daemon MCP HTTP/SSE
# nightly_full_sync_hour = 2
# inactivity_threshold_hours = 24

# CLI presentation — Tono Ring art on human TTY surfaces (status / init / --help).
# auto = TTY only (default); true = always (still width-gated); false = never.
# NO_COLOR keeps monochrome Unicode art; --plain / KURULTAI_PLAIN select ASCII.
# KURULTAI_BANNER=off overrides this setting for machine consumers.
# Art never appears on `kurultai mcp` stdio.
[cli]
# banner = "auto"
"#
}

use crate::error::{KurultaiError, Result};
use crate::types::{Config, SourceKind};
use std::path::{Path, PathBuf};

/// Validate a loaded config before wiring the app.
pub fn validate(config: &Config) -> Result<()> {
    if config.storage_path.trim().is_empty() {
        return Err(KurultaiError::config("storage.path must not be empty"));
    }

    if config.embed_dim == 0 {
        return Err(KurultaiError::config("embed.dimension must be > 0"));
    }

    if config.embed_model.trim().is_empty() {
        return Err(KurultaiError::config("embed.model must not be empty"));
    }

    if let Some(backend) = config.embed_backend.as_deref() {
        let b = backend.trim().to_ascii_lowercase();
        if !matches!(b.as_str(), "local" | "perplexity") {
            return Err(KurultaiError::config(format!(
                "embed.backend must be \"local\", \"perplexity\", or omitted, got {backend:?}"
            )));
        }
    }

    let mut names = std::collections::HashSet::new();
    for source in &config.sources {
        if !names.insert(&source.name) {
            return Err(KurultaiError::config(format!(
                "duplicate source name: {}",
                source.name
            )));
        }

        crate::pipeline::ReconcileMode::for_source(source, false)?;

        if source.enabled && matches!(source.kind, SourceKind::Markdown) {
            let root = source
                .extra
                .get("root_path")
                .or_else(|| source.extra.get("vault_path"))
                .map(String::as_str)
                .unwrap_or("");
            if root.trim().is_empty() {
                return Err(KurultaiError::config(format!(
                    "source '{}' (markdown) requires root_path",
                    source.name
                )));
            }
        }
    }

    crate::connectors::registry::ConnectorRegistry::validate_config(config)
        .map_err(|e| KurultaiError::config(e.to_string()))?;

    Ok(())
}

/// Expand `~` and normalize storage path.
pub fn expand_path(path: &str) -> Result<PathBuf> {
    let expanded = if let Some(rest) = path.strip_prefix("~/") {
        let home = dirs::home_dir()
            .ok_or_else(|| KurultaiError::config("could not resolve home directory"))?;
        home.join(rest)
    } else if path == "~" {
        dirs::home_dir().ok_or_else(|| KurultaiError::config("could not resolve home directory"))?
    } else {
        PathBuf::from(path)
    };

    Ok(expanded)
}

/// Resolve and create parent dirs for the storage database.
pub fn ensure_storage_parent(storage_path: &Path) -> Result<()> {
    if let Some(parent) = storage_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environment::Environment;
    use crate::types::Config;

    #[test]
    fn validate_rejects_empty_storage() {
        let config = Config {
            environment: Environment::Dev,
            sources: vec![],
            storage_path: "  ".into(),
            embed_model: "model".into(),
            embed_dim: 3072,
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
        assert!(validate(&config).is_err());
    }

    #[test]
    fn validate_reports_malformed_connector_config_as_config_error() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let cfg = dir.path().join("config.toml");
        std::fs::write(
            &cfg,
            format!(
                r#"
environment = "dev"
[storage]
path = "{}"
[embed]
model = "m"
dimension = 4
[sources.code]
kind = "github"
enabled = true
root_path = "{}"
repos = "not-owner-repo"
"#,
                dir.path().join("store.db").display(),
                root.display()
            ),
        )
        .unwrap();
        let err = crate::config::load_config_from(&cfg).unwrap_err();
        let message = err.to_string();
        assert!(message.starts_with("configuration error:"), "{message}");
        assert!(message.contains("owner/repo"), "{message}");

        let missing = dir.path().join("missing");
        let cfg = dir.path().join("missing-root.toml");
        std::fs::write(
            &cfg,
            format!(
                r#"
environment = "dev"
[storage]
path = "{}"
[embed]
model = "m"
dimension = 4
[sources.notes]
kind = "markdown"
enabled = true
root_path = "{}"
"#,
                dir.path().join("store.db").display(),
                missing.display()
            ),
        )
        .unwrap();
        let err = crate::config::load_config_from(&cfg).unwrap_err();
        let message = err.to_string();
        assert!(message.starts_with("configuration error:"), "{message}");
        assert!(message.contains("markdown root"), "{message}");
    }
}
