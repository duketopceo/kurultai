---
index: kurultai/v1
folder: src/store
parent: src/INDEX.md
updated: 2026-12-30
version: 36
---

# `src/store`

**Does:** SQLite kernel + optional Postgres hub store
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`oauth.rs`](oauth.rs) | OAuth clients, single-use codes and rotating hashed tokens (SQLite) | `src/error` · `rusqlite` | `src/store/mod.rs` · `src/http/oauth/token.rs` · `src/http/oauth/authorize.rs` | 2026-12-27 | 8 | 2026-12-27 schema 28 expectation (#607) · 2026-12-27 migration test expects schema 27 · 2026-12-25 revoked codes stay dead test · 2026-12-25 list and delete OAuth clients |
| [`migrations.rs`](migrations.rs) | SQLite schema migrations + `ensure_multivec_table` (lazy `atoms_multivec`) | `src/error` | `src/export/mod.rs` · `src/http/ingest.rs` · `src/ontology/mod.rs` · `src/quality/gate.rs` · `src/quality/near_dupe.rs` | 2026-12-27 | 19 | 2026-12-27 migration 28 atom_archive (#607) · 2026-12-27 migration 27 `atom_pending_removal` (#607) · 2026-12-25 a set-up vector table is not rewritten on open (#624) · 2026-12-25 migration 26: vector provenance (#622) |
| [`mod.rs`](mod.rs) | Store trait, open_store, SqliteVecStore, multivec lane, FTS sanitizer routing | `src/blood_core.rs` · `src/error` · `src/hashutil` · `src/memory` · `src/types` | `src/export/mod.rs` · `src/http/ingest.rs` · `src/ontology/mod.rs` · `src/quality/gate.rs` · `src/app/context.rs` · `src/http/device_auth.rs` · `src/http/device.rs` · `src/collections.rs` · `tests/blood_fts_sidecar.rs` | 2026-12-30 | 48 | 2026-12-30 batched ontology entity lookup/upsert and atomic graph insert with trait defaults · 2026-12-29 `has_ontology_tables` capability for sweep (#630) · 2026-12-29 batched `get_chunk_neighbors` grouped IN with 500-index slices; required Store method · 2026-12-29 preserve 32-term/64-word FTS cap with Blood sanitizer dispatch · 2026-12-28 route FTS sanitizer through Blood with Rust fallback · 2026-12-28 scan cursors, processor scope invalidation and written IDs from `upsert_changed` · 2026-12-28 default writer-only reads; lazy HTTP reader pool opens readers on demand · 2026-12-28 no write lock when nothing changes; stale input hash is written (#607) |
| [`postgres.rs`](postgres.rs) | Optional PostgresStore (--features postgres) | `src/error` · `src/hashutil` · `src/hub/activity.rs` · `src/memory` · `src/types` | `src/export/mod.rs` · `src/http/ingest.rs` · `src/ontology/mod.rs` · `src/quality/gate.rs` · `src/quality/near_dupe.rs` | 2026-12-29 | 34 | 2026-12-29 skip ontology prune on hub store; Postgres sweep regression test (#630) · 2026-12-29 batched `get_chunk_neighbors` via UNNEST with team-scope test · 2026-12-28 persisted scan cursors/processor scope and written IDs from `upsert_changed` · 2026-12-28 source exclusion and trusted lane in SQL search predicates |

## Recent

- 2026-12-30 — `mod.rs`: batched ontology entity reads/upserts and atomic insert-if-absent graph writes; SQLite overrides with defaults for other stores
- 2026-12-29 — `mod.rs` / `postgres.rs`: Postgres sweep skips ontology maintenance when tables are absent; regression test covers dry-run and real sweep (#630)
- 2026-12-29 — sync main: batched neighbor expansion and perf recovery retained alongside Blood FTS sanitizer
- 2026-12-29 — perf recovery U6: batched `get_chunk_neighbors` on SQLite (grouped IN, 500-index slices) and Postgres (UNNEST); required Store method; multi-chunk and Postgres team-scope tests
- 2026-12-28 — perf recovery U5: scan cursor and processor-scope metadata; `upsert_changed` returns written IDs and skips unchanged rows; epoch bumps only on change; FTS lookup deferred
- 2026-12-28 — `mod.rs`: default store is writer-only; serve opts into lazy fixed-slot reader pool (cap 8), one warning then writer fallback
- 2026-12-28 — `mod.rs`/`postgres.rs`: excluded sources filtered at SQL limit; SQLite KNN widens without cap
- 2026-12-28 — route FTS sanitizer through Blood with validated output and Rust fallback
- 2026-12-29 — FTS sanitizer keeps main 32-term/64-word bounds while using Blood for within-bounds queries
- 2026-12-28 — review fixes for batched reconcile steps: lock strength, no idle write lock, stale input hash (#607 U4)
- 2026-12-28 — batched duplicate and pending steps, unchanged atoms unwritten on full index (#607 U4)
- 2026-12-27 — reconcile surface: per-source mode, dry run, archive commands, status (#607 U5)
- 2026-12-27 — deleted-file reconcile, off by default (#607)
- 2026-12-27 — `atom_pending_removal` and deterministic hash keeper (#607)
- 2026-12-27 — `mod.rs`, `postgres.rs`: folder source root identity (#607)
- 2026-12-25 — `mod.rs`: widening team KNN window (#606)
- 2026-12-25 — `mod.rs`: SQLite team lane before the search limit (#606)
- 2026-12-25 — serialised hub schema setup, lock-timeout retries (#624)
- 2026-12-25 — `postgres.rs`/`migrations.rs`: setup writes nothing when the schema is current (#624)
- 2026-12-25 — `mod.rs`/`postgres.rs`: `replace_source` (#622)
- 2026-12-25 — `mod.rs`: FTS MATCH bounded to 32 terms and 64 words (#614)
- 2026-12-25 — dead code: unused `load_embedding_sync` removed
- 2026-12-25 — `postgres.rs`: hub project filters skip rows with unparseable metadata (#612)
- 2026-12-25 — `mod.rs`: insert-if-absent link, capped proposal insert, reserved codename
- 2026-12-25 — `migrations.rs`: v25 marks extractor links and dedupes classifier proposals
- 2026-12-25 — `migrations.rs`: v22-v24 upgrade test
- 2026-12-25 — ontology auto-classification at index time (agent-lane proposals), no entities from code, one instance per document
- 2026-12-25 — `mod.rs`, `migrations.rs`, `postgres.rs`: search latency — chunk expression index and SQLite read pool
- 2026-12-25 — with `provenance_scope` off, seat writes keep the header device and stored codename
- 2026-12-25 — `migrations.rs`: v24 settings_overrides; `mod.rs`: settings, seats, stats, clients; re-key revoked codename; `oauth.rs`: list and delete OAuth clients; `postgres.rs`: settings_overrides
- 2026-12-25 — `mod.rs`: missing agent registry resolves to `None`; `postgres.rs`: 42P07 tolerated
- 2026-12-25 — `mod.rs`, `postgres.rs`: scoped single-row lookups apply the team condition in SQL (#115)
- 2026-12-25 — `mod.rs`: `SearchFilter::admits` Rust-side hub lane predicate (#115); `postgres.rs`: `hub_api_keys.role` DDL
- 2026-12-25 — `mod.rs`: agent key lookup defaults to no agent, so an unknown bearer is 401 on Postgres
- 2026-12-25 — `mod.rs`: superseded repo chunk coverage
- 2026-12-22 — MCP OAuth server (`feat/mcp-oauth`): per-approver seats, stable grace refresh, DCR cap eviction, Cursor callback
- 2026-12-22 — `migrations.rs` schema v20 `collections` table; `mod.rs` collection upsert/get/list/delete + `list_atoms_by_source`
- 2026-10-03 — `mod.rs`/`postgres.rs`/`migrations.rs`: bi-temporal-lite (U4) — schema v17 superseded_at/by, SearchFilter as_of+include_superseded, mark_superseded, supersede predicates in fts+vector search
- 2026-09-23 — `mod.rs`: `Store::atom_epoch()` + `SqliteVecStore.atom_epoch` counter bumped on upsert/batch/delete/lane/auto-merge (not `touch_access`); default `u64::MAX` = untrackable store → always-live assembly (#324)
- 2026-12-25 — `db_rows`/`db_count` merged into `Store::db_page`; `source_chunks` takes optional `source_id` bounds
- 2026-09-19 — `mod.rs`: `get_thread(id)` added (trait + SqliteVecStore) for id-vs-name collision resolution; regression test `get_thread_prefers_id_over_colliding_name`
- 2026-09-16 — schema v16 `agent_seats` + `device_flows.instance_id`; `issue_agent_seat_token` (codename+seat, no `codename-2`), `revoke_agent`, `deny_device_flow`; `resolve_agent_by_key_hash` resolves active seat keys
- 2026-09-15 — `mod.rs`/`postgres.rs`: tier paths use `classify_atom` so `TierPolicy.rules` apply (#325)
- 2026-09-15 — `delete_ontology_entity` (cascades links) + `delete_ontology_link` on Store trait; SQLite impl, Postgres stubs (#320)
- 2026-09-11 — schema v15 `ontology_proposals`; Store: `insert/get/list/decide_ontology_proposal` (decide guarded to pending-only transitions); postgres stubs (#118)
