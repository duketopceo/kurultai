---
index: kurultai/v1
folder: src
parent: INDEX.md
updated: 2026-12-28
version: 1
---

# `src`

**Does:** Rust CLI + daemon (main product)
**Up:** [`INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../docs/agent-index.md)

## Children

- [`app/`](app/INDEX.md) — CLI application orchestration
- [`brain/`](brain/INDEX.md) — Agent read-model + graph doctrine
- [`config/`](config/INDEX.md) — config.toml load/merge
- [`connectors/`](connectors/INDEX.md) — Source ingest adapters
- [`daemon/`](daemon/INDEX.md) — Poll + fs watch
- [`distill/`](distill/INDEX.md) — Index-time distill
- [`embed/`](embed/INDEX.md) — Embeddings (cloud / local / null)
- [`export/`](export/INDEX.md) — Export/import packs
- [`http/`](http/INDEX.md) — Daemon HTTP + Brain UI + MCP SSE
- [`ingest/`](ingest/INDEX.md) — Ingest jobs
- [`mcp/`](mcp/INDEX.md) — MCP stdio + agent init
- [`memory/`](memory/INDEX.md) — Memory / tier helpers
- [`ontology/`](ontology/INDEX.md) — Typed property graph helpers
- [`pipeline/`](pipeline/INDEX.md) — Index pipeline
- [`quality/`](quality/INDEX.md) — Trust lanes, promote, near-dupe
- [`query/`](query/INDEX.md) — FTS/hybrid search + RRF
- [`rerank/`](rerank/INDEX.md) — Optional rerank
- [`security/`](security/INDEX.md) — Paths, redaction, hub keys
- [`store/`](store/INDEX.md) — SQLite kernel + optional Postgres hub store
- [`synthesize/`](synthesize/INDEX.md) — ask / who-knows

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`activity.rs`](activity.rs) | In-memory activity events for Brain UI / status | — | `src/mcp/brain.rs` | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`art.rs`](art.rs) | Yurt terminal banner art | — | `src/config/file.rs` · `src/config/loader.rs` | 2026-07-26 | 1 | 2026-08-16 indexed (v1 seed) |
| [`blood_core.rs`](blood_core.rs) | Optional Blood sidecar client, strict BloodQL plan boundary, validated FTS sanitizer, RRF and ranking output, and store-backed gate bridge (`blood-core` feature) | `src/features` · `src/query` · `src/quality` · `src/store` · `src/types` | `src/quality/gate.rs` · `src/store/mod.rs` · `src/query/hybrid.rs` · `tests/blood_sidecar.rs` · `tests/blood_hook.rs` · `tests/blood_fts_sidecar.rs` · `tests/blood_rrf_sidecar.rs` · `tests/blood_ranking_sidecar.rs` · `tests/blood_reads_cli.rs` · `tests/blood_reads_http.rs` · `tests/blood_reads_mcp.rs` | 2026-12-28 | 4 | 2026-12-28 add strict ranking validation and runtime dispatch |
| [`blood_core_tests.rs`](blood_core_tests.rs) | Rust differential oracle over 182 non-BloodQL fixtures plus 23 typed BloodQL checks | `src/blood_core` · `src/brain` · `src/config` · `src/query` · `src/quality` · `src/store` · `src/types` · `src/environment` · `src/security` | — | 2026-12-28 | 7 | add MCP init differential oracle |
| [`doctor.rs`](doctor.rs) | kurultai doctor PASS/FAIL/WARN diagnostics | `src/config` · `src/embed` · `src/environment` · `src/error` · `src/mcp` | — | 2026-08-13 | 1 | 2026-08-16 indexed (v1 seed) |
| [`environment.rs`](environment.rs) | KURULTAI_ENV paths (dev/staging/prod store locations) | `src/error` | `src/app/context.rs` · `src/config/loader.rs` · `src/doctor.rs` · `src/logging.rs` · `src/types.rs` | 2026-08-01 | 1 | 2026-08-16 indexed (v1 seed) |
| [`error.rs`](error.rs) | KurultaiError and Result | — | `src/app/context.rs` · `src/config/loader.rs` · `src/config/mod.rs` · `src/connectors/appflowy.rs` · `src/connectors/dayflow.rs` | 2026-07-18 | 1 | 2026-08-16 indexed (v1 seed) |
| [`features.rs`](features.rs) | Versioned feature flags (fts, brain_ui, mcp_http, hub, blood_core) | — | — | 2026-08-14 | 1 | 2026-08-16 indexed (v1 seed) |
| [`hashutil.rs`](hashutil.rs) | Content hashing for incremental index skip | — | `src/connectors/dayflow.rs` · `src/connectors/github.rs` · `src/connectors/pond.rs` · `src/http/auth.rs` · `src/http/ingest.rs` | 2026-07-21 | 1 | 2026-08-16 indexed (v1 seed) |
| [`lib.rs`](lib.rs) | Crate root: module graph and public error/env re-exports | — | — | 2026-08-14 | 1 | 2026-08-16 indexed (v1 seed) |
| [`logging.rs`](logging.rs) | tracing-subscriber setup | `src/environment` · `src/error` | — | 2026-07-21 | 1 | 2026-08-16 indexed (v1 seed) |
| [`main.rs`](main.rs) | CLI entry: init, index, search, ask, daemon, mcp, export | — | — | 2026-08-16 | 1 | 2026-08-16 indexed (v1 seed) |
| [`metrics.rs`](metrics.rs) | Prometheus text for GET /api/metrics | — | `src/http/mod.rs` | 2026-08-01 | 1 | 2026-08-16 indexed (v1 seed) |
| [`project.rs`](project.rs) | project_id namespacing for shared-store sessions (#184) | — | `src/mcp/server.rs` | 2026-08-14 | 1 | 2026-08-16 indexed (v1 seed) |
| [`types.rs`](types.rs) | KnowledgeAtom, Config, search/ask types, visibility scope | `src/environment` | `src/brain/mod.rs` · `src/config/loader.rs` · `src/config/mod.rs` · `src/connectors/appflowy.rs` · `src/connectors/dayflow.rs` | 2026-08-13 | 1 | 2026-08-16 indexed (v1 seed) |
| [`write_policy.rs`](write_policy.rs) | Write provenance + SharedClosed quarantine containment | — | `src/mcp/server.rs` · `src/quality/promote.rs` | 2026-08-14 | 1 | 2026-08-16 indexed (v1 seed) |

## Recent

- 2026-12-28 — add strict Blood ranking validation for soft-label boost, quality boost, and rerank order.
- 2026-12-28 — validate Blood FTS sanitizer output and document runtime FTS wiring.
- 2026-12-28 — added Blood sidecar boundary and differential tests
- 2026-08-16 — indexed this folder (v1 seed)
- 2026-12-28 — update Blood differential oracle for secret redaction.
- 2026-12-28 — update Blood differential oracle for config validation.
- 2026-12-28 — update Blood differential oracle for MCP init target and walkthrough.
