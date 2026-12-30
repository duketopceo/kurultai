pub mod dayflow;
pub mod github;
pub mod inbox;
pub mod json;
pub mod manifest;
pub mod markdown;
pub mod pond;
pub mod registry;
pub mod structured;

pub use manifest::{DeletionBlock, Manifest, PollResult, RootIdentity, Scan};
pub use registry::ConnectorRegistry;
pub use structured::{
    CatalogConnector, StructuredBatch, StructuredEdge, StructuredObject, StructuredSync,
};

use crate::error::Result;
use crate::types::{KnowledgeAtom, SourceConfig};
use async_trait::async_trait;

/// What a connector's [`Connector::full_sync`] returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listing {
    /// Everything the source currently has. A full index drops stored atoms
    /// that are not in it.
    Complete,
    /// A window onto the source (processed files leave it, rows are capped).
    /// A full index only adds and updates.
    Partial,
}

/// Trait every data source connector must implement.
#[async_trait]
pub trait Connector: Send + Sync {
    /// Name of this connector (matches source config).
    fn name(&self) -> &str;

    /// Initialize the connector with its config.
    async fn init(&mut self, config: &SourceConfig) -> Result<()>;

    /// Fetch the full atom batch. Incremental indexing calls
    /// [`Connector::poll_with_cursor`] instead; cursor-backed connectors may
    /// return only changed files there.
    async fn poll(&self) -> Result<Vec<KnowledgeAtom>>;

    /// Cursor-aware poll used by incremental indexing. Connectors without
    /// cursor support delegate to [`Connector::poll`] and return no next cursor.
    async fn poll_with_cursor(&self, _cursor: Option<&str>) -> Result<PollResult> {
        Ok(PollResult {
            atoms: self.poll().await?,
            cursor: None,
        })
    }

    /// Full re-index: fetch everything this source has.
    async fn full_sync(&self) -> Result<Vec<KnowledgeAtom>>;

    /// [`Connector::full_sync`], plus which files it saw. No manifest unless
    /// the connector reads files.
    async fn scan(&self) -> Result<Scan> {
        Ok(Scan {
            atoms: self.full_sync().await?,
            manifest: None,
            cursor: None,
        })
    }

    /// Structured sync: optional prose atoms plus typed objects and edges.
    /// `full` selects a full scan; otherwise `cursor` drives an incremental
    /// poll. Defaults delegate to the existing atom methods, so existing
    /// connectors return atoms only and keep their manifest/cursor behavior.
    async fn structured_sync(&self, full: bool, cursor: Option<&str>) -> Result<StructuredSync> {
        if full {
            let scan = self.scan().await?;
            Ok(StructuredSync {
                batch: StructuredBatch {
                    atoms: scan.atoms,
                    ..Default::default()
                },
                manifest: scan.manifest,
                cursor: scan.cursor,
            })
        } else {
            let poll = self.poll_with_cursor(cursor).await?;
            Ok(StructuredSync {
                batch: StructuredBatch {
                    atoms: poll.atoms,
                    ..Default::default()
                },
                manifest: None,
                cursor: poll.cursor,
            })
        }
    }

    /// Whether [`Connector::full_sync`] may replace the stored source. Partial
    /// unless a connector really lists everything, so history is never lost by
    /// default.
    fn listing(&self) -> Listing {
        Listing::Partial
    }
}
