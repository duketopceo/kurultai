---
title: "feat: OAuth sign-in for MCP agents (no manual token minting) - Plan"
date: 2026-12-22
type: feat
artifact_contract: ce-unified-plan/v1
artifact_readiness: implementation-ready
product_contract_source: ce-plan-bootstrap
execution: code
depth: deep
authority: "Luke directive 2026-12-22: 'instead of manual minted tokens i want frictionless nearly oauth with agents for the mcp, not manual mint and save'"
status: active
---

# feat: OAuth sign-in for MCP agents (no manual token minting)

## Goal Capsule

- **Objective:** An agent connects to the kurultai MCP server when the user adds the MCP URL and approves the agent once in a browser. Nobody mints, copies or saves a token.
- **Means:** Kurultai becomes an OAuth 2.1 authorization server for its own MCP endpoint, as the MCP authorization spec (revision 2026-07-28) describes. It reuses agent seats as the identity behind every OAuth grant.
- **Stop when:** Claude Code and one other MCP client (Cursor or Claude.ai) connect to `api-knowledge.shippedit.dev/mcp` with only the URL and one browser approval. Existing seat tokens, the device flow, the shared secret and stdio still work.
- **Out of scope:** user SSO for the Brain UI (#81, #101), RBAC (#115) and hub multi-tenant OAuth. See Scope Boundaries.

## Product Contract

### Summary

Today an agent gets MCP access through one of these paths:
- The human runs `kurultai login`, or mints a token in the Brain UI.
- The human then pastes `Authorization: Bearer <64 hex>` into the agent's MCP config.

After this work, the human adds `https://api-knowledge.shippedit.dev/mcp` to the agent. Then:
1. The agent gets a 401 and discovers the authorization server.
2. It opens the browser to a consent page behind Cloudflare Access.
3. The human clicks Approve.
4. The agent receives tokens and refreshes them silently for as long as it is used.

### Problem Frame

Manual minting has these problems:
- It needs a separate step and a copy-paste of a secret.
- Credentials never expire, so a leaked token works until someone revokes it by hand.
- Every new agent or machine repeats the steps.

Current MCP clients already implement the spec's OAuth flow. They only need the server to offer it.

### Requirements

**Discovery**
- R1. When OAuth is configured, an unauthenticated or invalid-token request to `/mcp` or `/mcp/sse` returns 401 with `WWW-Authenticate: Bearer resource_metadata="<protected-resource metadata URL>"`. When OAuth is not configured, the bare 401 is unchanged.
- R2. The server publishes RFC 9728 protected-resource metadata, both at the root well-known path and at the MCP-path-suffixed well-known path.
- R3. The authorization server publishes RFC 8414 metadata. It includes the PKCE method, `client_id_metadata_document_supported: true` and a `registration_endpoint`.

**Client registration**
- R4. The server accepts Client ID Metadata Document (CIMD) client IDs. It fetches the HTTPS document safely, validates it and caches it.
- R5. The server accepts RFC 7591 Dynamic Client Registration (DCR) for clients without CIMD. The spec deprecates DCR, but shipped clients still use it. Registration is bounded in size, count and rate.

**Consent**
- R6. The consent page shows these fields:
  - The client name, labelled **verified** (CIMD, with its `client_id` origin) or **unverified, self-registered** (DCR).
  - The full redirect URI. A localhost-only client gets a warning, and a non-loopback DCR client gets a stronger one.
  - The agent codename. If the codename already belongs to an agent, or the seat was revoked, the page says so.
  - That the agent will get read and write access.
- R7. Only an approved human can approve. An approved human is either a verified Cloudflare Access JWT whose email passes `KURULTAI_ADMIN_EMAILS` when that list is set, or a non-proxied loopback caller in local mode. Bearer tokens, hub API keys and a header that merely claims an email are never enough.
- R8. A missing or invalid identity gets a plain error page with no redirect. Deny redirects with `access_denied` and the original `state`. Neither issues a token.

**Tokens**
- R9. Authorization requires PKCE S256, an exact registered `redirect_uri` (loopback port excepted per RFC 8252, `https` required otherwise), and a `resource` equal to the canonical resource URI (KTD9). Codes and refresh tokens are bound to their `client_id`, which the token endpoint checks.
- R10. Tokens are opaque. The access token lasts 24 hours. The refresh token rotates on every use and expires after 90 days without use.
- R11. A reused refresh token revokes its whole token family. The exception is a replay of the just-superseded token within 10 seconds of its rotation: that returns the same successor pair, derived with a per-process HMAC key because only hashes are stored. This covers parallel refreshes and a lost response.
- R12. Only SHA-256 hashes of codes and tokens are stored. Authorization codes are single-use and expire after 60 seconds. Token responses carry `Cache-Control: no-store`. Codes and tokens never appear in logs.

**Resource server**
- R13. `/mcp` accepts an OAuth access token only when all of these hold: it is unexpired, its family and its seat are unrevoked, and it was issued for the canonical resource. The token maps to its agent seat, so writes carry the seat codename exactly as seat tokens do today.
- R14. The shared secret (read-only surface), legacy seat tokens, the device flows and stdio keep working unchanged.

**Lifecycle**
- R15. Each approved client is an agent seat. Seats are listed and revocable through the existing CLI, API and Brain UI. Revoking a seat, or a whole codename, kills its OAuth tokens at once.
- R16. The agent-connection docs lead with "add the URL"; manual minting is the fallback.

### Key Decisions (product)

- **Consent identity is Cloudflare Access.** This is session-settled (Luke, 2026-12-22). No new login provider is needed. When `KURULTAI_ADMIN_EMAILS` is set, it narrows who may approve, matching the existing seat-mint path.
- **Lifetimes are 24h access, 90 days idle refresh, rotating.** This is session-settled (Luke, 2026-12-22). An agent in regular use never shows the browser again. An agent idle for 90 days re-approves once.
- **Registration uses CIMD with DCR as fallback.** This is session-settled (Luke, 2026-12-22). Registration needs no credential, because consent still requires an approved human. It is still bounded against storage abuse (U3).

### Acceptance Examples

- AE1. *First connect.* `claude mcp add --transport http kurultai https://api-knowledge.shippedit.dev/mcp`, then any tool call. The browser opens on `knowledge.shippedit.dev`, passes the Access login, and shows the consent page naming the client and `localhost` with a warning. After Approve, the tool call succeeds, and `kurultai agent list` shows a new seat.
- AE2. *Silent refresh.* After 24 hours the next call gets a 401. The client refreshes and the call succeeds with no browser.
  - Two parallel refreshes both succeed.
  - The old refresh token used after the 10-second grace window revokes the family.
- AE3. *Revoke.* Either `kurultai agent revoke <codename> --instance <id>` or `kurultai agent revoke <codename>` makes the next `/mcp` call fail with 401 and a `WWW-Authenticate` challenge.
- AE4. *Legacy.* An existing seat token and the shared secret work exactly as before.
- AE5. *Attacker.* Each of these gets the plain error page and never reaches Approve:
  - an `/oauth/authorize` request with no valid Access JWT;
  - one with only a header-supplied `cf-access-user-email`;
  - one from an Access user outside `KURULTAI_ADMIN_EMAILS`.
- AE6. *Impersonation.* A DCR client named "Claude Code" with a non-loopback redirect shows as unverified with the stronger warning. A codename of `luke` is rejected.

## Planning Contract

### Key Technical Decisions

- KTD1. **Split hosts: the issuer is on the API host, the consent page on the human host.**
  - `api-knowledge.*` bypasses Access, so the metadata, `/oauth/register` and `/oauth/token` endpoints there are reachable by clients.
  - `authorization_endpoint` points at `knowledge.*/oauth/authorize`, so the browser passes Access before kurultai sees it. RFC 8414 does not require the authorization endpoint to share the issuer's host.
  - `/oauth/authorize` refuses requests on the API host: it checks that the request host is the configured human host.
  - Both hosts are the same container and store, so no state crosses processes.
  - U0 proves clients accept this before anything else is built. *Fallback, if a target client rejects it:* add Access bypass rules for `/.well-known/*`, `/oauth/register` and `/oauth/token` on `knowledge.*`, and use one host.
- KTD2. **Tokens are opaque, hashed and seat-bound.** This is session-settled (Luke chose opaque after the trade-off: instant revocation, no signing-key management, one hashed lookup per call on a single-node server).
- KTD3. **An OAuth grant is an agent seat.**
  - Approve calls the existing `issue_agent_seat_token` path. The codename defaults to a slug of `client_name`, and the human can edit it. `instance_id` is a short hash of `client_id` plus the approver identity, so each approver gets their own seat per client (decided in code review 2026-12-22). The returned seat key is discarded, because the OAuth tokens replace it.
  - The codename passes the same `validate_codename` rules as `src/http/agents.rs`, including `RESERVED_CODENAMES`.
  - If the default slug already names an agent, the default becomes `<slug>-<n>`. Joining an existing agent needs the human to type its codename, and the page then names that agent.
  - `issue_agent_seat_token` upserts: it rotates the seat key and clears the seat's `revoked_at`. Re-approving a revoked client is a deliberate human re-grant, and the consent page says so. Previously revoked token families stay revoked.
- KTD4. **Storage.**
  - New tables: `oauth_clients`, `oauth_codes` and `oauth_tokens`. Token rows carry `client_id`, `family_id`, `seat_id`, `resource`, `access_hash`, `refresh_hash`, `prev_refresh_hash`, `rotated_at`, `access_expires_at`, `refresh_last_used_at` and `revoked_at`.
  - Revocation sets `revoked_at` on every `oauth_tokens` row of the affected seats. That covers both `revoke_agent` branches (one seat, or the whole codename), in the same transaction as the seat update. No families table is needed.
  - This is schema version 21. The typed-collections PR (#576) owns v20 and must merge first, because migrations run as `if current < N` blocks and a database at 21 would skip a later v20.
  - Postgres returns the trait's default "not implemented for this store" error, following `create_device_flow` in `src/store/mod.rs`. The deployed instances use SQLite.
- KTD5. **The CIMD fetch is guarded.**
  - Only `https` URLs with a path are fetched.
  - Every resolved address must be globally routable. That excludes private, loopback, link-local, CGNAT (100.64/10, the Tailscale range), IPv6 ULA, multicast and IPv4-mapped forms.
  - The connection goes to the address that passed the check, using `reqwest`'s resolve override with the original hostname for TLS SNI. A second DNS lookup cannot swap the target (DNS rebinding).
  - No redirects, a 64 KB cap and a 5 s timeout.
  - The cache follows HTTP cache headers, with a floor of 5 minutes and a ceiling of 24 hours, and at most 500 entries.
  - The fetch runs only after the approver check in `/oauth/authorize`, so anonymous callers cannot trigger it.
- KTD6. **The public URLs come from config, not request headers.**
  - OAuth is on when `KURULTAI_OAUTH_ISSUER` (for example `https://api-knowledge.shippedit.dev`) and `KURULTAI_PUBLIC_URL` (the human host, already used by `src/http/openrouter.rs`) are both set.
  - Setting only one is a startup error that names the missing variable.
  - Local mode is `KURULTAI_OAUTH_LOCAL=1`: both URLs are the loopback listener.
  - Deriving the issuer from a `Host` header would let a caller forge metadata.
- KTD7. **`/mcp` mounts when OAuth or the shared secret is configured.**
  - `McpHttpState.secret` becomes optional. With no secret, the shared-secret arm never matches; `extract_bearer` already rejects empty tokens, and a regression test pins that.
  - `resolve_mcp_http_secret` and `mark_mounted` change with it.
- KTD8. **Consent uses one shared approver helper.**
  - Extract the Access-or-loopback gate from `device::approver_identity` in `src/http/device.rs`, plus the `KURULTAI_ADMIN_EMAILS` check from `require_human_approver` in `src/http/agents.rs`, into `src/http/approver.rs`.
  - Consent uses only that helper: the bearer, admin-token and hub-API-key arms do not apply in a browser.
  - The existing `agents.rs` and `device.rs` callers move to the helper without behaviour change.
- KTD9. **There is one canonical resource URI:** `KURULTAI_OAUTH_ISSUER` + `/mcp`. A trailing slash is normalised before comparison. `/mcp/sse` shares the same audience. Requests that name the human host's `/mcp` get `invalid_target`.
- KTD10. **Routing.** The `/.well-known/oauth-*` and `/oauth/*` routes are mounted inside `router(state)`, so they get `AppState` (which holds the Access verifier). They are added to the `path_requires_hub_auth` allowlist in `src/http/auth.rs`, as `/auth/` and `/connect` already are. Without that, `HubAuth::ApiKey` would 401 them.

### High-Level Technical Design

```mermaid
sequenceDiagram
    participant C as MCP client
    participant API as api-knowledge (issuer + /mcp)
    participant H as knowledge (Access) /oauth/authorize
    participant U as Human
    C->>API: POST /mcp (no token)
    API-->>C: 401 WWW-Authenticate resource_metadata
    C->>API: GET /.well-known/oauth-protected-resource[/mcp]
    C->>API: GET /.well-known/oauth-authorization-server
    C->>API: (DCR only) POST /oauth/register
    C->>U: open browser to H/oauth/authorize?client_id&code_challenge&resource&state
    U->>H: Cloudflare Access login
    H->>H: approver check, then resolve client (guarded CIMD fetch or DCR row)
    H-->>U: consent page (verified/unverified, redirect URI, codename)
    U->>H: Approve
    H->>H: issue seat, store hashed code (60s, client-bound)
    H-->>C: redirect_uri?code&state
    C->>API: POST /oauth/token (code + code_verifier + client_id + resource)
    API-->>C: access (24h) + refresh (rotating), no-store
    C->>API: POST /mcp Bearer access
    API->>API: hash lookup -> family + seat unrevoked -> codename
```

This diagram shows the intended flow. It does not dictate how the code is split.

### Implementation Units

- U0. **Split-host spike** (KTD1)
  - On staging, serve U1's metadata and a stub `/oauth/authorize` on the human host that shows "spike OK" and redirects with a dummy code.
  - Run Claude Code and one other client through discovery and the browser redirect. Record whether each accepts the split host and which registration path it uses.
  - Choose split-host or the KTD1 fallback before starting U4. This is throwaway code, so it gets no PR.
- U1. **Discovery and the 401 challenge** (R1, R2, R3, R14, KTD6, KTD7, KTD10)
  - Files:
    - new `src/http/oauth/mod.rs` and `src/http/oauth/metadata.rs`
    - `src/http/mcp.rs`: the challenge on every 401 when OAuth is on
    - `src/http/mod.rs`: mounting and the optional secret
    - `src/http/auth.rs`: the hub-auth allowlist
    - `src/config/`: the settings and the partial-config startup error
  - Tests, in new `tests/acceptance_mcp_oauth.rs`, following `tests/acceptance_mcp.rs` and `tests/acceptance_http.rs`:
    - A 401 from `/mcp` and `/mcp/sse` carries `resource_metadata` equal to the configured protected-resource metadata URL.
    - Both well-known paths return the same document.
    - AS metadata lists `S256` only and has `client_id_metadata_document_supported: true` plus `registration_endpoint`.
    - With no OAuth config, `/mcp` and its bare 401 behave exactly as today.
    - A forged `Host` header does not change the metadata.
    - A partial config fails at startup.
    - With `HubAuth::ApiKey`, an unauthenticated `POST /oauth/token` reaches its handler.
    - An OAuth-only mount rejects an empty bearer.
- U2. **Storage** (R12, R15, KTD4)
  - Files: `src/store/migrations.rs` (v21), `src/store/mod.rs` (trait plus SQLite), `src/store/postgres.rs` (falls back to the trait defaults).
  - The store is the only place that hashes and compares tokens. It also prunes expired codes, and families idle past 90 days, on token-endpoint writes.
  - Tests:
    - Codes are single-use, expire and are client-bound.
    - Rotation returns new hashes.
    - Replay within 10 s returns the same successor pair.
    - Replay after 10 s revokes the family.
    - Both `revoke_agent` branches revoke the seat's families.
    - No plaintext token appears in any column.
- U3. **Client registration** (R4, R5, KTD5)
  - Files: `src/http/oauth/clients.rs` (DCR endpoint and CIMD resolver).
  - DCR rules:
    - `none` auth only (public clients).
    - A 16 KB body cap and at most 5 `redirect_uris` of up to 512 characters each.
    - `client_name` up to 100 characters.
    - Non-loopback redirects must be `https`.
    - A per-IP rate limit, using the existing rate-limit pattern.
    - At most 1,000 stored DCR clients. A client that never reaches an approved consent within 24 hours is pruned.
  - Tests:
    - A CIMD document whose `client_id` mismatches its URL is rejected.
    - A missing `redirect_uris` is rejected.
    - `http` URLs, redirects and every blocked address class are refused.
    - A resolver that answers public-then-private still connects only to the checked address.
    - Oversized and slow documents are refused.
    - A cached document is reused within its TTL.
    - DCR rejects confidential auth, oversized fields and non-https remote redirects.
    - The client cap holds.
  - Use a local test server and an injected resolver for the fetches, never the network.
- U4. **Authorize and consent** (R6, R7, R8, R9, KTD1, KTD3, KTD8)
  - Files:
    - `src/http/oauth/authorize.rs`
    - new `src/http/approver.rs`
    - a small server-rendered consent page, matching the style of `src/http/welcome.html`
  - The consent form carries a CSRF token bound to the approver identity and the request parameters. Consent responses set `Content-Security-Policy: frame-ancestors 'none'`, `X-Frame-Options: DENY` and `Cache-Control: no-store`.
  - Tests:
    - Each AE5 case gets the plain error page.
    - The API host is refused.
    - Deny redirects with `access_denied` and the original `state`.
    - A redirect URI outside the client's list gets an error page.
    - A missing or non-S256 PKCE gets a refusal.
    - A wrong `resource` gets `invalid_target`.
    - Approve creates one seat and redirects with a code.
    - A colliding slug defaults to `<slug>-2`.
    - `luke` is rejected.
    - Re-approve after revoke shows the re-grant notice and issues a fresh family.
    - A localhost client shows the warning; an unverified non-loopback client shows the stronger warning.
    - The framing headers are present.
- U5. **Token endpoint** (R9, R10, R11, R12)
  - Files: `src/http/oauth/token.rs`.
  - Grants: `authorization_code` and `refresh_token`. Errors follow RFC 6749 §5.2 as JSON. Responses carry `Cache-Control: no-store` and `Pragma: no-cache`.
  - Tests:
    - A wrong `code_verifier`, a reused or expired code, a mismatched `redirect_uri`, `client_id` or `resource` each give `invalid_grant`.
    - Refresh returns a new pair.
    - Two concurrent refreshes with one token both succeed.
    - Late reuse revokes the family (AE2).
    - A refresh token idle past 90 days fails.
    - The response headers are present.
- U6. **Bearer validation on `/mcp`** (R13, R14)
  - Files: `src/http/mcp.rs`, where `authorize()` gains an OAuth arm ahead of the legacy seat lookup.
  - Checks: unexpired, family and seat unrevoked, resource equals KTD9's URI. The result maps to `McpAuth::Seat(codename)`.
  - Tests:
    - An OAuth token reaches the full surface and stamps writes with the seat codename.
    - Expired, family-revoked, seat-revoked and wrong-resource tokens get 401 with the challenge.
    - Legacy seat tokens and the shared secret still pass (AE4).
- U6b. **`GET /mcp` discovery probe** (R13)
  - Files: `src/http/mcp.rs`.
  - Why: Streamable HTTP clients such as rmcp probe `GET /mcp` first. A 405 there hides the sign-in challenge.
  - Behaviour:
    - With no bearer or a rejected bearer, return the same 401 and `WWW-Authenticate` challenge as POST.
    - With a valid bearer, return 405 with `Allow: POST`, which means no server-to-client stream is offered.
  - Tests:
    - An anonymous GET gets 401 with `resource_metadata`.
    - A bad bearer gets 401 with `error="invalid_token"`.
    - A valid seat token gets 405 with `Allow: POST`.
- U7. **Lifecycle surfaces** (R15)
  - Files:
    - `src/main.rs`: `agent list` shows the OAuth client name, verified or unverified, last refresh and expiry.
    - `website/src/next/AgentConnectModal.tsx`: "Connect with URL" is the first tab, and mint becomes "Advanced".
  - Tests: CLI list output for an OAuth seat, and both revoke forms covering AE3.
- U8. **Docs, deploy and end-to-end smoke** (R16)
  - Files:
    - `docs/AGENT_CONNECTION_PROMPT.md`
    - `docs/deploy.md`: the new environment variables per instance
    - `INSTALL_GUIDE.md`
    - `CHANGELOG.md`
  - Verification: a manual smoke of AE1, AE3 and AE6 against staging with Claude Code and one other client. AE2's 24-hour path is proven by U5's tests with an injected clock; the smoke only checks one refresh by forcing expiry with a short staging lifetime.

**Sequence:** U0 → U1 → U2 → U3 → U4 → U5 → U6 → U7 → U8. U3 and U5 can run in parallel once U2 lands, because U5's tests seed code rows through the store.

**Delivery:** ship U1–U6 as one PR, because a partial authorization server is not usable. U7 and U8 can follow as a second PR.

### Scope Boundaries

- **Out:** OAuth for Brain UI humans, GitHub or Anthropic login (#79, #81, #101), per-token scopes or RBAC (#115), the hub/Postgres store, signed JWT access tokens, `private_key_jwt` client authentication, RFC 7009 revocation and RFC 7662 introspection endpoints, and an absolute lifetime cap on a token family.
- **Recommended follow-up (not in this plan):** move `/auth/device` approval in `src/http/device_auth.rs` onto KTD8's helper. Today it trusts the presence of a `cf-access-user-email` header. That is safe only while Cloudflare strips client-supplied copies of that header.

### Risks & Dependencies

- **Clients may handle the split host differently.** U0 settles this before U4.
- **The CIMD fetch is an SSRF surface.** KTD5 guards it with address pinning, and U3 tests it with a rebinding resolver.
- **Consent phishing through DCR.** An attacker can register a lookalike client and send the operator a link. The unverified label, the full redirect URI and the stronger warning (R6) are the defence. The human still decides.
- **Long-lived refresh tokens.** A refresh token that leaks before rotation is the main risk. Reuse detection (R11) and seat revocation limit the damage. With no absolute family cap, an actively rotated stolen token lives until revocation. That follows from the settled lifetimes.
- **Ordering with #576.** #576 owns v20 and this plan v21, so #576 merges first.
- **Shared container, two hosts.** Both hosts must point at the same container. That is already true in `docs/deploy.md`.

### System-Wide Impact

- `/mcp` and `/mcp/sse` gain a `WWW-Authenticate` header on 401 when OAuth is on, and a new auth arm. Success paths for existing credentials are unchanged.
- The new public routes are `/.well-known/oauth-*`, `/oauth/register` and `/oauth/token`. `/oauth/authorize` serves only the human host.
- The approver logic in `src/http/agents.rs` and `src/http/device.rs` moves into one helper, with no behaviour change for existing callers.
- The store schema gains three tables. The migration is additive.

## Verification Contract

- `cargo fmt --all --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test --locked`. The new `tests/acceptance_mcp_oauth.rs` uses a real SQLite store and an in-process router, following `tests/acceptance_mcp.rs`. Time-dependent cases use an injected clock.
- The U0 spike result is recorded in the PR description.
- The manual U8 smoke runs before the docs switch to URL-first.

## Definition of Done

- U0 is recorded and U1–U6 are merged with all new tests green. Existing MCP, device and agent tests are unchanged and green.
- AE1–AE6 are demonstrated: AE1, AE3 and AE6 by manual smoke on staging, and every AE by automated tests.
- The deploy doc lists the new environment variables, and both instances are configured.
- The docs lead with the URL-only connection.

## Sources / Research

- MCP specification 2026-07-28, Authorization:
  - discovery (RFC 9728 header and well-known order);
  - client registration priority (pre-registered > CIMD > DCR; DCR deprecated in this revision);
  - CIMD server requirements and SSRF guidance;
  - localhost redirect warnings;
  - RFC 8707 audience validation;
  - refresh rotation, required for public clients.
- Code survey of `origin/main` a25ffd8:
  - `src/http/mcp.rs`: `authorize()`, bare 401
  - `src/http/mod.rs`: `/mcp` mount gated on the shared secret
  - `src/http/auth.rs`: `path_requires_hub_auth`
  - `src/http/cf_access.rs`: JWT verifier
  - `src/http/agents.rs`: `require_human_approver`, `validate_codename`
  - `src/http/device.rs`: `approver_identity`, `RESERVED_CODENAMES`
  - `src/http/device_auth.rs`: header-only approval
  - `src/store/mod.rs`: `issue_agent_seat_token` upsert, `revoke_agent`
  - `src/store/migrations.rs`: schema v19, `agent_seats`
  - `docs/deploy.md`: `api-*` hosts bypass Access
- Document review 2026-12-22 (coherence, feasibility, security-lens and adversarial reviewers): findings folded into R1, R5–R9, R11–R13, R15, AE2–AE3, AE5–AE6 and KTD1, KTD3–KTD10, plus U0 and U1–U5.
- Prior deferrals: `docs/plans/2026-07-30-002` (MCP HTTP/SSE) and `docs/plans/2026-08-12-003` (hub) both deferred OAuth.
