---
index: kurultai/v1
folder: src/ontology
parent: src/INDEX.md
updated: 2026-12-30
version: 21
---

# `src/ontology`

**Does:** Typed property graph helpers
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`document.rs`](document.rs) | Document identity, code detection, readable titles | `src/hashutil` · `src/types` | `src/ontology/extract.rs` · `src/connectors/github.rs` · `src/ingest/dump.rs` | 2026-12-25 | 1 | 2026-12-25 added |
| [`classify.rs`](classify.rs) | Classifies indexed documents and queues agent-lane proposals, capped and marked per document | `src/security` · `src/store` · `src/types` · `src/ontology/mod.rs` | `src/pipeline/mod.rs` · `src/app/context.rs` | 2026-12-28 | 3 | 2026-12-28 class candidates take borrowed atoms · 2026-12-25 atomic cap, expiry of proposals for gone documents · 2026-12-25 added |
| [`mod.rs`](mod.rs) | Entity/Link helpers + O3 proposal queue (submit/decide/bulk) + human-lane direct writes + re-exports `extract` | `src/error` · `src/store` · `src/types` · `src/ontology/extract.rs` | `src/mcp/server.rs` · `src/http/proposals.rs` · `src/http/ontology_write.rs` · `src/pipeline/mod.rs` | 2026-12-30 | 25 | 2026-12-30 export batched instance upkeep and extracted-graph writer · 2026-12-27 schema 28 expectation (#607) · 2026-12-27 test expects schema 27 · 2026-12-25 restricted lists scan at most `SCOPED_SCAN_CAP` rows (#606) · 2026-12-25 `ScopedView` follows the hub team lane and limits after filtering (#606) |
| [`extract.rs`](extract.rs) | Zero-LLM edge extraction: `[[wiki-links]]`, `@mentions`, frontmatter `related:`/`depends_on:` → `references` links + entity stubs at index time | `src/error` · `src/store` · `src/types` | `src/pipeline/mod.rs` | 2026-12-30 | 9 | 2026-12-30 batch chunk cleanup, document repoint, and extracted graph plan/write · 2026-12-28 chunk-instance drop accepts borrowed atoms · 2026-12-25 `resolve_replacement_supersedes` (#622) · 2026-12-25 comment on removed chunks (#622) |

## Recent

- 2026-12-30 — `extract.rs`/`mod.rs`: batched instance upkeep and in-memory extracted graph planner with one atomic store call per source run
- 2026-12-28 — `extract.rs`/`classify.rs`: borrowed atom slices for chunk-instance upkeep and class candidates
- 2026-12-27 — deleted-file reconcile, off by default (#607)
- 2026-12-27 — test expects schema 27
- 2026-12-25 — `mod.rs`: scan cap on restricted lists (#606)
- 2026-12-25 — `mod.rs`: hub team lane in ontology views (#606)
- 2026-12-25 — `extract.rs`: comment on removed chunks (#622)
- 2026-12-25 — `mod.rs`: `draft_proposal` split from submit
- 2026-12-25 — `extract.rs`: links marked `extract:`, insert-only; sourceless instances pruned
- 2026-12-25 — `classify.rs`: atomic cap, expiry of proposals for gone documents
- 2026-12-25 — ontology auto-classification at index time (agent-lane proposals), no entities from code, one instance per document
- 2026-12-25 — with `provenance_scope` on, by-id reads and writes, neighbor text, ontology listings, collection rows and activity follow the seat scope
- 2026-12-25 — `mod.rs`: schema 24 assertion
- 2026-12-25 — `mod.rs`: proposal filters run over the whole queue (#540)
- 2026-12-22 — MCP OAuth server (`feat/mcp-oauth`): per-approver seats, stable grace refresh, DCR cap eviction, Cursor callback
- 2026-12-22 — `mod.rs`: test schema version assertion sync to v20 (collections table)
- 2026-12-17 — Proposal governance: required instance class, env blocklist, link triple dedupe (#565)
- 2026-12-03 — `decide_proposals_bulk` with class→entity→link ordering + list filters for bulk resolve
- 2026-10-03 — U4: `extract_supersedes` + `resolve_supersede_targets`; frontmatter rels now read `fm_*` atom metadata (fix: ingest strips `---` from content)

- 2026-10-02 — U3 zero-LLM edge extraction: `extract.rs` (`extract_references` + `apply_extracted_edges`), new `OntologyLinkType::References` wire value; pipeline upserts edges post-`upsert_batch` (failure non-fatal)
- 2026-09-15 — delete coverage test: entity delete cascades links, missing ids err (#320)
- 2026-09-14 — `create_entity`/`create_link`: human-lane writes reusing proposal validation, apply immediately as `approved` (#316)
- 2026-09-11 — O3 proposal queue: `submit_proposal` (validate + dedupe, no mutation) / `decide_proposal` (approve applies entity/link, reject no-ops); kinds promote_atom/new_link/new_entity (#118)
- 2026-09-06 — sync schema version assertion to v14
- 2026-09-04 — sync schema version assertion to v12
