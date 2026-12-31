---
index: kurultai/v1
folder: src/pipeline
parent: src/INDEX.md
updated: 2026-12-30
version: 16
---

# `src/pipeline`

**Does:** Index pipeline
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`reconcile.rs`](reconcile.rs) | Plan what a full scan may remove: caps, settings, report | `src/connectors` · `src/store` | `src/pipeline/mod.rs` | 2026-12-28 | 3 | 2026-12-28 plan keeps absent paths (#607) · 2026-12-27 mode parsing, preview, status and clear (#607) · 2026-12-27 add (#607) |
| [`mod.rs`](mod.rs) | Index pipeline (incremental cursor, hash-skip, embed, upsert, zero-LLM edge extraction, structured objects/edges) | `src/connectors` · `src/embed` · `src/error` · `src/hashutil` · `src/ontology/extract` · `src/quality` · `src/types` | `src/daemon/mod.rs` | 2026-12-30 | 21 | 2026-12-30 one batched instance upkeep and atomic extracted graph per source run; cursor held on failure · 2026-12-30 structured sync persists objects and edges, validates before writes (#133) · 2026-12-28 persisted incremental cursor and processor scope, changed-only writes, full-document upkeep, cursor held on upkeep failure · 2026-12-28 source rows read once per apply index; Partial full index skips unchanged (#607) |

## Recent

- 2026-12-30 — batched document instance upkeep and one atomic reference graph write per source run; graph batch failure logs once and holds the cursor
- 2026-12-30 — `mod.rs`: structured scan/poll path; validated object/edge upserts; structured-only batches index without atoms (#133)
- 2026-12-28 — perf recovery U5: persisted scan cursor and processor scope; no-op poll returns before gate; changed-only writes and maintenance; full empty keeps tail; failed upkeep holds cursor
- 2026-12-28 — batched duplicate and pending steps, unchanged atoms unwritten on full index (#607 U4)
- 2026-12-28 — reconcile follow-ups: kept paths, restored rows, config merge (#607 U5)
- 2026-12-27 — reconcile surface: per-source mode, dry run, archive commands, status (#607 U5)
- 2026-12-27 — deleted-file reconcile, off by default (#607)
- 2026-12-27 — `mod.rs`: batch hash claimed by trusted copies only (#607)
- 2026-12-27 — `mod.rs`: scan manifest and root identity check (#607)
- 2026-12-25 — `mod.rs`: full index swaps a source atomically (#622)
- 2026-12-25 — `mod.rs`: pid in temp store dir names (#615)
- 2026-12-25 — `mod.rs`: `index_each` reports every failure
- 2026-12-25 — `mod.rs`: a failing source no longer stops the others
- 2026-12-25 — ontology auto-classification at index time (agent-lane proposals), no entities from code, one instance per document
- 2026-10-07 — `mod.rs`: `with_late_embedder` — trusted atoms get `embed_document` → `store.upsert_multivecs` after `upsert_batch` (FK order), best-effort (#424)
- 2026-10-03 — U4: `resolve_supersede_targets` + `mark_superseded` post-upsert; non-fatal
- 2026-10-02 — U3: `apply_extracted_edges` after `upsert_batch` — `[[wiki-links]]`/`@mentions`/frontmatter rels → `references` ontology links; extraction failure logged, never fatal
- 2026-09-01 — `mod.rs`: HUB-5 apply per-source `default_visibility_scope` at ingest
