//! Query pipeline: hybrid retrieval (Phase 2) and synthesis (Phase 3).

mod context;
mod gaps;
mod hybrid;
mod rrf;

pub use context::{expand_markdown_context, expand_markdown_context_scoped};
pub use gaps::analyze_gaps;
pub(crate) use hybrid::clip_query;
pub use hybrid::{
    hybrid_search, hybrid_search_filtered, hybrid_search_outcome, stamp_degraded, HybridOutcome,
};
pub use rrf::{candidate_limit, fuse_rrf, fuse_rrf_ids, FusedId, RRF_K};
