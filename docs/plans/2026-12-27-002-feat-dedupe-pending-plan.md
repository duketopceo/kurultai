---
title: Duplicate handling for pending-removal rows - Plan
type: feat
date: 2026-12-27
status: active
---

# Duplicate handling - Plan

Unit U2 of the deleted-file reconcile work (#607). Nothing is removed here, and
nothing outside tests marks a row pending.

## Goal

A row waiting for removal, or already superseded, never stands in the way of the
copy that survives. One content hash has one keeper, the same on every run.

## Design

- The pending table is created now (SQLite migration 27, Postgres parity), so the
  filters are real and testable. It cascades with the atom row.
- `Store::mark_pending_removal` records the rows and, in the same transaction,
  clears superseded marks that point at any pending row. `mark_superseded` does
  not accept a pending row as the replacing atom.
- Trusted holders of a hash are trusted, not superseded and not pending, ordered
  by `indexed_at` then id. The first one is the keeper. The gate and the
  duplicate groups use that same order.
- Within one batch only an atom that ends up trusted claims its hash. A batch is
  gated in keeper order, superseded rows last.
- The near-dupe pass skips pending and superseded rows.

## Left to U3

- Writing pending rows from a scan, clearing them when a file returns, purging.
- A copy quarantined as `exact_duplicate` is trusted again when it is next gated.

## Verification

Gate, sweep, near-dupe and pipeline tests on SQLite; parity tests on Postgres.
