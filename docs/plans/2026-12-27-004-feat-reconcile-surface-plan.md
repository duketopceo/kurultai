---
title: Reconcile surface - Plan
type: feat
date: 2026-12-27
status: active
---

# Reconcile surface - Plan

Unit U5 of the deleted-file reconcile work (#607).

## Goal

The owner can choose a reconcile mode per source, preview it, run it past the
caps, manage the archive and see the state.

## Design

- `reconcile = off|report|apply` per source, read once in `App::from_config`, so
  every process indexes alike. Default `report` for `markdown`, `json` and
  `github` on SQLite; `off` for Postgres and for Partial sources.
- `index --full --dry-run` plans without writing atoms, marks, baselines or
  reports. `--allow-mass-delete <source>` applies to that run and source only.
- `reconcile reset-root | clear | archive list | archive restore | drop-restored`.
  `drop-restored` archives the row again, so it stays recoverable.
- `status` and `/api/status` show mode, pending, kept, archived and the last
  report. The API field is for callers who may write and holds no paths or
  error text. Team hub keys never get it.
- Rows apply kept (pending, refused or blocked) stay when the mode is changed to
  `report` or `off`, until `reconcile clear <source>`.
- `mark_pending_removal` keeps marks whose target is itself pending, so
  replaced text does not resurface when both files are deleted.

## Verification

`tests/reconcile.rs` on SQLite and Postgres, `tests/cli_smoke.rs` for the CLI,
a status test per caller class.
