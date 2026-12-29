---
index: kurultai/v1
folder: src/ingest
parent: src/INDEX.md
updated: 2026-12-27
version: 4
---

# `src/ingest`

**Does:** Ingest jobs
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`dump.rs`](dump.rs) | Dump payload ingest | `src/error` · `src/hashutil` · `src/types` | `src/connectors/inbox.rs` · `src/connectors/json.rs` · `src/connectors/markdown.rs` · `src/http/ingest.rs` · `src/query/hybrid.rs` | 2026-12-27 | 4 | 2026-12-27 dump walk reports unresolved entries; `relative_path` (#607) · 2026-12-25 records document title and type · frontmatter supersedes/related/depends_on/references/links → `fm_*` atom metadata ·2026-08-16 indexed (v1 seed) |
| [`mod.rs`](mod.rs) | Ingest job orchestration | — | `src/connectors/inbox.rs` · `src/connectors/json.rs` · `src/connectors/markdown.rs` · `src/http/ingest.rs` · `src/query/hybrid.rs` | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |

## Recent

- 2026-12-27 — `dump.rs`: walk reports unresolved entries (#607)
- 2026-12-25 — ontology auto-classification at index time (agent-lane proposals), no entities from code, one instance per document
- 2026-10-03 — `dump.rs`: structural frontmatter decls carried as `fm_<key>` metadata (zero-LLM extraction reads them post-strip)
- 2026-08-16 — indexed this folder (v1 seed)
