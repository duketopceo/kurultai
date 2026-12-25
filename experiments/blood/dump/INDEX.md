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
| [`package.blood`](package.blood) | Blood package manifest for `dump` | — | `../workspace.blood` | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |
| [`lib.blood`](lib.blood) | Frontmatter, tags, hashtag line, chunking, quality score | `src/ingest/dump.rs` | `../compare/main.blood` | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |
| [`lib_tests.blood`](lib_tests.blood) | Markdown parse tests: YAML tags, hashtag line, headings, chunks, quality | `lib.blood` | — | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |

## Recent

- 2026-12-25 — Blood dump parse package ported from `src/ingest/dump.rs`
