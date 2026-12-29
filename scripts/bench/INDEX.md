---
index: kurultai/v1
folder: scripts/bench
parent: scripts/INDEX.md
updated: 2026-12-29
version: 5
---

# `scripts/bench`

**Does:** Local benchmark fixture, correctness checks, timing summary
**Up:** [`scripts/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`perf-smoke.py`](perf-smoke.py) | Deterministic temp-store benchmark harness: fixture checks, limit sweep, CLI/MCP/HTTP timing, RSS, JSON, binary-size and crate bloat report | release binary · Python 3.11+ · cargo-bloat for `--size` | temp dir only; restores `target/release/kurultai` | 2026-12-29 | 5 | 2026-12-29 `--size` stops cargo-bloat process tree on timeout and uses `kurultai.exe` on Windows · 2026-12-29 `--size` follows `CARGO_TARGET_DIR`, rejects non-workspace `--binary`, restores release binary · 2026-12-29 `--size` with default release binary and restore after cargo bloat |
| [`README.md`](README.md) | Harness usage, fixture shape, load gating, correctness checks, binary-size measurement | — | — | 2026-12-29 | 4 | 2026-12-29 Windows binary name and timeout process-tree note · 2026-12-29 size mode guards workspace binary match · 2026-12-29 size mode and measurements |

## Recent

- 2026-12-29 — `--size` stops cargo-bloat process tree on timeout before restore; Windows uses `kurultai.exe`
- 2026-12-29 — `--size` follows `CARGO_TARGET_DIR`, rejects non-workspace `--binary`, restores stripped binary atomically
- 2026-12-29 — `--size` reports release binary size and crate bloat; restores stripped binary after cargo bloat
- 2026-12-28 — one-file correctness expects all atoms from the changed note
- 2026-12-28 — initial local performance harness and fixture documentation
