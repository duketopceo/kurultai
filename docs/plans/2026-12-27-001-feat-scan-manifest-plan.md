---
title: Scan manifest for folder sources - Plan
type: feat
date: 2026-12-27
status: active
---

# Scan manifest - Plan

Unit U1 of the deleted-file reconcile work (#607). No deletion behaviour changes here.

## Goal

A full scan of a folder source says which files it saw, so a later unit can tell
"file absent" from "file present but not read".

## Design

- `Connector::scan()` returns `Scan { atoms, manifest }`. The default wraps
  `full_sync()` with no manifest, so `inbox`, `pond` and `dayflow` are untouched.
- `markdown`, `json` and `github` return `Manifest { present_paths, skipped_paths, root, incomplete }`.
  - `present_paths`: in scope and read. An empty file is present with no atoms.
  - `skipped_paths`: in scope, exists, content not turned into atoms (oversize,
    non-UTF-8, minified, a link the code walk does not follow, not a regular
    file). Stored atoms should be kept. An entry may be a directory, so later
    units use `Manifest::is_skipped`.
  - Filter-excluded files are in neither list.
  - Directory and stat errors keep failing the scan. Entries the dump walk used to
    pass over in silence (unresolvable symlinks) mark the manifest incomplete.
  - Malformed dump files keep failing the scan, as today.
- Root identity is canonical path plus device id, read before and after the walk.
  A change mid-scan marks the manifest incomplete.
- `Manifest::deletion_block(baseline)` refuses when the scan is incomplete, the
  root is unavailable, no file was seen, there is no baseline yet, or the root
  differs from the baseline.
- The baseline is written once, from a complete non-empty scan, and never replaced
  automatically. A later unit adds the owner action that resets it.
- Storage: SQLite uses the existing `store_meta` table, with no migration.
  Postgres gets the same key/value table through `ensure_ddl`.
- The pipeline calls `scan()` on full runs, logs counts and the block reason at
  debug level, and otherwise behaves as before.

## Limits left to later units

- A mount inside the root that is unmounted leaves an empty directory, and the
  root identity does not change.
- The identity has no host part, so two hosts sharing one Postgres store under one
  source name can look alike. This matters before Postgres reconcile is enabled.
- Device ids can change across a remount. The block is then permanent until the
  owner reset exists, and is only logged at debug level.

## Tests

`tests/scan_manifest.rs`: unreadable subdirectory, unresolvable symlink, missing
root, empty root, changed device, filter-excluded against oversize files, and the
baseline on SQLite and Postgres.
