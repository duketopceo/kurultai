---
index: kurultai/v1
folder: experiments/blood/dump
parent: experiments/blood/INDEX.md
updated: 2026-12-25
version: 1
---

# `experiments/blood/dump`

**Does:** Blood port of markdown ingest parse; atom ids are out of scope
**Up:** [`../INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../docs/agent-index.md)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`package.blood`](package.blood) | Blood package manifest for `dump` | — | `../workspace.blood` | 2026-12-25 | 2 | 2026-12-25 depend on `rtext` · 2026-12-25 indexed (v1 seed) |
| [`lib.blood`](lib.blood) | Frontmatter, tags, hashtag line, chunking, quality score | `src/ingest/dump.rs` | `../compare/main.blood` | 2026-12-25 | 2 | 2026-12-25 Unicode trim and Rust bracket/quote order · 2026-12-25 indexed (v1 seed) |
| [`lib_tests.blood`](lib_tests.blood) | Markdown parse tests: YAML tags, hashtag line, headings, chunks, quality | `lib.blood` | — | 2026-12-25 | 2 | 2026-12-25 Rust divergence reproducers · 2026-12-25 indexed (v1 seed) |

## Recent

- 2026-12-25 — Blood `dump`, `extract` and `gaps` match Rust trim, bracket, quote and lowercase rules; `extract` scans in one pass
- 2026-12-25 — Blood dump parse package ported from `src/ingest/dump.rs`
