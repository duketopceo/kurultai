---
index: kurultai/v1
folder: .github/workflows
parent: .github/INDEX.md
updated: 2026-12-29
version: 10
---

# `.github/workflows`

**Does:** GitHub Actions
**Up:** [`.github/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`argus-reviewer.yml`](argus-reviewer.yml) | Argus reviewer on PRs — checks out PR head; code-review-only (`run: 'false'`), SHA-pinned `duketopceo/Argus/action@435d061e` | `secrets.OPENROUTER_API_KEY` · `argus-reviewer.config.ts` · `package.json` | `argus-reviewer-report/` artifact · `argus-reviewer` commit status | 2026-12-25 | 3 | 2026-12-25 checkout PR head for report binding · 2026-09-21 SHA pin + npm 0.2.0 · 2026-09-18 Argus PR review wiring |
| [`ci.yml`](ci.yml) | CI: locked fmt/clippy, coverage test pass, Blood oracle, Brain UI, macOS smoke, cargo-audit, postgres, agent-index | `.github/workflows/ci.yml` | `scripts/audit-agent-index.py` · `website/package.json` | 2026-12-29 | 6 | 2026-12-29 locked clippy/Blood oracle, one coverage test pass, no timing gates · 2026-12-26 Blood oracle compile check · 2026-09-13 run `npm ci` in `website/` before tests so `three` resolves |
| [`dependabot-automerge.yml`](dependabot-automerge.yml) | Enable auto-merge on Dependabot minor and patch PRs; required checks and review still apply | repo "Allow auto-merge" setting | Dependabot PRs | 2026-12-24 | 1 | 2026-12-24 added |
| [`deploy-server-001.yml`](deploy-server-001.yml) | Deploy knowledge.shippedit.dev + work.shippedit.dev on server-001: main push → SSH redeploy + reindex; `repository_dispatch` reindex-only | `secrets.KURULTAI_DEPLOY_HOST` · `secrets.KURULTAI_DEPLOY_SSH_KEY` · host `.env` in `deploy/server-001/` | `deploy/server-001/` scripts · server-001 containers | 2026-09-29 | 1 | 2026-09-29 ported from archived kurultai-private |
| [`deploy.yml`](deploy.yml) | Deploy pipeline: staging branch → staging env, main → production env. | — | — | 2026-07-19 | 1 | 2026-08-16 indexed (v1 seed) |
| [`publish-image.yml`](publish-image.yml) | Build and push versioned solo image to GHCR on `v*` tag (never deploys). | `deploy/server-001/Dockerfile.solo` | — | 2026-11-07 | 1 | 2026-11-07 added |
| [`release.yml`](release.yml) | Build platform binaries and attach them to a GitHub Release. | — | — | 2026-07-26 | 1 | 2026-08-16 indexed (v1 seed) |
| [`self-hosted.yml`](self-hosted.yml) | Disabled until ARC runners exist (kurultai-runners scale set — #20). | — | — | 2026-08-07 | 1 | 2026-08-16 indexed (v1 seed) |

## Recent

- 2026-12-29 — `ci.yml`: locked clippy and Blood oracle checks; one coverage test pass; no timing or size gates
- 2026-12-26 — `ci.yml`: Lint & Test checks that the Blood oracle crate compiles
- 2026-12-25 — `argus-reviewer.yml`: check out PR head instead of synthetic merge commit
- 2026-12-24 — `dependabot-automerge.yml` new: auto-merge for Dependabot minor and patch PRs
- 2026-09-29 — `deploy-server-001.yml` new: server-001 deploy ported from archived kurultai-private (action SHA-pinned, production environment)
- 2026-09-21 — `argus-reviewer.yml` re-pinned `@v0.2.0` tag → full SHA `75492b8a` (mutable-tag-under-secrets finding from a live 0.2.0 dogfood review)
- 2026-09-18 — `argus-reviewer.yml` new: Argus code-review-only lane on PRs (action pinned `@ca2e0ae`, `run: 'false'`, `sandbox: 'false'`); needs `OPENROUTER_API_KEY` repo secret
- 2026-09-13 — `ci.yml`: run `npm ci` in `website/` before `npm test`, and `cd website` so `three` dependency resolves for brain tests
- 2026-09-11 — `ci.yml`: layout-only test step → all website unit tests (labels, chatboard, repoLattice)
- 2026-08-16 — `ci.yml`: Agent index job runs `scripts/audit-agent-index.py`
- 2026-08-16 — indexed this folder (v1 seed)
