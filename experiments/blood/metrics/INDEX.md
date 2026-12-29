---
index: kurultai/v1
folder: experiments/blood/metrics
parent: experiments/blood/INDEX.md
updated: 2026-12-25
version: 1
---

# `experiments/blood/metrics`

**Does:** Blood port of retrieval metrics
**Up:** [`../INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../docs/agent-index.md)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`package.blood`](package.blood) | Blood package manifest for `metrics` | — | `../workspace.blood` | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |
| [`lib.blood`](lib.blood) | `recall_at_k`, `precision_at_k`, `mrr`, `ndcg_at_k`, `mean` | `src/eval/metrics.rs` | `../compare/main.blood` | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |
| [`lib_tests.blood`](lib_tests.blood) | Ports of the five `metrics.rs` unit tests | `lib.blood` | — | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |

## Recent

- 2026-12-25 — Blood metrics package ported from `src/eval/metrics.rs`
