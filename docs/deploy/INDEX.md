---
index: kurultai/v1
folder: docs/deploy
parent: docs/INDEX.md
updated: 2026-12-25
version: 3
---

# `docs/deploy`

**Does:** Hub / Railway operator recipes
**Up:** [`docs/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`../deploy.md`](../deploy.md) | Hosted instances: topology, redeploy, health checks, backups, rollback | `deploy/server-001/` | `deploy/server-001/redeploy.sh` | 2026-11-07 | 1 | 2026-11-07 added |
| [`railway-hub.md`](railway-hub.md) | HUB-3 Railway / compose hub recipe | `docs/plans/2026-08-15-001-feat-hub3-railway-transport-plan.md` | `Dockerfile` · `docker-compose.hub.yml` | 2026-09-01 | 3 | 2026-09-01 HUB-4 team_id note · 2026-08-29 HOME=/tmp for nobody · 2026-08-29 HUB-3 transport recipe |

## Recent

- 2026-12-25 — fixed `deploy.md` link
- 2026-11-07 — `deploy.md`: single source for hosted deploy flow
- 2026-09-01 — `railway-hub.md` HUB-4 team_id filtering shipped
- 2026-08-29 — HUB-3 `railway-hub.md` (nobody `HOME=/tmp`)
