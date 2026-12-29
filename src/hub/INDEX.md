---
index: kurultai/v1
folder: src/hub
parent: src/INDEX.md
updated: 2026-12-25
version: 5
---

# `src/hub`

**Does:** HUB-4 issued keys + write activity (Postgres only) · #115 role model
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`activity.rs`](activity.rs) | Append-only `hub_activity` log | `sqlx` postgres feature | `src/http/mod.rs` · `src/main.rs` · `src/store/postgres.rs` | 2026-12-25 | 7 | 2026-12-25 setup lock; old index replaced in one transaction (#624) · 2026-12-25 no DDL on connect when the schema is current (#624) · 2026-12-25 test: `list_scoped` returns one team (#115) |
| [`keys.rs`](keys.rs) | Issued API keys + principal resolution | `src/hashutil` · `src/hub/activity.rs` · `src/store/postgres.rs` | `src/http/auth.rs` · `src/store/postgres.rs` | 2026-12-25 | 8 | 2026-12-25 setup runs under the shared advisory lock (#624) · 2026-12-25 catalog-checked schema setup shared with the hub store (#624) · 2026-12-25 blank teams rejected at issue and resolve; index DDL race tolerated; backfill test (#115) |
| [`role.rs`](role.rs) | `HubRole` viewer<contributor<admin + pure `required_role(method, path)` route policy (#115) | `axum` | `src/hub/keys.rs` · `src/http/auth.rs` · `src/main.rs` | 2026-12-25 | 5 | 2026-12-25 `decide-bulk` is admin-only (#540) · 2026-12-25 docs: hub keys cannot remember (#115) · 2026-12-25 role docs match what hub keys can do (#115) · 2026-12-25 `/api/openrouter/*` admin-only |
| [`mod.rs`](mod.rs) | Hub admin module gate | — | `src/lib.rs` | 2026-08-31 | 1 | 2026-08-31 HUB-4 module |

## Recent

- 2026-12-25 — serialised hub schema setup, lock-timeout retries (#624)
- 2026-12-25 — `keys.rs`/`activity.rs`: no schema DDL on connect when already applied (#624)
- 2026-12-25 — `role.rs`: `decide-bulk` needs admin (#540)
- 2026-12-25 — blank teams rejected; index DDL race tolerated; `list_scoped` and backfill tests (#115)
- 2026-12-25 — #115 review: `keys.rs` role default `viewer`; `role.rs` docs corrected; `activity.rs` DDL race tolerated
- 2026-10-27 — #115 slice 1: `role.rs` (viewer/contributor/admin + route policy), role column on issued keys, per-team activity listing
- 2026-08-31 — review fixes: activity index/order, key revoke one, Postgres calls shared DDL
- 2026-08-31 — HUB-4: ensure hub_activity table migrates alongside hub_api_keys
