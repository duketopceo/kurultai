---
index: kurultai/v1
folder: experiments/blood/oracle/src
parent: experiments/blood/oracle/INDEX.md
updated: 2026-12-28
version: 2
---

# `experiments/blood/oracle/src`

**Does:** Rust oracle printer that calls the six product slices
**Up:** [`../INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../../docs/agent-index.md)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`main.rs`](main.rs) | Print golden lines for metrics, RRF, extract, dump parse, tier, and gaps | `src/eval/metrics.rs` · `src/query/rrf.rs` · `src/ontology/extract.rs` · `src/ingest/dump.rs` · `src/memory/tier.rs` · `src/query/gaps.rs` | `../../compare.py` | 2026-12-28 | 3 | 2026-12-28 code-token keys · 2026-12-25 edge-input keys for dump, extract and gaps · 2026-12-25 indexed (v1 seed) |

## Recent

- 2026-12-28 — Blood `extract` skips code-like `@` tokens as Rust does; new oracle cases
- 2026-12-25 — Blood `dump`, `extract` and `gaps` match Rust trim, bracket, quote and lowercase rules; `extract` scans in one pass
- 2026-12-25 — oracle printer for the six Blood slice ports
