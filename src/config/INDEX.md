---
index: kurultai/v1
folder: src/config
parent: src/INDEX.md
updated: 2026-12-27
version: 4
---

# `src/config`

**Does:** config.toml load/merge
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`file.rs`](file.rs) | config.toml serde structs | `src/art` | `src/app/context.rs` · `src/config/loader.rs` · `src/doctor.rs` · `src/export/mod.rs` · `src/mcp/init.rs` | 2026-12-25 | 6 | 2026-12-25 `[ontology]` section · 2026-10-07 `[embed.late]` `FileLateEmbedConfig` (#424) · 2026-10-02 embed.backend doc — `perplexity` variant · 2026-09-30 `FileBrokerConfig` · 2026-09-18 `FileJudgeConfig` |
| [`loader.rs`](loader.rs) | Load/merge config from file + env | `src/art` · `src/config` · `src/environment` · `src/error` · `src/types` | `src/app/context.rs` · `src/doctor.rs` · `src/export/mod.rs` · `src/mcp/init.rs` | 2026-12-25 | 6 | 2026-12-25 `[ontology]` section · 2026-10-07 `embed.late` → `Config.embed_late` (backend validation, http-requires-url) (#424) · 2026-09-30 `[broker]` → `Config.broker` · 2026-09-18 [judge] → Config + tests · 2026-09-15 `tiers_to_policy` — strict cap/trust_lane validation (#325) |
| [`mod.rs`](mod.rs) | Config module exports | `src/error` · `src/types` | `src/app/context.rs` · `src/config/loader.rs` · `src/doctor.rs` · `src/export/mod.rs` · `src/mcp/init.rs` | 2026-12-27 | 4 | 2026-12-27 validate the source `reconcile` key (#607) · 2026-12-25 `ontology` field · 2026-10-02 validate accepts `perplexity` embed backend |

## Recent

- 2026-12-27 — reconcile surface: per-source mode, dry run, archive commands, status (#607 U5)
- 2026-12-25 — ontology auto-classification at index time (agent-lane proposals), no entities from code, one instance per document
- 2026-10-07 — `file.rs`/`loader.rs`: `[embed.late]` block → `Config.embed_late` (`off|http|local`, token_dim, max_doc_tokens) (#424)

- 2026-10-02 — `mod.rs`: validate allows `perplexity` embed backend

- 2026-10-02 — `file.rs`: `embed.backend` doc gains `perplexity`

- 2026-09-30 — `[broker]` config: `FileBrokerConfig` (file.rs) + `Config.broker` (loader.rs, mod.rs re-export) for the device broker daemon
- 2026-09-15 — `loader.rs`: `tiers_to_policy` maps `[tiers]` rules into `TierPolicy` (#325)
- 2026-09-15 — `file.rs`/`loader.rs`: `[tiers]` + `[[tiers.rule]]` → `Config.tier_policy` (#325)
- 2026-08-31 — `loader.rs`: removed deprecated `obsidian` source-kind alias
- 2026-08-16 — indexed this folder (v1 seed)
