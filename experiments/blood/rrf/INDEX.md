---
index: kurultai/v1
folder: experiments/blood/rrf
parent: experiments/blood/INDEX.md
updated: 2026-12-25
version: 1
---

# `experiments/blood/rrf`

**Does:** Blood port of RRF candidate limit and id fusion
**Up:** [`../INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../docs/agent-index.md)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`package.blood`](package.blood) | Blood package manifest for `rrf` | — | `../workspace.blood` | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |
| [`lib.blood`](lib.blood) | `candidate_limit` and `fuse_rrf_ids` with `k = 60` | `src/query/rrf.rs` | `../compare/main.blood` | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |
| [`lib_tests.blood`](lib_tests.blood) | Ports of the eight `rrf.rs` unit tests | `lib.blood` | — | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |

## Recent

- 2026-12-25 — Blood RRF package ported from `src/query/rrf.rs`
