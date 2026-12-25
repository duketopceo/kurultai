---
title: "chore: scrub personal and infrastructure identifiers from the public tree"
type: chore
status: completed
date: 2026-12-23
---

# Scrub personal and infrastructure identifiers

## Goal

The public tree identifies the maintainer's personal and employer email addresses, the deploy host's user account, and Cloudflare account, tunnel and Access identifiers. Remove them from the current tree without breaking the deploy, and without rewriting git history.

## Decisions

- **Contact is GitHub-only.** Security reports use GitHub private vulnerability reporting, which is already enabled. Conduct reports go to the maintainer through GitHub. The Cargo `authors` field keeps the name and drops the email.
- **No history rewrite.** The history sweep found no secrets. Rewriting would break every open branch and cannot reach forks or caches.
- **`.mailmap` is deleted.** It only mapped one personal identity onto an employer identity.
- **The one-off session handoff doc is deleted.** It is a private operations note with no lasting project value.
- **Deploy identifiers move to the host's `.env`.** The compose file reads them through `${VAR:?message}`, so a host missing them fails loudly instead of starting without Access checks. `.env.example` and `regen-secrets.sh` carry placeholders only.

## Units

- U1. **Deploy overlay** (`deploy/server-001/**`, `.github/workflows/deploy-server-001.yml`)
  - The Access team, per-instance Access audience tags and per-instance admin emails become env vars: `CF_ACCESS_TEAM`, `PERSONAL_CF_ACCESS_AUDS`, `WORK_CF_ACCESS_AUDS`, `PERSONAL_ADMIN_EMAILS`, `WORK_ADMIN_EMAILS`.
  - The repo checkout mount becomes `${KURULTAI_REPOS_DIR:?...}`. Scripts derive defaults from `$HOME`, not a fixed user path.
  - The Cloudflare account and tunnel IDs become placeholders.
  - The private repo list in `sync-and-reindex-repos.sh` moves to an optional host file, `$KURULTAI_REPOS_LIST` (one repo per line). With no file, only this repo is synced.
  - The workflow drops the hardcoded SSH user fallback. `KURULTAI_DEPLOY_USER` joins the required-secret check, and the remote step uses `cd "$HOME/kurultai"`.
- U2. **Public contact** (`README.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `Cargo.toml`, `INDEX.md`)
- U3. **Code and test fixtures**
  - Real addresses and the real Access team name in tests become `example.test` values.
  - Hardcoded home paths in scripts become `$HOME`-relative.
  - UI copy naming a specific vault item becomes generic.
  - Employer names used as fixtures become a neutral org name.
- U4. **Docs**
  - Strip real emails, the personal domain, Access identifiers, service-token IDs, vault item names, host user paths and employer names from tracked docs.
  - Delete the session handoff doc and update the INDEX rows that point at it.

## Verification

- `git grep` for each removed value returns nothing. The check list lives outside the repo.
- `cargo test --locked`, `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` pass.
- Website tests pass, and `scripts/audit-agent-index.py` passes.
- `docker compose -f deploy/server-001/docker-compose.kurultai.yml config`:
  - fails with the env var named when a value is missing;
  - renders when the values are set.

## Rollout

Before the next redeploy, the operator:

- adds the new variables to the host `.env`;
- writes `~/kurultai-repos.list` with the repos to keep syncing;
- sets `KURULTAI_DEPLOY_USER` in the production environment's secrets.

`docs/deploy.md` lists all of them.
