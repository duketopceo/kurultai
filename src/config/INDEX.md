---
index: kurultai/v1
folder: src/config
parent: src/INDEX.md
updated: 2026-12-30
version: 8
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
| [`loader.rs`](loader.rs) | Load/merge config from file + env | `src/art` · `src/config` · `src/environment` · `src/error` · `src/types` | `src/app/context.rs` · `src/doctor.rs` · `src/export/mod.rs` · `src/mcp/init.rs` | 2026-12-30 | 8 | 2026-12-30 parse `catalog`/`structured` source kind (#133) · 2026-12-28 temp roots in source load tests · 2026-12-25 `[ontology]` section |
| [`mod.rs`](mod.rs) | Config module exports | `src/error` · `src/types` | `src/app/context.rs` · `src/config/loader.rs` · `src/doctor.rs` · `src/export/mod.rs` · `src/mcp/init.rs` | 2026-12-29 | 7 | 2026-12-29 config template docs KURULTAI_BANNER override · 2026-12-28 validate connector config as configuration error · 2026-12-27 validate the source `reconcile` key (#607) |

## Recent

- 2026-12-30 — `loader.rs`: `catalog` and `structured` map to `SourceKind::Catalog` (#133)
- 2026-12-29 — `mod.rs`: config template documents KURULTAI_BANNER override
- 2026-12-29 — `mod.rs`: default config comment documents Tono Ring art and banner controls
- 2026-12-28 — `mod.rs`: malformed enabled connector config fails validation as a configuration error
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
