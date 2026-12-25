---
index: kurultai/v1
folder: experiments/blood/rtext
parent: experiments/blood/INDEX.md
updated: 2026-12-25
version: 1
---

# `experiments/blood/rtext`

**Does:** Rust `str` trim, split and lowercase semantics shared by the Blood slices
**Up:** [`../INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../docs/agent-index.md)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`package.blood`](package.blood) | Blood package manifest for `rtext` | — | `../workspace.blood` | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |
| [`lib.blood`](lib.blood) | Unicode trim, repeated pattern trims, quote order and `to_lowercase` | `tables.blood` | `../dump/lib.blood` · `../extract/lib.blood` · `../gaps/lib.blood` | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |
| [`tables.blood`](tables.blood) | Final-sigma code point ranges, probed from rustc 1.101.0 | — | `lib.blood` | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |
| [`lib_tests.blood`](lib_tests.blood) | Trim, split and lowercase cases checked against Rust behavior | `lib.blood` | — | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |

## Regenerating `tables.blood`

`CASED` holds each `c` for which `format!("{c}Σ").to_lowercase()` ends in `ς`. `IGNORABLE` holds each other `c` for which `format!("a{c}Σ")` does. Probe every scalar and store inclusive ranges.

## Recent

- 2026-12-25 — shared Rust-compatible text helpers for the Blood slices
