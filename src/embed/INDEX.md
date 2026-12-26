---
index: kurultai/v1
folder: src/embed
parent: src/INDEX.md
updated: 2026-12-25
version: 3
---

# `src/embed`

**Does:** Embeddings (cloud / local / null)
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`late.rs`](late.rs) | Multi-vector late-interaction lane: `MultiVectorEmbedder` trait, `maxsim` scorer, `LateHttpEmbedder` (pplx-embed-v2 sidecar), `LateBgem3Embedder` (local-embed feature) | `src/error` · fastembed | `src/rerank/mod.rs` · `src/pipeline/mod.rs` · `src/app/context.rs` | 2026-10-07 | 1 | pplx-embed-v2-late drop → rerank lane (#424) |
| [`local.rs`](local.rs) | Optional fastembed ONNX local embedder | `src/embed` · `src/error` | `src/app/context.rs` · `src/doctor.rs` · `src/http/ingest.rs` · `src/mcp/brain.rs` · `src/pipeline/mod.rs` | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`mod.rs`](mod.rs) | Embedder trait, OpenRouter, NullEmbedder | `src/error` | `src/app/context.rs` · `src/doctor.rs` · `src/embed/local.rs` · `src/http/ingest.rs` · `src/mcp/brain.rs` | 2026-12-25 | 5 | 2026-12-25 `embed_input` and `embed_model_id` (#622) · 2026-12-25 `ontology` field · 2026-11-09 `OpenRouterEmbedder` reads `KeyHolder` per request |
| [`perplexity.rs`](perplexity.rs) | Perplexity pplx-embed-v1 embedder (int8 base64 → f32 decode) | `src/error` · `base64` · `reqwest` | `src/app/context.rs` | 2026-10-02 | 1 | 2026-10-02 added |

## Recent

- 2026-12-25 — `mod.rs`: `embed_input`, `embed_model_id` (#622)
- 2026-11-09 — `mod.rs`: OpenRouterEmbedder reads shared key per request (live OpenRouter key reload)
- 2026-11-07 — `mod.rs`: 401 expiring-key message via `explain_openrouter_error`
- 2026-10-07 — `late.rs`: `MultiVectorEmbedder` + `maxsim` + http/local backends for `[embed.late]` rerank lane (#424)

- 2026-10-02 — `perplexity.rs` added: `embed.backend = "perplexity"` → PerplexityEmbedder via `PERPLEXITY_API_KEY`; API returns quantized base64 int8 only, decoded client-side
- 2026-08-16 — indexed this folder (v1 seed)

