---
index: kurultai/v1
folder: src/connectors
parent: src/INDEX.md
updated: 2026-12-27
version: 7
---

# `src/connectors`

**Does:** Source ingest adapters
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`manifest.rs`](manifest.rs) | Full-scan manifest: present and skipped paths, root identity, deletion blocks | `src/error` · `src/ingest` · `src/types` | `src/pipeline/mod.rs` · `src/connectors/github.rs` | 2026-12-27 | 1 | 2026-12-27 add (#607) |
| [`dayflow.rs`](dayflow.rs) | Dayflow connector | `src/connectors` · `src/error` · `src/hashutil` · `src/security` · `src/types` | `src/app/context.rs` · `src/connectors/github.rs` · `src/connectors/inbox.rs` · `src/connectors/json.rs` | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`github.rs`](github.rs) | GitHub filesystem connector; optional `repos` owner/repo allowlist | `src/connectors` · `src/error` · `src/hashutil` · `src/security` · `src/types` | `src/app/context.rs` · `src/connectors/dayflow.rs` · `src/connectors/inbox.rs` · `src/connectors/json.rs` | 2026-12-27 | 8 | 2026-12-27 scan manifest lists present and skipped paths (#607) · 2026-12-25 lists completely (#622) · 2026-12-25 records document title |
| [`inbox.rs`](inbox.rs) | Inbox dump adapter (config-not-code) | `src/connectors` · `src/error` · `src/ingest` · `src/security` · `src/types` | `src/app/context.rs` · `src/connectors/dayflow.rs` · `src/connectors/github.rs` · `src/connectors/json.rs` | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`json.rs`](json.rs) | JSON file/folder ingest | `src/connectors` · `src/error` · `src/ingest` · `src/security` · `src/types` | `src/app/context.rs` · `src/connectors/dayflow.rs` · `src/connectors/github.rs` · `src/connectors/inbox.rs` | 2026-12-27 | 3 | 2026-12-27 scan manifest (#607) · 2026-12-25 lists completely (#622) · 2026-08-16 indexed (v1 seed) |
| [`markdown.rs`](markdown.rs) | Markdown folder ingest + hashtag-line tags | `src/connectors` · `src/error` · `src/ingest` · `src/security` · `src/types` | `src/app/context.rs` · `src/connectors/dayflow.rs` · `src/connectors/github.rs` · `src/connectors/inbox.rs` | 2026-12-27 | 4 | 2026-12-27 scan manifest (#607) · 2026-12-25 lists completely (#622) · 2026-12-25 pid in temp store dir names (#615) |
| [`mod.rs`](mod.rs) | Connector trait (poll / full_sync) | `src/error` · `src/types` | `src/app/context.rs` · `src/connectors/dayflow.rs` · `src/connectors/github.rs` · `src/connectors/inbox.rs` | 2026-12-27 | 3 | 2026-12-27 `Connector::scan` (#607) · 2026-12-25 `Listing` and `Connector::listing` (#622) · 2026-08-16 indexed (v1 seed) |
| [`pond.rs`](pond.rs) | Pond connector | `src/connectors` · `src/error` · `src/hashutil` · `src/types` | `src/app/context.rs` · `src/connectors/dayflow.rs` · `src/connectors/github.rs` · `src/connectors/inbox.rs` | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`registry.rs`](registry.rs) | Named connector registry | `src/connectors` · `src/error` · `src/types` | `src/app/context.rs` · `src/connectors/dayflow.rs` · `src/connectors/github.rs` · `src/connectors/inbox.rs` | 2026-12-25 | 3 | 2026-12-25 remove unused `source_config` · 2026-12-25 `ontology` field · 2026-08-16 indexed (v1 seed) |

## Recent

- 2026-12-27 — `manifest.rs`, `Connector::scan`: folder scans report what they saw (#607)
- 2026-12-25 — `mod.rs`: `Listing`; markdown, json and github list completely (#622)
- 2026-12-25 — dead code: `registry.rs` drops unused `source_config`
- 2026-12-25 — `markdown.rs`: pid in temp store dir names (#615)
- 2026-12-25 — ontology auto-classification at index time (agent-lane proposals), no entities from code, one instance per document
- 2026-12-25 — `github.rs`: stored repo sync list overrides file
- 2026-12-25 — `github.rs`: partial-allowlist coverage
- 2026-09-01 — dropped AppFlowy stub
