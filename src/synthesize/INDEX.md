---
index: kurultai/v1
folder: src/synthesize
parent: src/INDEX.md
updated: 2026-12-25
version: 4
---

# `src/synthesize`

**Does:** ask / who-knows
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`mod.rs`](mod.rs) | ask / who-knows synthesis | `src/error` · `src/security` · `src/types` | `src/mcp/interface.rs` · `src/query/mod.rs` | 2026-12-25 | 7 | 2026-12-25 default model constant · 2026-11-07 401 expiring-key warn via `explain_openrouter_error` · 2026-12-25 model override per request · 2026-12-25 test fixture gains `degraded` · 2026-11-09 synthesizer resolves env→key file via `KeyHolder` (fixes key-file ignored) |

## Recent

- 2026-12-25 — `mod.rs`: model override per request
- 2026-12-25 — `mod.rs`: test fixture gains `degraded`
- 2026-11-09 — `mod.rs`: synthesizer now honors the key file and reads the shared key per request (live OpenRouter key reload)
- 2026-11-07 — `mod.rs`: 401 expiring-key warn via `explain_openrouter_error`
- 2026-10-02 — `mod.rs`: `gaps` field on Answer constructors

- 2026-08-16 — indexed this folder (v1 seed)

