pub mod activity;
pub mod app;
pub mod art;
#[cfg(feature = "blood-core")]
pub mod blood_core;
pub mod brain;
pub mod config;
pub mod connectors;
pub mod daemon;
pub mod distill;
pub mod doctor;
pub mod embed;
pub mod environment;
pub mod error;
pub mod export;
pub mod features;
pub mod hashutil;
pub mod http;
pub mod ingest;
pub mod logging;
pub mod mcp;
pub mod memory;
pub mod metrics;
pub mod ontology;
pub mod pipeline;
pub mod project;
pub mod quality;
pub mod query;
pub mod rerank;
pub mod security;
pub mod store;
pub mod synthesize;
pub mod types;
pub mod write_policy;

pub use environment::Environment;
pub use error::{KurultaiError, Result};

#[cfg(all(test, feature = "blood-core"))]
mod blood_core_tests;
