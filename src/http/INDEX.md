---
index: kurultai/v1
folder: src/http
parent: src/INDEX.md
updated: 2026-12-29
version: 43
---

# `src/http`

**Does:** Daemon HTTP + Brain UI + MCP SSE
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

- [`oauth/`](oauth/INDEX.md) — OAuth 2.1 authorization server for `/mcp`

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`approver.rs`](approver.rs) | Shared human-approver gate: verified Cloudflare Access JWT or direct loopback, plus admin list | `src/http/cf_access.rs` · `src/http/auth.rs` · `src/http/hey.rs` | `src/http/device.rs` · `src/http/agents.rs` · `src/http/oauth/authorize.rs` | 2026-12-22 | 1 | 2026-12-22 indexed |
| [`agents.rs`](agents.rs) | Browser/operator endpoints (`GET /api/agents`, `POST /api/agents/token`, `POST /api/agents/revoke`) self-gated by human approver | `src/http/device` · `src/http/auth` · `src/store` | `src/http/mod.rs` | 2026-12-25 | 9 | 2026-12-25 classifier codename is reserved · 2026-12-25 list returns seats · 2026-12-25 hub-key and loopback access to agent tokens is decided here, apart from device approval · 2026-12-25 literal admin-token compare; approver check reads `WriteAuthConfig` · 2026-12-22 approver checks moved to `approver.rs` |
| [`atoms.rs`](atoms.rs) | `GET /api/atoms/{id}`: full atom without embedding, with `memory_tier`; hub team visibility | `src/mcp/brain.rs` · `src/store` · `src/http/auth.rs` | `src/http/mod.rs` | 2026-12-25 | 6 | 2026-12-25 404 outside the seat scope · 2026-12-25 test: the `/api/atoms` list is team-scoped · 2026-12-25 added |
| [`auth.rs`](auth.rs) | Hub API-key / admin token gate + CF Access fallback | `src/hashutil` · `src/hub/keys.rs` · `src/http/cf_access.rs` | `src/daemon/mod.rs` | 2026-12-25 | 20 | 2026-12-25 team keys: closed-by-default reads, `/mcp` gate, limits after the lane (#606) · 2026-12-25 model-key routes use the Settings gate · 2026-12-25 settings write routes, self-gated; cross-origin check |
| [`cf_access.rs`](cf_access.rs) | Verify Cloudflare Access JWTs (`CF_Authorization` cookie / `Cf-Access-Jwt-Assertion`) for human browser auth | `jsonwebtoken` · `reqwest` | `src/http/auth.rs` | 2026-12-25 | 5 | 2026-12-25 test helper temp dirs are unique across parallel tests · 2026-12-25 require `exp`/`iss`/`aud`; 10s certs fetch timeout · 2026-12-22 test helper signs for a chosen email |
| [`device.rs`](device.rs) | `kurultai connect` endpoints: `POST /api/device/code`, `/api/device/token`, `GET/POST /connect` approval page (admin-only approval: admin token, Access admin, or zero-auth loopback) | `src/http` · `src/store` · `src/hashutil` | `src/http/mod.rs` · `src/http/agents.rs` | 2026-12-25 | 8 | 2026-12-25 `auto-classify` reserved · 2026-12-25 device flow lowercases the codename · 2026-12-25 only an admin approves a device flow · 2026-12-25 literal admin-token compare |
| [`collections.rs`](collections.rs) | Collections REST (`/api/collections`, schema CRUD, row upsert/query/delete, Keep Receipts import) | `src/collections` · `src/error` · `src/write_policy` · `src/brain` | `src/http/mod.rs` · `src/http/auth.rs` | 2026-12-25 | 3 | 2026-12-25 row routes refused to scoped seats · 2026-12-25 refuse hub keys on every route (#115) · 2026-12-22 added — typed collections U1 |
| [`repos.rs`](repos.rs) | Read-only repo index (`GET /api/repos`, `/api/repos/tree`, `/api/repos/file`) over `source = "repos"` atoms | `src/store` · `src/types` | `src/http/mod.rs` | 2026-12-25 | 3 | 2026-12-25 refuse team-scoped hub keys (#115) · 2026-12-25 added — repo list, tree and file chunks |
| [`device_auth.rs`](device_auth.rs) | Device-code login endpoints (`/auth/device/*`) for hosted agent tokens | `src/http` · `src/store` · `src/hashutil` | `src/http/mod.rs` | 2026-12-25 | 6 | 2026-12-25 approval takes the same admin rule as `/connect` · 2026-12-25 approver comes from a verified identity, as on `/connect` · 2026-09-16 `create_device_flow` gains `instance_id`; `human_base_url` shared with `device.rs` |
| [`hey.rs`](hey.rs) | Multi-agent message board REST (`/api/hey/...`) | `src/store` · `src/brain` · `src/error` | `src/daemon/mod.rs` · `src/http/mod.rs` · `src/http/proposals.rs` · `src/http/ontology_write.rs` | 2026-12-25 | 6 | 2026-12-25 `can_post` dry-runs the writer rule; `is_agent_caller` shared with human-only lanes · 2026-09-19 `resolve_thread_id` prefers `get_thread(id)` over name — path ids no longer hop to threads named with that UUID · 2026-09-17 zero-auth solo path: `require_writer` posts as `luke`/local when no auth surface configured |
| [`open.rs`](open.rs) | `GET /api/open` reveal-in-OS for the Brain UI — solo loopback only, path confined to indexed roots, document types only, no shell | `src/security/paths.rs` | `src/http/mod.rs` | 2026-12-25 | 3 | 2026-12-25 require `X-Kurultai-Open`, refuse HEAD, no mount with OAuth or admin token · 2026-12-25 reap the opener child · 2026-10-27 added — was reachable by any caller |
| [`proposals.rs`](proposals.rs) | O3 ontology proposal queue REST (`/api/ontology/proposals`, decide + bulk decide) — agent bearer submits, humans decide | `src/http/hey.rs` · `src/http/auth.rs` · `src/ontology` | `src/http/mod.rs` | 2026-12-25 | 7 | 2026-12-25 team keys: closed-by-default reads, `/mcp` gate, limits after the lane (#606) · 2026-12-25 proposer provenance takes the header device unless `provenance_scope` is on · 2026-12-25 listing and submit follow the seat scope |
| [`onboarding.rs`](onboarding.rs) | First-run welcome page (`/ui/welcome`), `/api/onboarding`, first-note write; `/ui/` redirects while the brain is empty | `src/mcp/brain.rs` · `welcome.html` | `src/http/mod.rs` · `src/http/ui.rs` | 2026-12-25 | 4 | 2026-12-25 hub keys refused on the first-note write (#115) · 2026-12-22 MCP enablement covers OAuth-only mounts · 2026-11-09 `/api/onboarding` adds `mcp_http_enabled` + `mcp_path` |
| [`welcome.html`](welcome.html) | Static onboarding page (note, folder import, embeddings) embedded via include_str | — | `src/http/onboarding.rs` | 2026-11-07 | 2 | 2026-11-07 Connect button -> /ui/?or_connect=start; drop GET probe · 2026-11-07 added |
| [`ontology_write.rs`](ontology_write.rs) | Human-lane ontology board writes (`POST /api/ontology/entity`, `/link`) — agents refused | `src/http/hey.rs` · `src/http/auth.rs` · `src/ontology` | `src/http/mod.rs` | 2026-12-25 | 2 | 2026-12-25 agent refusal via `is_agent_caller` · 2026-09-14 added (#316) |
| [`hub_listen.rs`](hub_listen.rs) | Pure bind × auth start-fail (HUB-3) | `src/http/auth.rs` · `src/error` | `src/http/mod.rs` · `src/main.rs` | 2026-09-15 | 2 | 2026-09-15 `resolve_listen_socket_flag` + `resolve_tailscale_ip` for `--bind` (#329) |
| [`ingest.rs`](ingest.rs) | Opt-in POST /ingest dump; `remote_ingest` flag admits secret-authenticated non-loopback callers | `src/embed` · `src/hashutil` · `src/ingest` · `src/quality` · `src/store` · `src/features` | `src/daemon/mod.rs` · `src/connectors/inbox.rs` · `src/connectors/json.rs` · `src/connectors/markdown.rs` · `src/query/hybrid.rs` | 2026-12-27 | 4 | 2026-12-27 only a trusted copy claims a hash within a batch (#607) · 2026-12-25 vectors record their model (#622) · 2026-10-03 remote_ingest flag + peer audit log |
| [`mcp.rs`](mcp.rs) | MCP HTTP/SSE transport — shared secret → read-only; seat token → full surface + stamped WriteContext | `src/mcp` · `src/write_policy` | `src/daemon/mod.rs` · `src/doctor.rs` · `src/http/mod.rs` · `src/mcp/server.rs` | 2026-12-25 | 12 | 2026-12-25 team keys: closed-by-default reads, `/mcp` gate, limits after the lane (#606) · 2026-12-25 proposals are attributed to the seat label and codename; stdio keeps the `mcp:` prefix · 2026-12-25 seat instance stamps `device_id` only with `provenance_scope` on · 2026-12-22 OAuth access tokens and 401 resource-metadata challenge · 2026-11-09 `mcp_http_enabled()` flag helper · 2026-09-30 `McpAuth` seat-token auth via `resolve_agent_by_key_hash` + `X-Kurultai-*` stamp headers (plan 2026-09-28-001 U4) · 2026-08-16 indexed (v1 seed) |
| [`mod.rs`](mod.rs) | Axum daemon: /api/*, /ui/, /auth/*, /connect, optional /mcp SSE | `src/brain` · `src/daemon` · `src/error` · `src/mcp` · `src/metrics` · `src/http/agents.rs` · `src/http/hub_listen.rs` · `src/http/device_auth.rs` · `src/http/device.rs` | `src/daemon/mod.rs` | 2026-12-29 | 36 | 2026-12-29 FailCountStore implements required `get_chunk_neighbors` · 2026-12-28 classifier test passes borrowed atoms · 2026-12-28 serve_with_ready signals after listener bind |
| [`write_guard_tests.rs`](write_guard_tests.rs) | Test-only: admin-write guard, same-origin, `read_only` refusal and `can_write` scenarios | `src/http/auth.rs` · `src/http/cf_access.rs` · `src/http/hey.rs` | `src/http/mod.rs` | 2026-12-25 | 9 | 2026-12-25 model key needs an admin · 2026-12-25 bulk decide guarded under SharedClosed (#540) · 2026-12-25 hub keys refused on activity and note writes, admin token unaffected (#115) · 2026-12-25 hub keys refused on collections routes, admin token unaffected (#115) · 2026-12-25 device approval, hub-key, revoked seat and stale bearer cases |
| [`provenance_scope_tests.rs`](provenance_scope_tests.rs) | Test-only: two-seat `provenance_scope` REST and `/mcp` cases, flag-off seat write contract | `src/http/mod.rs` · `src/store` · `src/collections` | `src/http/mod.rs` | 2026-12-25 | 5 | 2026-12-25 team keys: closed-by-default reads, `/mcp` gate, limits after the lane (#606) · 2026-12-25 relations cap under a seat scope · 2026-12-25 seat ontology promotes honour the proposal blocklist |
| [`ui.rs`](ui.rs) | Embedded ui/ static; `/ui/` serves ui-next (new surface), `brain.html` still reachable | — | `src/daemon/mod.rs` | 2026-09-30 | 2 | 2026-09-30 default route → ui-next.html · 2026-08-16 indexed (v1 seed) |
| [`openrouter.rs`](openrouter.rs) | `POST /api/openrouter/connect` + `GET /api/openrouter/callback` — hosted OpenRouter PKCE connect | `src/openrouter_connect` · `src/http/device_auth.rs` | `src/http/mod.rs` | 2026-12-25 | 4 | 2026-12-25 share key shape check · 2026-11-09 `set_key` swaps live holder, `restart_required:false` · 2026-11-07 add `POST /api/openrouter/key` (browser SDK flow hands over key; restart required) |
| [`settings.rs`](settings.rs) | `GET`/`PATCH /api/settings`, OAuth client removal, OpenRouter disconnect; admin only | `src/settings.rs` · `src/store` | `src/http/mod.rs` | 2026-12-25 | 4 | 2026-12-25 router-level admin gate; env key refuses file write · 2026-12-25 checkout scan off the async workers · 2026-12-25 shared admin gate, atomic PATCH, stricter URL redaction · 2026-12-25 added |
| [`settings_tests.rs`](settings_tests.rs) | Settings gate, secret non-disclosure, revoke and re-grant tests | `src/http/settings.rs` | — | 2026-12-25 | 4 | 2026-12-25 router gate, env key, mixed-case checkout · 2026-12-25 model-key routes under both write modes · 2026-12-25 gate, env switch and rollback cases · 2026-12-25 added |

## Recent

- 2026-12-29 — `mod.rs`: FailCountStore implements required `get_chunk_neighbors` (U6)
- 2026-12-28 — `mod.rs`: classifier test passes borrowed atoms
- 2026-12-28 — `mod.rs`: serve_with_ready signals listener readiness for lazy daemon startup
- 2026-12-28 — `mod.rs`: concurrent `/search` test keeps lazy reader connections within the cap
- 2026-12-27 — reconcile surface: per-source mode, dry run, archive commands, status (#607 U5)
- 2026-12-27 — `ingest.rs`: batch hash claimed by trusted copies only (#607)
- 2026-12-25 — `mod.rs`: status field allowlist (#606)
- 2026-12-25 — `auth.rs`, `mcp.rs`, `mod.rs`, `proposals.rs`: hub team read scoping (#606)
- 2026-12-25 — `ingest.rs`: vectors record their model (#622)
- 2026-12-25 — `mod.rs`: `/api/atoms` page capped at 1000 rows (#614)
- 2026-12-25 — `mod.rs`: pid in temp store dir names (#615)
- 2026-12-25 — `provenance_scope_tests.rs`: relations cap under a seat scope
- 2026-12-25 — `mod.rs`: relations scope before the cap
- 2026-12-25 — `device.rs`: `auto-classify` reserved
- 2026-12-25 — `agents.rs`: classifier codename is reserved
- 2026-12-25 — ontology auto-classification at index time (agent-lane proposals), no entities from code, one instance per document
- 2026-12-25 — `settings.rs`: checkout scan off the async workers; `settings_tests.rs`: model-key routes under both write modes
- 2026-12-25 — with `provenance_scope` on, by-id reads and writes, neighbor text, ontology listings, collection rows and activity follow the seat scope
- 2026-12-25 — with `provenance_scope` off, seat writes keep the header device and stored codename
- 2026-12-25 — `openrouter.rs`: share key shape check
- 2026-12-25 — bulk decide: unconstrained requests 400, ids capped, `truncated` flag; list filters before limit (#540)
- 2026-12-25 — `agents.rs`: list returns seats; `auth.rs`: settings write routes, self-gated; cross-origin check; `mod.rs`: mount settings; uptime, api_url, source stats; `settings.rs` added; `settings_tests.rs` added
- 2026-12-25 — `cf_access.rs`: test helper temp dirs no longer collide
- 2026-12-25 — hub keys are refused on `/api/activity`, `/api/remember` and the first-note write (#115)
- 2026-12-25 — `collections.rs`: hub keys are refused on collections routes (#115)
- 2026-12-25 — `repos.rs`: `/api/repos*` returns 403 for issued hub keys (#115)
- 2026-12-25 — #115: `auth.rs` `hub_role_guard`; recall/cite/touch/promote scoped to the caller's lane; `/api/graph`, `/api/db/*` return 403 for issued keys; `/api/hub/activity` admin-only and per-team
- 2026-12-25 — device approval is admin-only; agent-token access unchanged
- 2026-12-25 — `/api/remember` guarded under SharedClosed: admin or agent key (quarantined), `agent_id` bound to the key, unknown bearer 401
- 2026-12-25 — `mod.rs`: `X-Kurultai-Degraded` header on search and recall
- 2026-12-25 — `/api/open`: custom header required, HEAD refused, not mounted with OAuth or admin token
- 2026-12-25 — `open.rs`: `/api/open` locked down (loopback peer + host, no proxy/cross-site, confined to indexed roots, openable extensions only); mounted only for solo loopback daemons, `ServeOptions.open_roots` from watch roots
- 2026-12-25 — admin token is compared literally everywhere; `/api/status` adds `can_post`; team-scoped atom list; stricter Access JWT claims
- 2026-12-25 — `repos.rs`: repo index API; `mod.rs`: `/api/db/atoms` adds `total`, `sources`, `source` filter and memory tier
- 2026-12-25 — `atoms.rs`: full-atom read route; `/api/status` adds `synthesizer`
- 2026-12-25 — `auth.rs`: a verified Cloudflare Access admin passes the write guard (same-origin required); refusals return `read_only` JSON (`hey.rs` too); `/api/status` adds `can_write`
- 2026-12-22 — MCP OAuth server (`feat/mcp-oauth`): per-approver seats, stable grace refresh, DCR cap eviction, Cursor callback
- 2026-12-22 — `collections.rs`: collection schema CRUD + row upsert/query/delete routes; `auth.rs` write guard; `mod.rs` mount
- 2026-12-13 — `agents.rs` + `mod.rs`: in-UI agent seat token mint/revoke routes and `/api/status` auth/instance metadata
- 2026-12-03 — `proposals.rs`: bulk human decide endpoint + proposal list filters; `auth.rs` guards `decide-bulk` under SharedClosed
- 2026-11-09 — `mod.rs`: serve marks MCP mounted for onboarding flag
- 2026-11-09 — `mcp.rs`: `mcp_http_enabled()` for the Connect-an-agent panel
- 2026-11-09 — `onboarding.rs`: `mcp_http_enabled`/`mcp_path` flags (never the secret)
- 2026-11-09 — `openrouter.rs`: key save swaps the live holder, no restart (live OpenRouter key reload)
- 2026-11-07 — onboarding.rs + welcome.html; `/ui/` route moved from ui.rs
- 2026-09-30 — `mcp.rs`: `/mcp` accepts registered agent seat tokens (full write surface, `X-Kurultai-{agent,chat}` stamps → WriteContext) alongside shared-secret read-only — the broker relay's upstream auth path
- 2026-09-23 — `mod.rs`: `/api/graph` serves prepared per-request-shape snapshots — `graph_cache` keyed by (tier, limit, quarantine, source filters), validated against `Store::atom_epoch`, nodes array spliced byte-for-byte into the response; `graph_epoch` field added (#324)
- 2026-09-20 — `POST /api/metrics/client` (mod.rs): Brain UI perf samples (nav/tier-load/fps/long-tasks/heap) validated into the client metric family; numbers + enum labels only (#102)
- 2026-09-19 — `hey.rs` `resolve_thread_id` prefers `get_thread(id)` — fixes messages routing to the wrong thread when a thread is named with another thread's UUID
- 2026-09-16 — `device.rs`: `kurultai connect` device-authorization endpoints + `/connect` approval page; `auth.rs` exempts those paths + 401 `run kurultai connect` hint; `device_auth.rs` `create_device_flow` gains `instance_id`
- 2026-09-15 — `hub_listen.rs`: `--bind` flag path + tailnet IP resolution (#329)
- 2026-09-15 — `ontology_write.rs` DELETE routes (`entity/{id}`, `link/{id}`); `auth.rs` write guard gains DELETE + prefix predicate for ontology write paths (#320)
- 2026-09-14 — `ontology_write.rs`: human-lane `POST /api/ontology/entity` + `/link` for the board (agents 403 — propose-only lane); both join SharedClosed WRITE_ROUTES (#316)
- 2026-09-11 — `proposals.rs`: `/api/ontology/proposals` list+submit (agent bearer) and `/{id}/decide` (human-only; agent keys 403); decide path joins SharedClosed write guard (#118)
- 2026-09-08 — `GET /api/db/{table}` (atoms|links) read-only browse, whitelisted sort/filter, 500-row cap
- 2026-09-06 — add `cf_access.rs`: verified Cloudflare Access JWT satisfies hub auth (`KURULTAI_CF_ACCESS_TEAM` + `KURULTAI_CF_ACCESS_AUDS`); `HubGate.cf_access`; bearer flow extracted to `authorize_bearer`
- 2026-09-06 — add `device_auth.rs` device-code login endpoints; `auth.rs` exempt `/auth/*`; `mod.rs` merge auth routes
- 2026-09-04 — add `hey.rs` message board REST; `mod.rs` HubGate agent_store fixture
- 2026-08-31 — review fixes: validate promote reason, auth returns 500 on DB errors
- 2026-08-29 — secure unprefixed query aliases (/search, /ask, etc.) under `HubAuth::ApiKey`
- 2026-08-29 — HUB-3 `hub_listen.rs` bind policy; `serve_with` start-fail before listen
