//! Structured source contract (#133): optional atoms plus typed objects and
//! edges, with a JSON catalog reference adapter.
//!
//! Use atoms for prose. Use objects and edges for things with stable identity
//! and fields (tables, columns, datasets, services) and typed relationships
//! between them, so catalogs do not get flattened into search-only text.

use crate::connectors::{Connector, Listing, Manifest, PollResult, Scan};
use crate::error::{KurultaiError, Result};
use crate::security::validate_readable_path;
use crate::types::{KnowledgeAtom, SourceConfig};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;

const MAX_CATALOG_BYTES: u64 = 16 * 1024 * 1024;

fn empty_attributes() -> Value {
    json!({})
}

fn default_confidence() -> f32 {
    1.0
}

/// One typed object emitted by a structured source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StructuredObject {
    pub id: String,
    pub kind: String,
    pub name: String,
    #[serde(default = "empty_attributes")]
    pub attributes: Value,
}

/// One typed relationship between objects in the same structured source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StructuredEdge {
    pub from_id: String,
    pub to_id: String,
    pub rel: String,
    #[serde(default = "default_confidence")]
    pub confidence: f32,
}

/// What a structured sync returns. `atoms` is optional: leave it empty for a
/// catalog that has no prose. Existing connectors return atoms only.
#[derive(Debug, Clone, Default)]
pub struct StructuredBatch {
    pub atoms: Vec<KnowledgeAtom>,
    pub objects: Vec<StructuredObject>,
    pub edges: Vec<StructuredEdge>,
}

impl StructuredBatch {
    pub fn is_structured_only(&self) -> bool {
        self.atoms.is_empty() && (!self.objects.is_empty() || !self.edges.is_empty())
    }

    pub fn has_structured(&self) -> bool {
        !self.objects.is_empty() || !self.edges.is_empty()
    }
}

/// Structured sync result with the same optional manifest/cursor as [`Scan`].
#[derive(Debug, Default)]
pub struct StructuredSync {
    pub batch: StructuredBatch,
    pub manifest: Option<Manifest>,
    pub cursor: Option<String>,
}

/// Reference adapter: a single JSON file containing `objects` and `edges`.
///
/// ```toml
/// [sources.warehouse]
/// kind = "catalog"
/// path = "/path/to/catalog.json"
/// ```
///
/// ```json
/// {
///   "objects": [
///     {"id": "public.users", "kind": "table", "name": "users",
///      "attributes": {"schema": "public"}}
///   ],
///   "edges": [
///     {"from_id": "public.orders", "to_id": "public.users",
///      "rel": "references"}
///   ]
/// }
/// ```
pub struct CatalogConnector {
    source_name: String,
    path: Option<PathBuf>,
}

impl CatalogConnector {
    pub fn new() -> Self {
        Self {
            source_name: "catalog".into(),
            path: None,
        }
    }

    fn path(&self) -> Result<&std::path::Path> {
        self.path
            .as_deref()
            .ok_or_else(|| KurultaiError::connector(&self.source_name, "not initialized"))
    }

    pub(crate) fn validate_config(config: &SourceConfig) -> Result<()> {
        let path = config
            .extra
            .get("path")
            .or_else(|| config.extra.get("root_path"))
            .ok_or_else(|| {
                KurultaiError::connector(&config.name, "path required for catalog source")
            })?;
        let resolved = validate_readable_path(path, "catalog path")?;
        if !resolved.is_file() {
            return Err(KurultaiError::connector(
                &config.name,
                format!("catalog path is not a file: {}", resolved.display()),
            ));
        }
        Ok(())
    }

    fn load_batch(&self) -> Result<StructuredBatch> {
        let path = self.path()?;
        let meta = std::fs::metadata(path).map_err(|e| {
            KurultaiError::connector(&self.source_name, format!("stat catalog: {e}"))
        })?;
        if meta.len() > MAX_CATALOG_BYTES {
            return Err(KurultaiError::connector(
                &self.source_name,
                format!(
                    "catalog is {} bytes; limit is {} bytes",
                    meta.len(),
                    MAX_CATALOG_BYTES
                ),
            ));
        }
        let raw = std::fs::read_to_string(path).map_err(|e| {
            KurultaiError::connector(&self.source_name, format!("read catalog: {e}"))
        })?;
        let file: CatalogFile = serde_json::from_str(&raw).map_err(|e| {
            KurultaiError::connector(&self.source_name, format!("parse catalog JSON: {e}"))
        })?;
        Ok(StructuredBatch {
            atoms: Vec::new(),
            objects: file.objects,
            edges: file.edges,
        })
    }
}

