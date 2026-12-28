---
index: kurultai/v1
folder: experiments/blood/oracle
parent: experiments/blood/INDEX.md
updated: 2026-12-28
version: 4
---

# `experiments/blood/oracle`

**Does:** Nested Rust binary that prints oracle lines from the Kurultai crate
**Up:** [`../INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../docs/agent-index.md)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`Cargo.toml`](Cargo.toml) | Nested crate depending on the parent Kurultai crate | `../../../Cargo.toml` | `src/main.rs` | 2026-12-26 | 2 | 2026-12-26 lockfile refreshed · 2026-12-25 indexed (v1 seed) |
| [`Cargo.lock`](Cargo.lock) | Locked deps for the nested oracle binary | `Cargo.toml` | — | 2026-12-25 | 2 | 2026-12-25 refresh against main `cf19255` dep bumps · 2026-12-25 indexed (v1 seed) |

## Children

- [`src/`](src/INDEX.md) — oracle printer source

## Recent

- 2026-12-28 — Blood `extract` skips code-like `@` tokens as Rust does; new oracle cases
- 2026-12-26 — oracle: follow `ontology` re-exports and `SearchResult.degraded`; compare.sh 128/128 on Blood 0.0.23
- 2026-12-25 — Blood `dump`, `extract` and `gaps` match Rust trim, bracket, quote and lowercase rules; `extract` scans in one pass
- 2026-12-25 — refresh `Cargo.lock` after rebase onto main dep bumps
- 2026-12-25 — nested Rust oracle crate for Blood slice compare
