---
index: kurultai/v1
folder: deploy
parent: INDEX.md
updated: 2026-12-28
version: 5
---

# `deploy`

**Does:** Instance-specific deployment recipes and runtime configuration.

## Children

- [`selfhost/`](selfhost/INDEX.md) — Reverse-proxy and tunnel examples for the self-host compose file.
- [`server-001/`](server-001/INDEX.md) — Two-instance Kurultai stack on Ubuntu 24.04 / Docker.

## Files

_None._

## Recent

- 2026-12-28 — reconcile follow-ups: kept paths, restored rows, config merge (#607 U5)
- 2026-12-25 — `server-001/`: removed stale workflow template
- 2026-12-25 — PR1 review fixes: admin-token compare, `can_post`, team-scoped atom list, Access JWT claims, repo sync guards
- 2026-11-07 — added `selfhost/` proxy/tunnel examples
- 2026-09-05 — `server-001/` add `add-agent-api-hostnames.sh` for agent-only API subdomains
- 2026-09-04 — added `server-001/` Kurultai personal + work + landing stack.
