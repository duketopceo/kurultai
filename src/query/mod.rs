//! Query pipeline: hybrid retrieval (Phase 2) and synthesis (Phase 3).

mod context;
mod gaps;
mod hybrid;
mod rrf;

#[cfg(all(test, feature = "blood-core"))]
pub(crate) use context::{chunk_coords, hit_excerpt, merge_budgeted, neighbor_snippet};
pub use context::{expand_markdown_context, expand_markdown_context_scoped};
pub use gaps::analyze_gaps;
pub(crate) use hybrid::clip_query;
#[cfg(all(test, feature = "blood-core"))]
pub(crate) use hybrid::{apply_quality_score_boost, apply_soft_label_boost};
pub use hybrid::{
    hybrid_search, hybrid_search_filtered, hybrid_search_outcome, stamp_degraded, HybridOutcome,
};
pub use rrf::{candidate_limit, fuse_rrf, fuse_rrf_ids, FusedId, RRF_K};
