---
index: kurultai/v1
folder: deploy/server-001
parent: deploy/INDEX.md
updated: 2026-12-25
version: 5
---

# `deploy/server-001`

**Does:** Docker Compose stack for two isolated Kurultai instances (personal + work) with a shared landing page and Cloudflare Tunnel.

## Children

- [`landing/`](landing/INDEX.md) — Static landing page pointing to `knowledge.shippedit.dev` and `work.shippedit.dev`.

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`Dockerfile.solo.dockerignore`](Dockerfile.solo.dockerignore) | Build-context exclusions used by BuildKit for `Dockerfile.solo`. | Docker build context | — | 2026-11-07 | 2 | 2026-11-07 renamed from unused `.dockerignore` (context is repo root) |
| [`.env.example`](.env.example) | Required environment variables and secrets. | real `.env` on host | — | 2026-09-04 | 1 | 2026-09-04 private fork seed |
| [`Dockerfile.solo`](Dockerfile.solo) | Solo SQLite image: cargo-chef multi-stage, digest-pinned, non-root, HEALTHCHECK, OCI labels. | Rust build deps | — | 2026-11-07 | 2 | 2026-11-07 cargo-chef + digests + healthcheck · 2026-09-04 private fork seed |
| [`add-kurultai-tunnel.sh`](add-kurultai-tunnel.sh) | Add `knowledge`/`work` DNS + tunnel ingress. | `CLOUDFLARE_API_TOKEN` | — | 2026-09-04 | 1 | 2026-09-04 private fork seed |
| [`add-agent-api-hostnames.sh`](add-agent-api-hostnames.sh) | Add `api-knowledge`/`api-work` agent-only hostnames. | `CLOUDFLARE_API_TOKEN` | — | 2026-09-05 | 1 | 2026-09-05 agent API hostnames bypass Access |
| [`docker-compose.kurultai.yml`](docker-compose.kurultai.yml) | Compose for personal, work, landing. Secrets use `:?` guards — compose fails loudly if `.env` isn't passed. Personal enables `KURULTAI_FEATURE_REMOTE_INGEST` + `SHARED_WRITE` (admin token). | `.env` populated | — | 2026-10-06 | 5 | 2026-10-06 shared_write + PERSONAL_ADMIN_TOKEN on personal svc · 2026-10-04 `PERPLEXITY_API_KEY` env passthrough on personal+work (pplx-embed backend) ·2026-10-03 remote ingest flag on personal svc · 2026-09-30 dropped cloudflared svc (another tunnel owns name) + required-secret guards · 2026-09-04 private fork seed |
| [`regen-secrets.sh`](regen-secrets.sh) | Regenerate API keys and MCP/ingest secrets. | `openssl` | — | 2026-09-04 | 1 | 2026-09-04 private fork seed |
| [`redeploy.sh`](redeploy.sh) | Build or `--pull` image, cold-backup volumes, swap, health-gate, auto-rollback; `backup`/`rollback` modes. | host Docker, `.env` | — | 2026-11-07 | 2 | 2026-11-07 backup + health gate + rollback + GHCR pull · 2026-09-04 redeploy #268 +
| [`REINDEX-FROM-OTHER-REPOS.md`](REINDEX-FROM-OTHER-REPOS.md) | Webhook/reindex dispatch snippet for other repos | `gh` PAT, `kurultai-reindex` dispatch | — | 2026-09-04 | 1 | 2026-09-04 reindex trigger docs |
| [`sync-and-reindex-repos.sh`](sync-and-reindex-repos.sh) | Mirror the `owner/repo` entries in `~/kurultai-repos.list` (default: `kurultai`) under `$KURULTAI_REPOS_DIR` + `index --full`; writes the list as the `repos` index allowlist; merges managed `[sources.*]` sections instead of overwriting config.toml | git, Docker | — | 2026-12-25 | 4 | 2026-12-25 abort on a missing listed checkout; restart the container when `repos` changes · 2026-12-25 `repos` allowlist, multi-org entries, unlisted-owner abort · 2026-10-06 config merge (was clobbering `[embed]` → embed_dim crash loop) |
| [`github-deploy-workflow.yml.example`](github-deploy-workflow.yml.example) | Actions template: main push → SSH redeploy + reindex; `repository_dispatch` reindex-only | secrets | — | 2026-09-04 | 1 | 2026-09-04 CI/CD hook |

## Recent

- 2026-12-25 — repo sync: missing-checkout abort and restart on allowlist change
- 2026-11-07 — Dockerfile.solo cargo-chef/pinned; redeploy.sh backup+gate+rollback; see `docs/deploy.md`
- 2026-09-29 — ported from kurultai-private into the public repo; kurultai-private archived. Host `.env` on server-001 is unchanged and remains the only place real secrets live.
- 2026-09-05 — add `add-agent-api-hostnames.sh` for agent-only `api-knowledge`/`api-work` hostnames
- 2026-09-04 — index `REINDEX-FROM-OTHER-REPOS.md`
- 2026-09-04 — repos mirror + redeploy/reindex scripts for knowledge.shippedit.dev
- 2026-09-04 — initial two-instance Kurultai stack for `knowledge.shippedit.dev` and `work.shippedit.dev`.
