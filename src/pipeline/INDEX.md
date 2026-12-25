---
index: kurultai/v1
folder: src/pipeline
parent: src/INDEX.md
updated: 2026-12-25
version: 4
---

# `src/pipeline`

**Does:** Index pipeline
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`mod.rs`](mod.rs) | Index pipeline (hash-skip, embed, upsert, zero-LLM edge extraction) | `src/connectors` · `src/embed` · `src/error` · `src/hashutil` · `src/ontology/extract` · `src/quality` · `src/types` | `src/daemon/mod.rs` | 2026-12-25 | 8 | 2026-12-25 classification pass, one per run; instance upkeep · 2026-08-16 indexed (v1 seed) · 2026-12-25 `index_each` reports every failure · 2026-12-25 a failing source no longer stops the others · `store()` accessor for daemon sweep hook · 2026-10-03 U4 supersede pass: resolve+mark_superseded post-upsert · 2026-10-02 U3 `apply_extracted_edges` post-upsert · 2026-09-01 HUB-5 apply default_visibility_scope at ingest |

## Recent

- 2026-12-25 — `mod.rs`: `index_each` reports every failure
- 2026-12-25 — `mod.rs`: a failing source no longer stops the others
- 2026-12-25 — ontology auto-classification at index time (agent-lane proposals), no entities from code, one instance per document
- 2026-10-07 — `mod.rs`: `with_late_embedder` — trusted atoms get `embed_document` → `store.upsert_multivecs` after `upsert_batch` (FK order), best-effort (#424)

- 2026-10-03 — U4: `resolve_supersede_targets` + `mark_superseded` post-upsert; non-fatal

- 2026-10-02 — U3: `apply_extracted_edges` after `upsert_batch` — `[[wiki-links]]`/`@mentions`/frontmatter rels → `references` ontology links; extraction failure logged, never fatal

- 2026-09-01 — `mod.rs`: HUB-5 apply per-source `default_visibility_scope` at ingest
- 2026-08-16 — indexed this folder (v1 seed)

