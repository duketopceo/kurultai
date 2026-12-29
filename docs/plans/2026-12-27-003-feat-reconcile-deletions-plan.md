---
title: Reconcile deleted files - Plan
type: feat
date: 2026-12-27
status: active
---

# Reconcile deleted files - Plan

Unit U3 of the deleted-file reconcile work (#607).

## Goal

A file that is gone from a folder source leaves the store only after two
complete scans and 24 hours, into an archive it can be restored from.

## Gate

`IndexPipeline::with_reconcile(source, settings)` with mode `off` (default),
`report` or `apply`. Nothing outside tests calls it, so merging changes no
behaviour. `off` and `report` keep today's replacement, which removes absent
rows at once. The config setting and the CLI flags are U5.

## Design (apply)

- The full-index replacement removes only rows proven removable: chunks that a
  file read in this scan no longer has. Every other absent row stays. A blocked
  manifest removes nothing.
- Absent documents (distinct `rel_path`) are neither present nor skipped. Above
  10% (floor 20) or at 50% or more, the source is refused unless mass removal
  is allowed. Rows without `rel_path` are never marked.
- A refusal is kept in the status report until those files are back or removal is
  allowed, so later files cannot dilute it.
- Refused and blocked rows keep their marks cleared as removed rows would, and an
  absent copy of text another file holds is quarantined.
- A restored row is never removed by a replacement; only its own file rewrites it.
- `scans` counts once per scan time (`last_scan_at`). A file seen again clears
  its pending row.
- A pending copy whose text another live atom holds is quarantined as
  `pending_duplicate:<id>`. Before a purge, a hash with no live trusted copy
  releases the next keeper.
- Purge moves the row, vector and soft labels to `atom_archive` (migration 28)
  and writes `quality_audit`, only for rows absent in the current scan. Archive
  rows older than 30 days are dropped. `Store::restore_archived` brings one back.
- Superseded marks by a missing atom are cleared inside the replacement and the
  declared ones applied in the same transaction, so a rename keeps them.
- Postgres: mark writers take a shared advisory lock and `mark_pending_removal`
  an exclusive one.

## Verification

`tests/reconcile.rs` on SQLite and Postgres with an injected clock.
