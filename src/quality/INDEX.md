---
index: kurultai/v1
folder: src/quality
parent: src/INDEX.md
updated: 2026-12-28
version: 6
---

# `src/quality`

**Does:** Trust lanes, promote, near-dupe
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`dedupe_tests.rs`](dedupe_tests.rs) | Test-only duplicate-handling scenarios run on SQLite and Postgres | `src/pipeline` · `src/store` · `src/sweep.rs` | `src/store/postgres.rs` | 2026-12-28 | 2 | 2026-12-28 test helper discards written IDs · 2026-12-27 add (#607) |
| [`gate.rs`](gate.rs) | Trust-lane quality gate (tags → quarantine) | `src/error` · `src/hashutil` · `src/store` · `src/types` | `src/http/ingest.rs` · `src/pipeline/mod.rs` · `src/quality/near_dupe.rs` · `src/quality/promote.rs` | 2026-12-27 | 3 | 2026-12-27 retained rows still count as duplicates (#607) · 2026-12-25 `evaluate_replacing` ignores rows being replaced (#622) · 2026-08-16 indexed (v1 seed) |
| [`merge.rs`](merge.rs) | Near-dupe merge | `src/hashutil` · `src/types` | `src/http/ingest.rs` · `src/pipeline/mod.rs` · `src/quality/near_dupe.rs` · `src/quality/promote.rs` | 2026-08-01 | 1 | 2026-08-16 indexed (v1 seed) |
| [`mod.rs`](mod.rs) | Quality gate module | — | `src/http/ingest.rs` · `src/pipeline/mod.rs` · `src/quality/near_dupe.rs` · `src/quality/promote.rs` | 2026-12-27 | 2 | 2026-12-27 declares `dedupe_tests` · 2026-08-16 indexed (v1 seed) |
| [`near_dupe.rs`](near_dupe.rs) | Near-duplicate detection | `src/embed` · `src/error` · `src/hashutil` · `src/quality` · `src/store` | `src/http/ingest.rs` · `src/pipeline/mod.rs` · `src/quality/promote.rs` | 2026-12-28 | 3 | 2026-12-28 optional focus limits pairs to written atoms; focus-member merge test · 2026-12-27 skips superseded and pending-removal rows (#607) · 2026-08-16 indexed (v1 seed) |
| [`promote.rs`](promote.rs) | CLI/MCP promote quarantine → trusted | `src/error` · `src/quality` · `src/store` · `src/types` · `src/write_policy` | `src/http/ingest.rs` · `src/pipeline/mod.rs` · `src/quality/near_dupe.rs` | 2026-08-14 | 1 | 2026-08-16 indexed (v1 seed) |

## Recent

- 2026-12-28 — `near_dupe.rs`: incremental pass compares only pairs touching written atoms; focus-member merge test; dedupe test helper discards written IDs
- 2026-12-27 — deleted-file reconcile, off by default (#607)
- 2026-12-27 — duplicate handling for pending and superseded rows (#607)
- 2026-12-25 — `gate.rs`: replaced rows are not duplicates (#622)
- 2026-08-16 — indexed this folder (v1 seed)

