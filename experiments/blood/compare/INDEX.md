---
index: kurultai/v1
folder: experiments/blood/compare
parent: experiments/blood/INDEX.md
updated: 2026-12-28
version: 2
---

# `experiments/blood/compare`

**Does:** Blood printer that emits the same keys as the nested Rust oracle
**Up:** [`../INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../docs/agent-index.md)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`package.blood`](package.blood) | Compare package with path deps on the six slice packages | `../metrics/` · `../rrf/` · `../extract/` · `../dump/` · `../tier/` · `../gaps/` | `../workspace.blood` | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |
| [`lib.blood`](lib.blood) | Tiny library stub so the compare package loads | — | `main.blood` | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |
| [`main.blood`](main.blood) | Print metrics, RRF, extract, dump, tier, and gaps golden lines | slice packages | `../compare.py` | 2026-12-28 | 3 | 2026-12-28 code-token keys · 2026-12-25 edge-input keys for dump, extract and gaps · 2026-12-25 indexed (v1 seed) |

## Recent

- 2026-12-28 — Blood `extract` skips code-like `@` tokens as Rust does; new oracle cases
- 2026-12-25 — Blood `dump`, `extract` and `gaps` match Rust trim, bracket, quote and lowercase rules; `extract` scans in one pass
- 2026-12-25 — Blood compare printer for oracle diff
