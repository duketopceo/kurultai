---
index: kurultai/v1
folder: docs/agent-zero
parent: docs/INDEX.md
updated: 2026-08-16
version: 1
---

# `docs/agent-zero`

**Does:** v1 Agent Zero issue pack (historical)
**Up:** [`docs/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`ISSUE-001-scheduled-background-indexing.md`](ISSUE-001-scheduled-background-indexing.md) | Scheduled Background Indexing | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`ISSUE-002-query-result-citations.md`](ISSUE-002-query-result-citations.md) | Query Result Citations | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`ISSUE-003-multi-hop-reasoning.md`](ISSUE-003-multi-hop-reasoning.md) | ISSUE: Multi-hop Reasoning (Graph Orchestration) | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`ISSUE-004-agent-installer.md`](ISSUE-004-agent-installer.md) | ISSUE: Agent-Level CLI Installer | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`PR-001-dev-dashboard-http-daemon.md`](PR-001-dev-dashboard-http-daemon.md) | PR: Dev Dashboard (HTTP Daemon + WebSocket) | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |

## Recent

- 2026-08-16 — indexed this folder (v1 seed)

## Notes

Historical Agent Zero pack follows. Do not treat as the live Phase 6 queue.

---
tags: [agent-zero, index, v1]
related:
  - docs/agent-zero/ISSUE-001-scheduled-background-indexing.md
  - docs/agent-zero/ISSUE-002-query-result-citations.md
  - docs/agent-zero/ISSUE-003-multi-hop-reasoning.md
  - docs/agent-zero/ISSUE-004-agent-installer.md
  - docs/agent-zero/PR-001-dev-dashboard-http-daemon.md
  - docs/plans/2026-07-25-006-feat-v1-agent-zero-batch-plan.md
---
# Kurultai Agent Zero drafts → GitHub (v1)

**Last Updated:** 2026-07-25  
**Source zip:** `Downloads/agent-zero-selected-6-20260725-150923.zip`  
**Repo:** [duketopceo/kurultai](https://github.com/duketopceo/kurultai)

---

## GitHub issues created

| Draft | GitHub | Priority | Title |
|-------|--------|----------|-------|
| ISSUE-004-agent-installer.md | [#72](https://github.com/duketopceo/kurultai/issues/72) | P0 | Agent-level CLI installer (personal) — batch PR plan `docs/plans/2026-07-25-006-feat-v1-agent-zero-batch-plan.md` |
| ISSUE-001-scheduled-background-indexing.md | [#73](https://github.com/duketopceo/kurultai/issues/73) | P0 | Scheduled indexing — nightly/idle/status in batch |
| ISSUE-003-multi-hop-reasoning.md | [#74](https://github.com/duketopceo/kurultai/issues/74) | P1 | Multi-hop — tag hop + graph_chain in batch |
| ISSUE-002-query-result-citations.md | [#75](https://github.com/duketopceo/kurultai/issues/75) | P1 | Citations contract fields in batch |
| PR-001-dev-dashboard-http-daemon.md | [#76](https://github.com/duketopceo/kurultai/issues/76) | P2 | Dev dashboard `/ui` + `/api/status` (HTTP; WebSocket deferred) |

Master plan: [#27](https://github.com/duketopceo/kurultai/issues/27)

---

## Recommended v1 execution order

1. **#72** Agent installer — barrier to entry  
2. **#73** Scheduled indexing — stale data (builds on Phase 5 daemon poll / notify)  
3. **#74** Multi-hop — multi-doc answers (RRF already shipped)  
4. **#75** Citations — complete provenance contract (partially shipped)  
5. **#76** Dashboard — stretch after P0/P1  

---

## Local draft files

Full Agent Zero specs (problem, architecture, AC, open questions):

- [ISSUE-001-scheduled-background-indexing.md](./ISSUE-001-scheduled-background-indexing.md)
- [ISSUE-002-query-result-citations.md](./ISSUE-002-query-result-citations.md)
- [ISSUE-003-multi-hop-reasoning.md](./ISSUE-003-multi-hop-reasoning.md)
- [ISSUE-004-agent-installer.md](./ISSUE-004-agent-installer.md)
- [PR-001-dev-dashboard-http-daemon.md](./PR-001-dev-dashboard-http-daemon.md)

---

## Auth note

Issues were created with a second GitHub account (can open/close issues). Milestone + custom label create returned 404 (needs `duketopceo` admin). Re-auth when ready:

```bash
gh auth login -h github.com -u duketopceo
gh api repos/duketopceo/kurultai/milestones -f title="v1 Release" -f state=open
```

---

**Created by:** Agent Zero drafts → imported for duketopceo/kurultai v1  
**Date:** 2026-07-25

