---
index: kurultai/v1
folder: src/hub
parent: src/INDEX.md
updated: 2026-12-25
version: 2
---

# `src/hub`

**Does:** HUB-4 issued keys + write activity (Postgres only) · #115 role model
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`activity.rs`](activity.rs) | Append-only `hub_activity` log | `sqlx` postgres feature | `src/http/mod.rs` · `src/main.rs` · `src/store/postgres.rs` | 2026-12-25 | 4 | 2026-12-25 concurrent first-time DDL race tolerated · 2026-10-27 `list_scoped(team, limit)` for per-team activity (#115) · 2026-08-31 order by at DESC, id DESC; migrate_conn for shared DDL |
| [`keys.rs`](keys.rs) | Issued API keys + principal resolution | `src/hashutil` · `src/hub/activity.rs` | `src/http/auth.rs` | 2026-12-25 | 5 | 2026-12-25 column default is `viewer` after backfill (#115) · 2026-10-27 `role` column (legacy keys backfill admin), `issue(.., role)`, `HubPrincipal.role` (#115) · 2026-08-31 revoke_by_prefix targets one key via id |
| [`role.rs`](role.rs) | `HubRole` viewer<contributor<admin + pure `required_role(method, path)` route policy (#115) | `axum` | `src/hub/keys.rs` · `src/http/auth.rs` · `src/main.rs` | 2026-12-25 | 3 | 2026-12-25 role docs match what hub keys can do (#115) · 2026-12-25 `/api/openrouter/*` admin-only · 2026-10-27 added (#115) |
| [`mod.rs`](mod.rs) | Hub admin module gate | — | `src/lib.rs` | 2026-08-31 | 1 | 2026-08-31 HUB-4 module |

## Recent

- 2026-12-25 — #115 review: `keys.rs` role default `viewer`; `role.rs` docs corrected; `activity.rs` DDL race tolerated
- 2026-10-27 — #115 slice 1: `role.rs` (viewer/contributor/admin + route policy), role column on issued keys, per-team activity listing
- 2026-08-31 — review fixes: activity index/order, key revoke one, Postgres calls shared DDL
- 2026-08-31 — HUB-4: ensure hub_activity table migrates alongside hub_api_keys
- 2026-08-31 — HUB-4 issued keys, AE5 team filter, durable write log
