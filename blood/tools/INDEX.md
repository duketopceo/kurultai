---
index: kurultai/v1
folder: blood/tools
updated: 2026-12-29
version: 2
---

# `blood/tools/`

**Does:** Python verification tooling for the Blood core rewrite. Reference implementation is transcribed from Rust source at `ba8f795` plus an independent scalar f64 reference for the adapted BloodDB vector cosine kernel; upstream Rust was not executed as an oracle.

**Up:** [`../INDEX.md`](../INDEX.md)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`gen_fixtures.py`](gen_fixtures.py) | Generates golden fixtures from `reference.py` | `reference.py` | `../fixtures/` | 2026-12-29 | 13 | add document metadata/title and main-sync fixtures |
| [`parity.py`](parity.py) | Runs `kurultai-core` against fixtures and compares JSON | built binary | — | 2026-12-28 | 2 | compare string error payloads |
| [`reference.py`](reference.py) | Independent Python transcription of pure Rust behavior plus scalar vector cosine reference | Python stdlib | — | 2026-12-29 | 12 | align document metadata, synthesis, citation, environment, and config with main |
| [`selftest_reference.py`](selftest_reference.py) | Hard-coded sanity assertions for the reference | `reference.py` | — | 2026-12-29 | 9 | cover main-sync reference semantics |

## Recent

- 2026-12-29 — sync reference, selftest, and generator with `origin/main` document metadata/title rules, synthesis/citation fields, environment profiles, and config backend message.
- 2026-12-28 — extend FTS sanitize fixture with Unicode whitespace cases.
- 2026-12-28 — initial reference, parity runner, fixture generator, selftest.
- 2026-12-28 — extend reference and fixture generator for extractive synthesis, citations, graph chain, and `who_knows`.
- 2026-12-28 — extend reference and fixture generator for markdown context coordinates, excerpts, and budgeted merging.
- 2026-12-28 — extend reference and fixture generator for MCP source diversification.
- 2026-12-28 — extend reference, selftest, and fixture generator for BloodDB vector cosine.
- 2026-12-28 — extend reference, selftest, and fixture generator for soft-label normalization.
- 2026-12-28 — extend reference, selftest, and fixture generator for agent view excerpt derivation.
- 2026-12-28 — extend reference, selftest, and fixture generator for deployment environment profiles; support string error comparison in parity runner.
- 2026-12-28 — extend reference, selftest, and fixture generator for secret redaction.
- 2026-12-28 — extend reference, selftest, and fixture generator for config validation.
- 2026-12-28 — extend reference, selftest, and fixture generator for MCP init target parsing and walkthrough rendering.
