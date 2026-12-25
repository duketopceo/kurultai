---
index: kurultai/v1
folder: src/rerank
parent: src/INDEX.md
updated: 2026-12-25
version: 2
---

# `src/rerank`

**Does:** Optional rerank
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`mod.rs`](mod.rs) | Reranker trait + NullReranker + `LateInteractionReranker` (MaxSim over `atoms_multivec`) | `src/error` · `src/security` · `src/embed` · `src/store` | `src/query/mod.rs` · `src/app/context.rs` | 2026-12-25 | 4 | 2026-12-25 test fixture gains `degraded` · 2026-11-09 `OpenRouterReranker` reads `KeyHolder` per request · 2026-10-07 late-interaction reranker (#424) |

## Recent

- 2026-12-25 — `mod.rs`: test fixture gains `degraded`
- 2026-11-09 — `mod.rs`: OpenRouterReranker reads shared key per request (live OpenRouter key reload)
- 2026-10-07 — `mod.rs`: `LateInteractionReranker` — embed_query once, `get_multivecs` per candidate, MaxSim order; `apply_rerank_order` keeps non-multivec tail (#424)

- 2026-08-16 — indexed this folder (v1 seed)

