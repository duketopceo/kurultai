---
index: kurultai/v1
folder: .github
parent: INDEX.md
updated: 2026-12-29
version: 5
---

# `.github`

**Does:** CI, templates, CODEOWNERS
**Up:** [`INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../docs/agent-index.md)

## Children

- [`ISSUE_TEMPLATE/`](ISSUE_TEMPLATE/INDEX.md) — Issue templates
- [`workflows/`](workflows/INDEX.md) — GitHub Actions

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`CODEOWNERS`](CODEOWNERS) | Default owner for all paths — require @duketopceo approval. | — | — | 2026-08-31 | 2 | 2026-08-31 require @duketopceo approval on all changes · 2026-08-16 indexed (v1 seed) |
| [`PULL_REQUEST_TEMPLATE.md`](PULL_REQUEST_TEMPLATE.md) | PULL_REQUEST_TEMPLATE.md | — | — | 2026-08-01 | 1 | 2026-08-16 indexed (v1 seed) |
| [`dependabot.yml`](dependabot.yml) | Dependabot version updates (weekly, grouped per ecosystem). | — | — | 2026-12-24 | 2 | 2026-12-24 grouped updates, launch and github-actions added · 2026-08-16 indexed (v1 seed) |

## Recent

- 2026-12-29 — `workflows/ci.yml`: locked clippy and Blood oracle checks; one coverage test pass; no timing or size gates
- 2026-12-25 — `workflows/argus-reviewer.yml`: bind reviews to the checked-out PR head
- 2026-12-24 — grouped Dependabot updates and `workflows/dependabot-automerge.yml`
- 2026-09-18 — `workflows/argus-reviewer.yml` new: Argus review-only PR lane (needs `OPENROUTER_API_KEY` secret)
- 2026-08-31 — `CODEOWNERS`: require @duketopceo approval for all changes
- 2026-08-16 — `workflows/ci.yml`: Agent index audit job
- 2026-08-16 — indexed this folder (v1 seed)
