---
index: kurultai/v1
folder: blood
updated: 2026-12-29
version: 2
---

# `blood/`

**Does:** Isolated Blood rewrite of Kurultai's deterministic core, parity harness, and research notes on `feat/blood-core-rewrite`. Not merged or released. Rust host wiring is opt-in behind `blood-core` + `KURULTAI_FEATURE_BLOOD_CORE=1` for the quality gate, FTS query sanitization, RRF fusion, post-RRF ranking, and MCP/CLI/HTTP read-plan validation; deterministic synthesis/citation/`who_knows`, markdown context, source-diversification, soft-label normalization, agent view excerpt derivation, deployment environment profiles, secret redaction, config validation, MCP init target/walkthrough helpers, and the adapted BloodDB cosine helper are ported as pure Blood operations but are not runtime-wired, and storage, SQL execution, auth, and network stay in Rust.

**Up:** [`../INDEX.md`](../INDEX.md)

## Children

- [`fixtures/`](fixtures/INDEX.md) — 207 golden JSON input/expected pairs plus malformed-input case (208 parity fixtures)
- [`tools/`](tools/INDEX.md) — independent Python reference, parity runner, fixture generator, reference selftest

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`.gitignore`](.gitignore) | Ignores built `kurultai-core` and Python cache | — | — | 2026-12-28 | 1 | added with Blood branch |
| [`README.md`](README.md) | Branch scope, ported/not-ported list, build/verify commands, BloodQL grammar | `package.blood` | — | 2026-12-29 | 19 | sync counts and document main alignment |
| [`PARITY-STATUS.md`](PARITY-STATUS.md) | Verified vs unverified claim boundary and known limits | — | — | 2026-12-29 | 19 | sync main contract and verified counts |
| [`RESEARCH.md`](RESEARCH.md) | Repo/architecture research, rewrite blockers, BloodQL assessment, phased plan, evidence files | — | — | 2026-12-28 | 2 | note RRF and ranking runtime wiring |
| [`ECOSYSTEM.md`](ECOSYSTEM.md) | License, toolchain, activity, dependency-risk, and architecture-fit evaluation of four Blood projects | — | — | 2026-12-28 | 2 | note post-RRF ranking runtime wiring |
| [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md) | Full MIT notice and adaptation attribution for BloodDB vector cosine kernel | — | — | 2026-12-28 | 1 | initial third-party notice |
| [`main.blood`](main.blood) | Deterministic core, JSON CLI, BloodQL parser/planner, inline tests | `package.blood` | — | 2026-12-29 | 14 | align atomization, synthesis, citation, environment, and config semantics with main |
| [`package.blood`](package.blood) | Blood package manifest, toolchain 0.0.23 | — | — | 2026-12-28 | 1 | initial package |

## Recent

- 2026-12-29 — sync `origin/main` (`ba8f795`) into the Blood branch; align document metadata/title atomization, `Answer.synthesizer`, `Citation.atom_id`, environment profile fields, and config backend error text with 208/208 parity.
- 2026-12-28 — wire post-RRF ranking operations (soft-label boost, quality boost, rerank order) through Blood with strict validation and Rust fallback.
- 2026-12-28 — wire RRF fusion through Blood with strict validation and Rust fallback.
- 2026-12-28 — wire FTS sanitizer through Blood with validated output and Rust fallback; split on Rust Unicode whitespace.
- 2026-12-28 — initial isolated Blood core rewrite branch with core, CLI, BloodQL, parity harness, research, claim boundary.
- 2026-12-28 — document opt-in gate and MCP/CLI/HTTP BloodQL read-plan validation with test evidence.
- 2026-12-28 — port JSON/NDJSON record atomization with Rust differential oracle, fixtures, and malformed rejection tests.
- 2026-12-28 — harden the Blood sidecar boundary with timeouts, process-group cleanup, bounded output, binary validation, environment scrubbing, and integration tests.
- 2026-12-28 — add bounded `KURULTAI_BLOOD_CORE_TIMEOUT_MS` configuration with fallback on invalid values and integration tests.
- 2026-12-28 — port extractive synthesis, citation metadata, graph-chain, and `who_knows` pure helpers with Python parity and Rust differential fixtures.
- 2026-12-28 — port markdown context chunk-coordinate, excerpt, and budgeted-merge helpers with Python parity and Rust differential fixtures.
- 2026-12-28 — port MCP source diversification helper with Python parity and Rust differential fixtures.
- 2026-12-28 — evaluate BloodDB, blood-browser, wirelab, and bloodql; adapt only BloodDB MIT vector cosine kernel behind the opt-in sidecar with attribution and differential tests.
- 2026-12-28 — port `types::normalize_soft_labels` with Python parity and Rust differential fixtures.
- 2026-12-28 — port `brain::AgentAtomView::from_atom` excerpt derivation with Python parity and Rust differential fixtures.
- 2026-12-28 — port `environment::Environment` alias parsing and profile defaults with Python parity and Rust differential fixtures.
- 2026-12-28 — port `security::redact_secrets` with Python parity and Rust differential fixtures.
- 2026-12-28 — port `config::validate` with Python parity and Rust differential fixtures.
- 2026-12-28 — port `mcp::init::{AgentTarget::parse, init_walkthrough}` with Python parity and Rust differential fixtures.
