---
index: kurultai/v1
folder: experiments/blood/tier
parent: experiments/blood/INDEX.md
updated: 2026-12-25
version: 1
---

# `experiments/blood/tier`

**Does:** Blood port of hot/warm/cold classify with `now` passed in
**Up:** [`../INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../docs/agent-index.md)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`package.blood`](package.blood) | Blood package manifest for `tier` | — | `../workspace.blood` | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |
| [`lib.blood`](lib.blood) | `classify` and `classify_atom` using epoch millis | `src/memory/tier.rs` | `../compare/main.blood` | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |
| [`lib_tests.blood`](lib_tests.blood) | Ports of the nine `tier.rs` classify tests with a frozen `now` | `lib.blood` | — | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |

## Recent

- 2026-12-25 — Blood tier classify package ported from `src/memory/tier.rs`
