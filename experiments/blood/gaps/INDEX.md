---
index: kurultai/v1
folder: experiments/blood/gaps
parent: experiments/blood/INDEX.md
updated: 2026-12-25
version: 1
---

# `experiments/blood/gaps`

**Does:** Blood port of deterministic gap analysis on a slim hit
**Up:** [`../INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../docs/agent-index.md)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`package.blood`](package.blood) | Blood package manifest for `gaps` | — | `../workspace.blood` | 2026-12-25 | 2 | 2026-12-25 depend on `rtext` · 2026-12-25 indexed (v1 seed) |
| [`lib.blood`](lib.blood) | `analyze_gaps` over title, tags, truncated content, and trust lane | `src/query/gaps.rs` | `../compare/main.blood` | 2026-12-25 | 2 | 2026-12-25 Rust `to_lowercase` semantics · 2026-12-25 indexed (v1 seed) |
| [`lib_tests.blood`](lib_tests.blood) | Ports of the three `gaps.rs` unit tests | `lib.blood` | — | 2026-12-25 | 2 | 2026-12-25 lowercase folding reproducers · 2026-12-25 indexed (v1 seed) |

## Recent

- 2026-12-25 — Blood `dump`, `extract` and `gaps` match Rust trim, bracket, quote and lowercase rules; `extract` scans in one pass
- 2026-12-25 — Blood gaps package ported from `src/query/gaps.rs`
