---
index: kurultai/v1
folder: blood
updated: 2026-12-28
version: 1
---

# `blood/`

**Does:** Isolated Blood rewrite of Kurultai's deterministic core, parity harness, and research notes on `feat/blood-core-rewrite`. Not merged or released. Rust host wiring is opt-in behind `blood-core` + `KURULTAI_FEATURE_BLOOD_CORE=1` for the quality gate and MCP/CLI/HTTP read-plan validation; deterministic synthesis/citation/`who_knows` and markdown context helpers are ported as pure Blood operations but are not runtime-wired, and storage, SQL execution, auth, and network stay in Rust.

**Up:** [`../INDEX.md`](../INDEX.md)

## Children

- [`fixtures/`](fixtures/INDEX.md) — 116 golden JSON input/expected pairs plus malformed-input case (117 parity fixtures)
- [`tools/`](tools/INDEX.md) — independent Python reference, parity runner, fixture generator, reference selftest

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`.gitignore`](.gitignore) | Ignores built `kurultai-core` and Python cache | — | — | 2026-12-28 | 1 | added with Blood branch |
| [`README.md`](README.md) | Branch scope, ported/not-ported list, build/verify commands, BloodQL grammar | `package.blood` | — | 2026-12-28 | 8 | document markdown context pure-layer parity and test evidence |
| [`PARITY-STATUS.md`](PARITY-STATUS.md) | Verified vs unverified claim boundary and known limits | — | — | 2026-12-28 | 8 | add markdown context pure-layer evidence |
| [`RESEARCH.md`](RESEARCH.md) | Repo/architecture research, rewrite blockers, BloodQL assessment, phased plan, evidence files | — | — | 2026-12-28 | 1 | initial research notes |
| [`main.blood`](main.blood) | Deterministic core, JSON CLI, BloodQL parser/planner, inline tests | `package.blood` | — | 2026-12-28 | 4 | port markdown context helper functions |
| [`package.blood`](package.blood) | Blood package manifest, toolchain 0.0.23 | — | — | 2026-12-28 | 1 | initial package |

## Recent

- 2026-12-28 — initial isolated Blood core rewrite branch with core, CLI, BloodQL, parity harness, research, claim boundary.
- 2026-12-28 — document opt-in gate and MCP/CLI/HTTP BloodQL read-plan validation with test evidence.
- 2026-12-28 — port JSON/NDJSON record atomization with Rust differential oracle, fixtures, and malformed rejection tests.
- 2026-12-28 — harden the Blood sidecar boundary with timeouts, process-group cleanup, bounded output, binary validation, environment scrubbing, and integration tests.
- 2026-12-28 — add bounded `KURULTAI_BLOOD_CORE_TIMEOUT_MS` configuration with fallback on invalid values and integration tests.
- 2026-12-28 — port extractive synthesis, citation metadata, graph-chain, and `who_knows` pure helpers with Python parity and Rust differential fixtures.
- 2026-12-28 — port markdown context chunk-coordinate, excerpt, and budgeted-merge helpers with Python parity and Rust differential fixtures.
