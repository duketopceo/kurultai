---
index: kurultai/v1
folder: src/query
parent: src/INDEX.md
updated: 2026-12-29
version: 5
---

# `src/query`

**Does:** FTS/hybrid search + RRF
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`context.rs`](context.rs) | Ask context assembly | `src/brain` · `src/error` · `src/store` · `src/types` | `src/query/hybrid.rs` | 2026-12-29 | 5 | 2026-12-29 batched `get_chunk_neighbors` expansion · 2026-12-25 neighbor text follows `atom_visible` · 2026-12-25 neighbor lookups pick the caller's team row (#115) |
| [`gaps.rs`](gaps.rs) | Deterministic ask gap analysis (no/thin/quarantine-only coverage, unmatched terms) | `src/types` | `src/mcp/brain.rs` · `src/query/mod.rs` | 2026-12-25 | 2 | 2026-12-25 test fixture gains `degraded` · 2026-10-02 added |
| [`hybrid.rs`](hybrid.rs) | FTS + vector hybrid retrieval with optional Blood RRF fusion and ranking dispatch with Rust fallback | `src/blood_core` · `src/brain` · `src/embed` · `src/error` · `src/ingest` · `src/query` | — | 2026-12-29 | 6 | 2026-12-29 preserve degraded-arm outcome and query clipping with Blood dispatch · 2026-12-28 dispatch RRF fusion and post-RRF ranking operations to Blood behind blood-core feature and runtime flag · 2026-12-25 queries clipped to 4096 chars (#614) · 2026-12-25 unconfigured live reranker test · 2026-12-25 `HybridOutcome` reports failed retrieval arms |
| [`mod.rs`](mod.rs) | Query module re-exports with Blood test hooks | — | `src/query/hybrid.rs` | 2026-12-29 | 6 | 2026-12-29 retain main `clip_query` and degraded-outcome exports alongside Blood test hooks · 2026-12-25 export `clip_query` · 2026-12-25 remove unused `QueryEngine` / `HybridQueryEngine` · 2026-12-25 export degraded-outcome search |
| [`rrf.rs`](rrf.rs) | Reciprocal Rank Fusion | `src/types` | `src/query/hybrid.rs` | 2026-12-25 | 2 | 2026-12-25 results start with empty `degraded` · 2026-08-16 indexed (v1 seed) |

## Recent

- 2026-12-29 — hybrid retrieval preserves main clipping and degraded outcomes while dispatching RRF fusion and ranking to Blood
- 2026-12-28 — hybrid retrieval dispatches validated RRF fusion and post-RRF ranking operations through Blood behind the default-off feature and flag
- 2026-12-29 — `context.rs`: batched `get_chunk_neighbors` neighbor expansion (U6)
- 2026-12-25 — `hybrid.rs`: queries clipped to 4096 chars; `mod.rs`: export `clip_query` (#614)
- 2026-12-25 — dead code: unused `HybridQueryEngine` removed
- 2026-12-25 — `hybrid.rs`: unconfigured live reranker test
- 2026-12-25 — with `provenance_scope` on, by-id reads and writes, neighbor text, ontology listings, collection rows and activity follow the seat scope
- 2026-12-25 — `context.rs`: neighbor lookups pick the caller's team row (#115)
- 2026-12-25 — `hybrid.rs`: `HybridOutcome` reports failed retrieval arms · `rrf.rs`: results start with empty `degraded` · `mod.rs`: export degraded-outcome search · `gaps.rs`: test fixture gains `degraded`
- 2026-12-25 — `context.rs`: `expand_markdown_context_scoped` keeps other teams' neighbor chunks out of summaries (#115)
- 2026-10-02 — `gaps.rs` added: `analyze_gaps(question, hits)` → `Answer.gaps`; wired into `HybridQueryEngine::ask` + `Brain::ask_with_team`/`ask_with_web`
- 2026-08-16 — indexed this folder (v1 seed)
