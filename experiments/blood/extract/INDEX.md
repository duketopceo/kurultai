---
index: kurultai/v1
folder: experiments/blood/extract
parent: experiments/blood/INDEX.md
updated: 2026-12-28
version: 2
---

# `experiments/blood/extract`

**Does:** Blood port of ontology mention parse (`extract_references`, `extract_supersedes`)
**Up:** [`../INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../docs/agent-index.md)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`package.blood`](package.blood) | Blood package manifest for `extract` | — | `../workspace.blood` | 2026-12-25 | 2 | 2026-12-25 depend on `rtext` · 2026-12-25 indexed (v1 seed) |
| [`lib.blood`](lib.blood) | Wiki-links, mentions, frontmatter refs, and supersedes parse | `src/ontology/extract.rs` | `../compare/main.blood` | 2026-12-28 | 3 | 2026-12-28 port Rust code-token filter · 2026-12-25 single-pass scan and Rust trim/bracket/quote rules · 2026-12-25 indexed (v1 seed) |
| [`lib_tests.blood`](lib_tests.blood) | Ports of extract parse tests plus a UTF-8 scan case | `lib.blood` | — | 2026-12-28 | 3 | 2026-12-28 code-token and cap cases · 2026-12-25 Rust divergence reproducers · 2026-12-25 indexed (v1 seed) |

## Recent

- 2026-12-28 — Blood `extract` skips code-like `@` tokens as Rust does; new oracle cases
- 2026-12-25 — Blood `dump`, `extract` and `gaps` match Rust trim, bracket, quote and lowercase rules; `extract` scans in one pass
- 2026-12-25 — Blood extract parse package ported from `src/ontology/extract.rs`