impl Default for CatalogConnector {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Deserialize)]
struct CatalogFile {
    #[serde(default)]
    objects: Vec<StructuredObject>,
    #[serde(default)]
    edges: Vec<StructuredEdge>,
}

#[async_trait]
impl Connector for CatalogConnector {
    fn name(&self) -> &str {
        "catalog"
    }

    fn listing(&self) -> Listing {
        Listing::Partial
    }

    async fn init(&mut self, config: &SourceConfig) -> Result<()> {
        self.source_name = config.name.clone();
        let raw = config
            .extra
            .get("path")
            .or_else(|| config.extra.get("root_path"))
            .ok_or_else(|| {
                KurultaiError::connector(&config.name, "path required for catalog source")
            })?;
        let resolved = validate_readable_path(raw, "catalog path")?;
        if !resolved.is_file() {
            return Err(KurultaiError::connector(
                &config.name,
                format!("catalog path is not a file: {}", resolved.display()),
            ));
        }
        tracing::debug!(path = %resolved.display(), "catalog connector initialized");
        self.path = Some(resolved);
        Ok(())
    }

    async fn poll(&self) -> Result<Vec<KnowledgeAtom>> {
        self.full_sync().await
    }

    async fn poll_with_cursor(&self, cursor: Option<&str>) -> Result<PollResult> {
        let sync = self.structured_sync(false, cursor).await?;
        Ok(PollResult {
            atoms: sync.batch.atoms,
            cursor: sync.cursor,
        })
    }

    async fn full_sync(&self) -> Result<Vec<KnowledgeAtom>> {
        Ok(self.structured_sync(true, None).await?.batch.atoms)
    }

    async fn scan(&self) -> Result<Scan> {
        let sync = self.structured_sync(true, None).await?;
        Ok(Scan {
            atoms: sync.batch.atoms,
            manifest: sync.manifest,
            cursor: sync.cursor,
        })
    }

    async fn structured_sync(&self, _full: bool, _cursor: Option<&str>) -> Result<StructuredSync> {
        Ok(StructuredSync {
            batch: self.load_batch()?,
            manifest: None,
            cursor: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::fs;

    fn config(path: &std::path::Path) -> SourceConfig {
        SourceConfig {
            name: "warehouse".into(),
            kind: crate::types::SourceKind::Catalog,
            enabled: true,
            poll_interval_secs: 60,
            extra: HashMap::from([("path".into(), path.to_string_lossy().into_owned())]),
        }
    }

    #[tokio::test]
    async fn catalog_loads_objects_and_edges() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("catalog.json");
        fs::write(
            &path,
            r#"{
              "objects": [
                {"id": "public.users", "kind": "table", "name": "users",
                 "attributes": {"schema": "public"}}
              ],
              "edges": [
                {"from_id": "public.orders", "to_id": "public.users",
                 "rel": "references", "confidence": 0.9}
              ]
            }"#,
        )
        .unwrap();
        let mut connector = CatalogConnector::new();
        connector.init(&config(&path)).await.unwrap();
        let scan = connector.structured_sync(true, None).await.unwrap();
        assert!(scan.batch.atoms.is_empty());
        assert_eq!(scan.batch.objects.len(), 1);
        assert_eq!(scan.batch.objects[0].attributes["schema"], "public");
        assert_eq!(scan.batch.edges[0].rel, "references");
        assert_eq!(scan.batch.edges[0].confidence, 0.9);
    }

    #[tokio::test]
    async fn catalog_rejects_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let err = CatalogConnector::validate_config(&config(&dir.path().join("missing.json")))
            .unwrap_err();
        assert!(err.to_string().contains("catalog path"));
    }
}
