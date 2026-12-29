---
index: kurultai/v1
folder: experiments/blood
parent: experiments/INDEX.md
updated: 2026-12-28
version: 2
---

# `experiments/blood`

**Does:** Side-by-side Blood ports of six Kurultai slices; not linked into the daemon or CLI
**Up:** [`../INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`.gitignore`](.gitignore) | Ignore Blood caches, native objects, and the nested oracle `target/` | — | — | 2026-12-25 | 1 | 2026-12-25 indexed (v1 seed) |
| [`README.md`](README.md) | How to run the slice tests and Blood-vs-Rust compare | `compare.sh` | — | 2026-12-25 | 2 | 2026-12-25 describe `rtext` and `BLOOD_BIN` · 2026-12-25 indexed (v1 seed) |
| [`workspace.blood`](workspace.blood) | Blood workspace listing the six slice packages plus `compare` | — | `compare/` | 2026-12-25 | 2 | 2026-12-25 add `rtext` · 2026-12-25 indexed (v1 seed) |
| [`compare.py`](compare.py) | Diff printer lines; floats match within `1e-12` | — | `compare.sh` | 2026-12-25 | 2 | 2026-12-25 split on newline only · 2026-12-25 indexed (v1 seed) |
| [`compare.sh`](compare.sh) | Run Rust slice tests, Blood tests, then printer diff | `compare.py` · `oracle/` | — | 2026-12-25 | 2 | 2026-12-25 find Blood in either default path · 2026-12-25 indexed (v1 seed) |

## Children

- [`metrics/`](metrics/INDEX.md) — retrieval metrics (`src/eval/metrics.rs`)
- [`rrf/`](rrf/INDEX.md) — `candidate_limit` and `fuse_rrf_ids` (`src/query/rrf.rs`)
- [`extract/`](extract/INDEX.md) — ontology parse half (`src/ontology/extract.rs`)
- [`dump/`](dump/INDEX.md) — markdown parse slice (`src/ingest/dump.rs`); no atom ids
- [`tier/`](tier/INDEX.md) — `classify` / `classify_atom` (`src/memory/tier.rs`)
- [`gaps/`](gaps/INDEX.md) — `analyze_gaps` (`src/query/gaps.rs`)
- [`rtext/`](rtext/INDEX.md) — shared Rust-compatible trim and lowercase helpers
- [`compare/`](compare/INDEX.md) — Blood printer for oracle comparison
- [`oracle/`](oracle/INDEX.md) — nested Rust binary that prints the same keys from the Kurultai crate

## Recent

- 2026-12-28 — Blood `extract` skips code-like `@` tokens as Rust does; new oracle cases
- 2026-12-25 — Blood `dump`, `extract` and `gaps` match Rust trim, bracket, quote and lowercase rules; `extract` scans in one pass
- 2026-12-25 — oracle `Cargo.lock` refreshed after rebase onto main
- 2026-12-25 — six Blood slice packages plus oracle compare harness
