---
index: kurultai/v1
folder: src/daemon
parent: src/INDEX.md
updated: 2026-12-27
version: 3
---

# `src/daemon`

**Does:** Poll + fs watch
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`mod.rs`](mod.rs) | Background poll + notify watch loop | `src/connectors` · `src/error` · `src/http` · `src/mcp` · `src/pipeline` | `src/http/mod.rs` | 2026-12-27 | 7 | 2026-12-27 reconcile modes kept for `/api/status` (#607) · 2026-12-25 passive WAL checkpoint after each poll · U5: `DaemonOptions.tier_policy` + sweep pass after nightly full sync, posts `kurultai-sweep` Hey report ·2026-09-20 `WATCH_MIN_INTERVAL` 30s floor between watch-triggered cycles — sustained event streams could hot-loop at ~2,000 cycles/46min · 2026-09-15 `DaemonOptions.bind` → `ServeOptions` (#329) |

## Recent

- 2026-12-27 — reconcile surface: per-source mode, dry run, archive commands, status (#607 U5)
- 2026-09-20 — `WATCH_MIN_INTERVAL` (30s) floors watch-triggered index cycles; sustained inotify streams previously ran ~2,000 cycles/46min at ~824% CPU
- 2026-08-29 — `serve_with` gets hub gate and bind_all from env (HUB-3)
- 2026-08-16 — indexed this folder (v1 seed)

