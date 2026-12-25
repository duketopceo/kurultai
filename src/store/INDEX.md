---
index: kurultai/v1
folder: src/store
parent: src/INDEX.md
updated: 2026-12-25
version: 17
---

# `src/store`

**Does:** SQLite kernel + optional Postgres hub store
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`oauth.rs`](oauth.rs) | OAuth clients, single-use codes and rotating hashed tokens (SQLite) | `src/error` · `rusqlite` | `src/store/mod.rs` · `src/http/oauth/token.rs` · `src/http/oauth/authorize.rs` | 2026-12-25 | 6 | 2026-12-25 revoked codes stay dead test · 2026-12-25 list and delete OAuth clients · 2026-12-22 indexed |
| [`migrations.rs`](migrations.rs) | SQLite schema migrations + `ensure_multivec_table` (lazy `atoms_multivec`) | `src/error` | `src/export/mod.rs` · `src/http/ingest.rs` · `src/ontology/mod.rs` · `src/quality/gate.rs` · `src/quality/near_dupe.rs` | 2026-12-25 | 15 | 2026-12-25 v25 marks extractor links and dedupes classifier proposals · 2026-12-25 v25 `ontology_classified` · 2026-12-25 v22-v24 upgrade test · 2026-12-25 settings_overrides is v24 · 2026-12-25 v24 settings_overrides · 2026-12-25 `ensure_chunk_index` expression index (no schema bump) · 2026-12-22 schema v21 `oauth_clients`/`oauth_codes`/`oauth_tokens` · 2026-10-07 `ensure_multivec_table` (lazy, no schema bump) (#424) · schema v17 `superseded_at`/`superseded_by` + idx · 2026-09-16 v16 `agent_seats` + `device_flows.instance_id` · 2026-12-22 schema v20 `collections` table |
| [`mod.rs`](mod.rs) | Store trait, open_store, SqliteVecStore, multivec lane | `src/error` · `src/hashutil` · `src/memory` · `src/types` | `src/export/mod.rs` · `src/http/ingest.rs` · `src/ontology/mod.rs` · `src/quality/gate.rs` · `src/app/context.rs` · `src/http/device_auth.rs` · `src/http/device.rs` · `src/collections.rs` | 2026-12-25 | 27 | 2026-12-25 insert-if-absent link, capped proposal insert, reserved codename · 2026-12-25 classification markers · 2026-12-25 `settings_apply` transaction; revoke drops pending codes · 2026-12-25 settings, seats, stats, clients; re-key revoked codename · 2026-12-25 bounded WAL size + `checkpoint_wal`; poisoned readers recovered; reader open failure falls back to the writer · 2026-12-25 read-only connection pool for queries; neighbor-chunk lookup uses `idx_atoms_chunk` · 2026-12-25 targeted pending-link query (`has_pending_link_proposal`) · 2026-12-25 seat scope grant uses the stored agent codename · 2026-12-25 no agent registry / OAuth store resolves to `None` (401, not 500) · 2026-12-25 `get_by_source_id_scoped` / `get_by_chunk_meta_scoped` (#115) |
| [`postgres.rs`](postgres.rs) | Optional PostgresStore (--features postgres) | `src/error` · `src/hashutil` · `src/hub/activity.rs` · `src/memory` · `src/types` | `src/export/mod.rs` · `src/http/ingest.rs` · `src/ontology/mod.rs` · `src/quality/gate.rs` · `src/quality/near_dupe.rs` | 2026-12-25 | 17 | 2026-12-25 `settings_apply` transaction · 2026-12-25 settings_overrides · 2026-12-25 chunk index tolerates NUL escapes and never blocks open · 2026-12-25 `idx_hub_atoms_chunk` for neighbor-chunk lookup · 2026-12-25 targeted pending-link query (`has_pending_link_proposal`) · 2026-12-25 `duplicate_table` (42P07) is a benign catalog race · 2026-12-25 team condition in scoped single-row lookups; role default `viewer` (#115) · 2026-12-25 test: an unknown agent key hash is `None` |

## Recent

- 2026-12-25 — `mod.rs`: insert-if-absent link, capped proposal insert, reserved codename
- 2026-12-25 — `migrations.rs`: v25 marks extractor links and dedupes classifier proposals
- 2026-12-25 — `migrations.rs`: v22-v24 upgrade test
| - 2026-12-25 — `mod.rs`, `migrations.rs`, `postgres.rs`: search latency — chunk expression index and SQLite read pool |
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
- 2026-09-08 — `Store::db_rows` + `SqliteVecStore::db_rows_sync`: read-only whitelisted browse (atoms table / derived shared-tag links) for the /ui/db view
- 2026-09-06 — v14 `device_flows` migration; `Store` device-flow + `issue_agent_token` methods
- 2026-08-31 — review fixes: reject team atoms missing team_id, use shared hub_activity DDL
- 2026-08-29 — `database_url_from_env` (`KURULTAI_DATABASE_URL` then `DATABASE_URL`)

