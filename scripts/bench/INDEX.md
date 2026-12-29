---
index: kurultai/v1
folder: scripts/bench
parent: scripts/INDEX.md
updated: 2026-12-28
version: 2
---

# `scripts/bench`

**Does:** Local benchmark fixture, correctness checks, timing summary
**Up:** [`scripts/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`perf-smoke.py`](perf-smoke.py) | Deterministic temp-store benchmark harness: fixture checks, limit sweep, CLI/MCP/HTTP timing, RSS, JSON | release binary · Python 3.11+ | temp dir only | 2026-12-28 | 2 | 2026-12-28 one-file check expects all atoms from changed note · 2026-12-28 initial · no-op/incremental + HTTP checks |
| [`README.md`](README.md) | Harness usage, fixture shape, load gating, correctness checks | — | — | 2026-12-28 | 1 | 2026-12-28 initial |

## Recent

- 2026-12-28 — one-file correctness expects all atoms from the changed note
- 2026-12-28 — initial local performance harness and fixture documentation
