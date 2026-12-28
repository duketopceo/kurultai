---
index: kurultai/v1
folder: experiments
parent: INDEX.md
updated: 2026-12-28
version: 2
---

# `experiments`

**Does:** Side-by-side experiments that stay outside the Rust product paths
**Up:** [`../INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../docs/agent-index.md)

## Children

- [`blood/`](blood/INDEX.md) — Blood rewrites of six pure Kurultai slices; Rust remains the oracle

## Recent

- 2026-12-28 — Blood `extract` skips code-like `@` tokens as Rust does; new oracle cases
- 2026-12-25 — Blood `dump`, `extract` and `gaps` match Rust trim, bracket, quote and lowercase rules; `extract` scans in one pass
- 2026-12-25 — Blood oracle lock refreshed after rebase onto main
- 2026-12-25 — folder created for Blood slice ports under `experiments/blood/`
