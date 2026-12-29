---
index: kurultai/v1
folder: src/app
parent: src/INDEX.md
updated: 2026-12-28
version: 6
---

# `src/app`

**Does:** CLI application orchestration
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`context.rs`](context.rs) | App core + lazy IndexRuntime wiring | `src/config` · `src/connectors` · `src/embed` · `src/environment` · `src/error` · `src/store` | — | 2026-12-28 | 10 | 2026-12-28 split core App from lazy IndexRuntime; reads build zero connectors · 2026-12-28 serve bootstrap opts into lazy reader pool · 2026-12-27 per-source reconcile mode applied to every pipeline (#607) |
| [`mod.rs`](mod.rs) | App module exports (App, IndexRuntime, LazyIndexRuntime) | — | — | 2026-12-28 | 2 | 2026-12-28 re-export IndexRuntime and LazyIndexRuntime · 2026-08-16 indexed (v1 seed) |

## Recent

- 2026-12-28 — `context.rs`: split read-side App from lazy IndexRuntime; status/search build zero connectors
- 2026-12-28 — `context.rs`: `bootstrap_serve`/`bootstrap_from_serve` open SQLite with lazy readers; other commands stay writer-only
- 2026-12-27 — reconcile surface: per-source mode, dry run, archive commands, status (#607 U5)
- 2026-12-25 — `context.rs`: load stored settings; live reranker
- 2026-11-09 — `context.rs`: all three OpenRouter clients share one `KeyHolder` (live OpenRouter key reload)
- 2026-10-07 — `context.rs`: `build_late_embedder` (`off|http|local`); live lane swaps reranker to `LateInteractionReranker`, attaches to pipeline (#424)

- 2026-10-02 — `context.rs`: perplexity backend wiring (explicit backend wins, fails loud on missing key)

- 2026-08-29 — `from_config` opens `open_hub_store` when `KURULTAI_FEATURE_HUB=1`
- 2026-08-16 — indexed this folder (v1 seed)

