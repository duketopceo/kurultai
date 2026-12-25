---
title: "chore: fix dependency audit and consolidate dependency bumps"
type: chore
status: active
date: 2026-12-24
---

# Fix the dependency audit and consolidate dependency bumps

## Problem

The `Dependency audit` job fails on `main`: `cargo audit` reports ten vulnerabilities. The npm projects (`website/`, `web/`, `launch/`) also report advisories. Every open dependency PR inherits the red check, so none can merge. `launch/` and GitHub Actions have no update automation.

## Units

- **U1 Security.** Clear every `cargo audit` and `npm audit` failure. Ignore an advisory only when no fix exists, with its ID and reason recorded.
- **U2 Consolidate.** Apply the pending minor and patch bumps in all four ecosystems. Try each major alone (`jsonwebtoken` 12, `rusqlite`, `@xyflow/react` 13) and keep it only if the build and tests pass with small changes.
- **U3 Upkeep.** Group weekly Dependabot PRs, add the `launch/` and `github-actions` ecosystems, and enable auto-merge for minor and patch updates.
- **U4 Verify.** Rebuild the embedded `ui/` bundle, run all local checks, and confirm CI is green.

## Verification

- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo check --features postgres`, `cargo audit`.
- `npm audit` in `website/`, `web/`, `launch/`; `npm test` in `website/`; a build in `web/`.
- `python3 scripts/audit-agent-index.py`.

## Rollout

One PR. Superseded Dependabot PRs are closed after it merges. Auto-merge still waits for required checks and code-owner review. A schema or storage change is not expected. A SQLite engine upgrade ships with the next release build.
