---
index: kurultai/v1
folder: src/connectors
parent: src/INDEX.md
updated: 2026-12-30
version: 13
---

# `src/connectors`

**Does:** Source ingest adapters
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`manifest.rs`](manifest.rs) | Full-scan manifest and scan cursors: file fingerprints, root identity, deletion blocks | `src/error` · `src/ingest` · `src/types` | `src/connectors/mod.rs` · `src/connectors/inbox.rs` · `src/connectors/json.rs` · `src/connectors/markdown.rs` · `src/pipeline/mod.rs` | 2026-12-28 | 2 | 2026-12-28 file-fingerprint scan cursor and no-read unchanged polls · 2026-12-27 add (#607) |
| [`dayflow.rs`](dayflow.rs) | Dayflow connector | `src/connectors` · `src/error` · `src/hashutil` · `src/security` · `src/types` | `src/app/context.rs` · `src/connectors/github.rs` · `src/connectors/inbox.rs` · `src/connectors/json.rs` | 2026-12-28 | 2 | 2026-12-28 validate_config checks path without constructing · 2026-08-16 indexed (v1 seed) |
| [`github.rs`](github.rs) | GitHub filesystem connector; optional `repos` owner/repo allowlist | `src/connectors` · `src/error` · `src/hashutil` · `src/security` · `src/types` | `src/app/context.rs` · `src/connectors/dayflow.rs` · `src/connectors/inbox.rs` · `src/connectors/json.rs` | 2026-12-28 | 10 | 2026-12-28 scan reports no cursor · 2026-12-28 validate_config checks root and repo allowlist · 2026-12-27 scan manifest lists present and skipped paths (#607) |
| [`inbox.rs`](inbox.rs) | Inbox dump adapter (config-not-code; cursor incremental poll) | `src/connectors` · `src/error` · `src/ingest` · `src/security` · `src/types` | `src/app/context.rs` · `src/connectors/dayflow.rs` · `src/connectors/github.rs` · `src/connectors/json.rs` | 2026-12-28 | 3 | 2026-12-28 cursor-aware incremental poll; failed quarantine/finalize keeps cursor; no in-process poll timestamp · 2026-12-28 validate_config checks root without creating dirs · 2026-08-16 indexed (v1 seed) |
| [`json.rs`](json.rs) | JSON file/folder ingest | `src/connectors` · `src/error` · `src/ingest` · `src/security` · `src/types` | `src/app/context.rs` · `src/connectors/dayflow.rs` · `src/connectors/github.rs` · `src/connectors/inbox.rs` | 2026-12-28 | 5 | 2026-12-28 persisted scan cursor poll · 2026-12-28 validate_config requires readable root_path · 2026-12-27 scan manifest (#607) |
| [`markdown.rs`](markdown.rs) | Markdown folder ingest + hashtag-line tags | `src/connectors` · `src/error` · `src/ingest` · `src/security` · `src/types` | `src/app/context.rs` · `src/connectors/dayflow.rs` · `src/connectors/github.rs` · `src/connectors/inbox.rs` | 2026-12-28 | 6 | 2026-12-28 persisted scan cursor poll · 2026-12-28 validate_config checks readable root_path · 2026-12-27 scan manifest (#607) |
| [`mod.rs`](mod.rs) | Connector trait (poll / poll_with_cursor / scan / structured_sync / listing) | `src/error` · `src/types` | `src/app/context.rs` · `src/connectors/dayflow.rs` · `src/connectors/github.rs` · `src/connectors/inbox.rs` | 2026-12-30 | 5 | 2026-12-30 structured sync defaults preserve existing connectors (#133) · 2026-12-28 `poll_with_cursor` incremental contract and `PollResult` · 2026-12-27 `Connector::scan` (#607) |
| [`pond.rs`](pond.rs) | Pond connector | `src/connectors` · `src/error` · `src/hashutil` · `src/types` | `src/app/context.rs` · `src/connectors/dayflow.rs` · `src/connectors/github.rs` · `src/connectors/inbox.rs` | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`structured.rs`](structured.rs) | Structured source contract types + JSON catalog reference adapter | `src/connectors` · `src/error` · `src/security` · `src/types` | `src/pipeline/mod.rs` · `tests/structured_source.rs` | 2026-12-30 | 1 | 2026-12-30 added (#133) |
| [`registry.rs`](registry.rs) | Named connector registry + synchronous config validation | `src/connectors` · `src/error` · `src/types` | `src/app/context.rs` · `src/connectors/dayflow.rs` · `src/connectors/github.rs` · `src/connectors/inbox.rs` | 2026-12-30 | 5 | 2026-12-30 register catalog adapter (#133) · 2026-12-28 validate_config checks enabled sources synchronously · 2026-12-25 remove unused `source_config` |

## Recent

- 2026-12-30 — `structured.rs` + `Connector`: typed objects and edges with optional atoms; catalog adapter; defaults keep existing connectors unchanged (#133)
- 2026-12-28 — `manifest.rs`/`mod.rs`: persisted scan cursors and `poll_with_cursor` (poll returns full batch); inbox keeps cursor on failed move/finalize
- 2026-12-28 — enabled connector configs validate synchronously during config load
- 2026-12-27 — `manifest.rs`, `Connector::scan`: folder scans report what they saw (#607)
- 2026-12-25 — `mod.rs`: `Listing`; markdown, json and github list completely (#622)
- 2026-12-25 — dead code: `registry.rs` drops unused `source_config`
- 2026-12-25 — `markdown.rs`: pid in temp store dir names (#615)
- 2026-12-25 — ontology auto-classification at index time (agent-lane proposals), no entities from code, one instance per document
- 2026-12-25 — `github.rs`: stored repo sync list overrides file
- 2026-12-25 — `github.rs`: partial-allowlist coverage
- 2026-09-01 — dropped AppFlowy stub
