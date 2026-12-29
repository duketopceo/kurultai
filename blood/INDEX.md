---
index: kurultai/v1
folder: blood
updated: 2026-12-28
version: 1
---

# `blood/`

**Does:** Isolated Blood rewrite of Kurultai's deterministic core, parity harness, and research notes on `feat/blood-core-rewrite`. Not merged or released. Rust host wiring is opt-in behind `blood-core` + `KURULTAI_FEATURE_BLOOD_CORE=1` for the quality gate and MCP/CLI/HTTP read-plan validation; storage, SQL execution, auth, and network stay in Rust.

**Up:** [`../INDEX.md`](../INDEX.md)

## Children

- [`fixtures/`](fixtures/INDEX.md) — 92 golden JSON input/expected pairs plus malformed-input case
- [`tools/`](tools/INDEX.md) — independent Python reference, parity runner, fixture generator, reference selftest

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`.gitignore`](.gitignore) | Ignores built `kurultai-core` and Python cache | — | — | 2026-12-28 | 1 | added with Blood branch |
| [`README.md`](README.md) | Branch scope, ported/not-ported list, build/verify commands, BloodQL grammar | `package.blood` | — | 2026-12-28 | 3 | document HTTP read-plan wiring and test evidence |
| [`PARITY-STATUS.md`](PARITY-STATUS.md) | Verified vs unverified claim boundary and known limits | — | — | 2026-12-28 | 3 | add HTTP read integration evidence |
| [`RESEARCH.md`](RESEARCH.md) | Repo/architecture research, rewrite blockers, BloodQL assessment, phased plan, evidence files | — | — | 2026-12-28 | 1 | initial research notes |
| [`main.blood`](main.blood) | Deterministic core, JSON CLI, BloodQL parser/planner, inline tests | `package.blood` | — | 2026-12-28 | 1 | initial Blood core |
| [`package.blood`](package.blood) | Blood package manifest, toolchain 0.0.23 | — | — | 2026-12-28 | 1 | initial package |

## Recent

- 2026-12-28 — initial isolated Blood core rewrite branch with core, CLI, BloodQL, parity harness, research, claim boundary.
- 2026-12-28 — document opt-in gate and MCP/CLI/HTTP BloodQL read-plan validation with test evidence.
