---
title: Settings page, settings API and agent access controls - Plan
type: feat
date: 2026-12-25
artifact_contract: ce-unified-plan/v1
artifact_readiness: implementation-ready
product_contract_source: ce-plan-bootstrap
execution: code
---

# Settings page, settings API and agent access controls

PR2 of the 4-PR UI sequence. Sources: the deferred list in
`2026-12-24-2358-fix-ui-pages-work-plan.md`, U7 of `2026-12-22-002-feat-mcp-oauth-plan.md`, issue #426.

## Requirements

- R1. A full Settings page in `/ui/` shows instance, auth, features, config, models, sources/repos, OAuth clients, seats and key status.
- R2. `GET`/`PATCH /api/settings` are admin only. Agent bearers, hub keys, Cloudflare viewers, cross-origin and anonymous callers are refused.
- R3. No secret value appears in any response or log. Keys report set / not set only.
- R4. Safe settings are editable and persisted in the store; everything else is read-only with a where-to-change hint.
- R5. Connect-by-URL agent flow and per-seat revoke in "Connect an agent"; revoke makes the next `/mcp` call 401.
- R6. A revoked codename can be re-granted (CLI and UI). Previously revoked token families stay revoked (#426).
- R7. OpenRouter disconnect/replace, per-source counts and last index time, tab label, hardcoded hosts, token-in-history snippet, Uptime row.

Out of scope: ontology auto-classification (PR3), fonts/design system (PR4), brain canvas.

## Key technical decisions

- KTD1. Precedence: **store override > environment > config file > built-in default**. Setting a key to `null` removes the override.
  Exception: a feature switched off with `KURULTAI_FEATURE_<ID>=false` stays off (kill switch).
- KTD2. Editable: `synthesizer.model`, `reranker.model`, `judge.model`, `judge.enabled`, `feature.web_search`, `repos.<source>`.
  All apply without restart. Containment flags (`shared_write`, `remote_ingest`, `provenance_scope`, `hub`),
  embedder model/dimension (fixes the vector space), storage, auth and secrets stay env/file only.
- KTD3. Overrides live in an `Overrides` handle (process-global like `KeyHolder`), loaded from the store at app start,
  read per request by synthesizer, reranker, judge, web search gate, `features::enabled` and the github connector.
  Another process sharing the store picks changes up at its next start.
- KTD4. The settings gate is self-contained and stricter than the write guard: admin token, or verified admin email,
  or a zero-auth direct-loopback caller with a loopback `Host` (the solo install). Any other bearer is refused.
  `/api/settings*` is exempt from hub-key auth so the admin token reaches the gate; `PATCH` is also a write route.
  `POST /api/openrouter/key` and `/connect` use the same gate, so hub-key users lose the browser Connect button.
- KTD5. Model values are shape-checked and `sk-` prefixes refused, so a pasted key cannot be stored or echoed.
- KTD6. Migration v24 adds `settings_overrides` (SQLite; Postgres creates the table on connect).
- KTD7. Re-grant: `agent add` re-keys a codename with no live primary key or seat. A live codename still errors.
  In the UI re-grant mints a seat, which already clears that seat's `revoked_at`.
- KTD8. Agent-facing URL comes from the server (`KURULTAI_API_URL`, else OAuth issuer, else `KURULTAI_PUBLIC_URL`,
  else the page origin), replacing hostnames compiled into the UI.

## Implementation units

- U1. Store: migration v24, settings get/set, per-source stats, seat list, OAuth client list/delete, re-key in `register_agent`.
- U2. `src/settings.rs`: overrides, key validation, live model/web/repo consumers.
- U3. `src/http/settings.rs`: gate, GET, PATCH, OAuth client delete; `DELETE /api/openrouter/key`; status `uptime_secs`/`api_url`; seats in `/api/agents`.
- U4. UI: `SettingsScreen.tsx`, menu entry, agent modal (connect by URL, seats, revoke, re-grant, safe snippets), Store per-source strip.
- U5. Bundle, docs, INDEX rows.

## Verification

Rust gates (fmt, clippy default and postgres, test), `audit-agent-index.py`, website test and tsc, rebuilt `ui/` with no second-build diff.
Tests cover every refused caller class on GET and PATCH, secret non-disclosure, revoke then `/mcp` 401, and re-grant with old token family still dead.

## Assumptions

- Zero-auth loopback counts as the owner, matching the existing solo install.
- Re-grant never revives revoked OAuth token families; the client must authorize again.
- A repo removed from the sync list leaves the index at the next full sync.
- Perplexity and other env keys are reported read-only; only the OpenRouter key has a UI-managed file.
