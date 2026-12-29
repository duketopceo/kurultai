---
title: Make every non-brain UI page work - Plan
type: fix
date: 2026-12-24
artifact_contract: ce-unified-plan/v1
artifact_readiness: implementation-ready
product_contract_source: ce-plan-bootstrap
execution: code
---

# Make every non-brain UI page work - Plan

## Goal Capsule

- **Objective:** an owner signed in through Cloudflare Access can use Repos, Ontology, Store, Inspect, Hey, Pulse, Ask, Settings, the menu and the agent list on real data, and every page says plainly when it is loading, failed, empty, or running without an LLM.
- **Means:** fix the confirmed audit defects in place on the current look, add the few read APIs the pages lack, and let a verified admin sign-in pass the write guard (KTD1).
- **Authority:** Product Contract Requirements win on behavior; KTDs win on mechanism; units override neither.
- **Execution profile:** one PR, PR1 of a 4-PR sequence. Rust daemon plus `website/` UI, with the embedded `ui/` bundle rebuilt.
- **Stop conditions:** stop and report if the admin-write change needs to weaken agent-bearer containment, or if a fix requires the full Settings page, connect-by-URL, ontology auto-classification, or a visual redesign (all later PRs).
- **Tail ownership:** the orchestrator merges after owner approval and redeploys server-001.

---

## Product Contract

### Summary

Fix every confirmed defect on the pages outside the brain canvas so each one works on production data, except the items listed under Deferred to Follow-Up Work. Add read endpoints for full atoms, repo trees, Store totals and the active synthesizer. Let a verified Cloudflare Access admin use write routes. Drop stale repo checkouts from indexing.

### Problem Frame

The owner reports that Repos is empty, Ontology lists raw chunk paths, and the other pages feel like afterthoughts. Two audits on 2026-12-24 (`/tmp/kt-audit-a/findings.md`, `/tmp/kt-audit-b/findings.md`, summarized under Sources) confirmed about 40 defects. Most are wiring bugs: the UI reads the wrong response shape, swallows errors into empty states, or never mounts a finished component. In production every guarded browser write also fails (OpenRouter key, proposal decide), because the write guard accepts only the admin token and a Cloudflare sign-in cannot supply it. Hey sits outside that guard and already admits Cloudflare admins through `require_writer` in `src/http/hey.rs`; its failures are UI wiring, and its refusals return a bare 401.

### Key Decisions

- **Ship as PR1 of a 4-PR fix-first sequence.** (session-settled: user-directed — chosen over design-first and one big PR: working pages land first and reviews stay small.) Governs R1–R27.
- **A verified Cloudflare Access sign-in whose email is in the instance admin list may use write routes.** (session-settled: user-approved — chosen over letting any Cloudflare user write, and over token-only: no browser token handling, viewers stay read-only.) Governs R1, R2. Conflict call-out: `/api/remember` is outside the write guard today, so any verified Cloudflare user can already add quarantined memories. Gating it would break agent-bearer writes over HTTP, so this PR leaves it unchanged and files a follow-up.
- **Keep `/api/promote` CLI-only.** The promote path refuses the `http` actor under shared write by design. The UI labels promote as CLI-only rather than offering a button that always fails. Governs R2.

### Requirements

**Access**

- R1. A request carrying a valid Cloudflare Access identity whose email is in `KURULTAI_ADMIN_EMAILS` passes the write guard on every write route, provided the request is same-origin.
- R2. Readers, agents, and requests without a verified admin identity keep today's write behavior; agent bearers stay refused on human-only writes. Promote stays CLI-only, and the Ontology view labels it so.

**Inspect and Ask**

- R3. Selecting any node, search result, or "new" item loads the full atom (content, source, tier, tags, trust lane) from the server, with loading and error states.
- R4. Ask and Inspect "explain" show the real answer with clickable citations, gaps, and confidence; no citation is invented from the selected node.
- R5. Ask and Inspect show which synthesizer produced the answer; when it is extractive the UI says no LLM is configured and points to Connect OpenRouter.

**Pulse**

- R6. Pulse shows real activity events from the daemon, polls incrementally, and recovers when the daemon restarts.
- R7. Pulse counts (trusted, quarantine, hot/warm/cold, total) come from server status, not from the loaded graph slice.
- R8. The Live indicator ticks on one stable timer and shows an error state when status fails.

**Hey**

- R9. "+ New" creates a thread and opens it; failures show an error.
- R10. Messages read oldest-first above the composer; reactions render on their target message.
- R11. Threads, messages, and presence refresh on an interval while the panel is open, without flashing a loading state.
- R12. "+ Task" takes typed task text; presence shows its real age and goes stale after a threshold.
- R13. Write controls (Hey compose, new, task, edit, delete; ontology decide; Connect OpenRouter) show only when `/api/status` reports `can_write` for this viewer, otherwise a read-only note; Hey draft, selected thread, and the Ask question and answer survive panel tab switches.

**Repos**

- R14. Repos lists every indexed repository as owner/repo with file counts, parsed from the `<root>/<owner>/<repo>` layout.
- R15. A legible repo view makes every file reachable; selecting a file shows its chunks and opens them in Inspect.
- R16. Repos shows distinct loading, error, and "no repos indexed" states and the last index time.
- R17. A configured repo allowlist excludes checkouts outside it from indexing; with no allowlist, indexing behaves as today. The sync script writes the allowlist only from an explicit repo list file, never from its single-repo fallback.

**Store**

- R18. Store opens inside `/ui/` as a fourth top-bar view (also in the command palette) with search, source and lane filters, sort, paging with an accurate total, and row detail with full content and quarantine reason.
- R19. Store rows show the real memory tier (hot/warm/cold) and corpus tier separately.

**Ontology**

- R20. Ontology copy states what fills the class tree and the proposals queue; it does not claim indexing creates proposals.
- R21. Selecting an atom-backed instance opens its atom in Inspect; instances with no backing atom (for example `ent:` Person slugs) render as plain labels marked "no source document"; proposals and classes reload when the view opens.

**Settings, menu, agents**

- R22. The Settings token form stores the entered token and re-authenticates; the dialog does not steal focus on re-render and has a close button.
- R23. The Settings presence list is labelled as Hey presence, not agent seats.
- R24. Menu actions surface success and failure as visible toasts; the menu closes on outside click.
- R25. The agent list hides fully revoked agents, never offers revoke on the reserved human codename, and shows seat and OAuth grant counts with last refresh.
- R26. The agent modal reports MCP as enabled when either the shared secret or OAuth is on, and shows load failures instead of "No agents registered yet".
- R27. Every page distinguishes loading, error, empty, and no-LLM states; no fetch failure renders as empty data.

### Scope Boundaries

- Brain canvas behavior and visuals are untouched.
- The current tokens and fonts stay; no visual redesign.

#### Deferred to Follow-Up Work

- Full Settings page, `/api/settings`, and editable settings (PR2).
- The MCP OAuth plan's U7 connect-by-URL agent flow and per-seat revoke UI (PR2).
- Ontology auto-classification at index time and the Person-on-code false positives (PR3).
- Font and design system (PR4).
- Gating `/api/remember` for Cloudflare viewers (follow-up issue; see Key Decisions).
- Recording the admin email as the write actor in audit trails instead of `http`.
- A `last_used` column for agent keys.
- Readable Ontology instance names (one per document instead of `x.md#cN` chunk paths) (PR3, with auto-classification).
- OpenRouter disconnect or replace, Store per-source counts and last index time, the "Device OAuth" label, hardcoded API hosts, the token-in-shell-history snippet, and the never-populated Uptime row (PR2, Settings page).
- Ontology instance relations display (PR3).

### Success Criteria

- On production data, Repos lists all synced repos and every file of the largest repo is reachable within two clicks.
- With the browser signed in as an admin, a Hey post, an ontology decision, and Connect OpenRouter all succeed; as a non-admin viewer they return a clear read-only message.
- No page in scope shows "empty" or "no data" when the underlying request failed.

### Sources

- Audit A (Repos, Ontology, Store) and audit B (panel tabs, Settings, menu, agents) from 2026-12-24, plus the gap research the same day. Key anchors are cited per unit.
- `docs/design/ui-definitions.md` sections 3.4–3.8 for each surface's intent.

---

## Planning Contract

### Key Technical Decisions

- KTD1. **Admin writes are decided in the write guard, after the existing token decision.** Pass hub state into `write_route_guard` with `from_fn_with_state`. Keep `write_route_decision` pure. When it would refuse, allow if the Cloudflare identity verifies (`cf_access.rs` `verify_headers`), the email is in the admin list, and the request carries positive same-origin evidence: an `Origin` whose authority matches `Host` (or the `KURULTAI_PUBLIC_URL` authority when set), or `Sec-Fetch-Site: same-origin`. Neither present means 403. Do not reuse `device.rs` `same_origin_form_post` unchanged: it passes requests with no Origin and no Referer. The same identity and admin check computes the per-request `can_write` flag on `/api/status`. Do not reuse `approver::admin_permits`: an empty list permits everyone there. Instantiates the admin-write Key Decision; governs R1, R2. (session-settled: user-approved — chosen over any-Cloudflare-user writes and token-only: no browser token handling, viewers stay read-only.)
- KTD2. **New store reads use default-Err trait methods.** Repo file index, Store count, and agent seat/grant summaries follow the pattern at `src/store/mod.rs` (default methods returning Err). SQLite implements them; Postgres hub does not, and the endpoints return 501 there. Production runs SQLite.
- KTD3. **Repo aggregation happens in Rust over one lightweight row per chunk.** One query returns `source_id`, content length, trust lane, and indexed time for `source='repos'`; Rust strips `#cN`, splits owner/repo/path, and builds counts and trees. About 17k rows is cheap and avoids SQL `LIKE` wildcard pitfalls.
- KTD4. **Repos becomes a drill-down folder browser, not a floorplan.** Breadcrumbs plus a sorted folder/file list with counts make every file reachable regardless of folder width. The floorplan layout code is removed from the view path.
- KTD5. **Answers carry their synthesizer.** Add `synthesizer` to `Answer`, set where each path produces text, so an OpenRouter failure that falls back to extractive reports `extractive`. `/api/status` adds the configured synthesizer for idle badges. `Citation` gains `atom_id`.
- KTD6. **Memory tier for Store rows follows `classify_atom` semantics** (both `indexed_at` and `last_accessed_at`, the 48h fresh-index rule, and configured tier rules), expressed so the filtered `total` matches; the broken `tier` filter on `corpus_tier` is replaced by a memory-tier filter. Store also lists quarantined rows, which `count_by_tier` excludes, so Store tier totals may exceed Pulse counts.
- KTD7. **Repo allowlist is a source config key.** An optional `repos` key on the github source (comma-separated `owner/repo`) filters depth-1/2 directories during the walk. `deploy/server-001/sync-and-reindex-repos.sh` writes it only when a repo list file exists, never from its `kurultai` fallback; the list carries full `owner/repo` entries for every org under the root. A full index already deletes vanished files, so the next full reindex prunes excluded repos. The connector refuses a full reindex when the allowlist matches no directory, so a bad list cannot wipe the source. (server-001 today: one org, list file with 8 entries.)
- KTD8. **Pure UI logic lives outside `website/src/next/`** (or the test glob gains `src/next/**`), so node `--test` covers parsing, ordering, tier derivation, and tree building.

### High-Level Technical Design

Write path after KTD1:

```mermaid
flowchart TD
  A[POST/PATCH/DELETE on write route] --> B{write_route_decision}
  B -- allowed --> H[handler]
  B -- refused --> C{CF identity verifies?}
  C -- no --> X[401 read-only]
  C -- yes --> D{email in admin list?}
  D -- no --> X
  D -- yes --> E{same-origin?}
  E -- no --> Y[403 cross-origin]
  E -- yes --> H
  H --> I{handler refuses agent bearer?}
  I -- n/a for CF admin --> J[write applied]
```

Read surfaces added:

| Endpoint | Serves | Notes |
|---|---|---|
| `GET /api/atoms/{id}` | Inspect, Store tab and detail, Ontology instance | No embedding; includes `memory_tier`; 404 when missing or outside the hub principal's team visibility |
| `GET /api/repos` | Repos list | owner/repo, files, chunks, quarantined, last indexed |
| `GET /api/repos/tree?repo=` | Repos browser | folders and files with counts |
| `GET /api/repos/file?path=` | Repos file panel | chunks ordered by chunk number, exact prefix match |
| `GET /api/db/atoms` (extended) | Store | adds `total`, distinct `sources`, `source` filter, memory-tier filter, per-row `memory_tier` |
| `GET /api/agents` (extended DTO) | Agent modal | adds `revoked`, `reserved`, seat and grant counts, last refresh |
| `/api/status` (extended) | Pulse, Ask badge, every write control | adds configured synthesizer and per-request `can_write` |

### Assumptions

- Same-origin is enforced with the request `Origin` (or `Sec-Fetch-Site: same-origin`) matching the host; Cloudflare Access sits in front of the UI host only.
- Hey polling every 8 seconds and Pulse activity every 5 seconds are acceptable load for a solo instance.
- "Fully revoked" means no live key, seat, or OAuth token remains for the codename.
- A presence claim older than 15 minutes is stale.
- A verified admin may write even when shared write lacks a configured admin token; this follows the user-approved admin-write decision (no browser token handling). Recorded as an assumption because the review raised it after the decision.
- Quarantined atoms are visible in Store and atom detail to any authenticated UI viewer, as `/api/db` already allows.
- The Cloudflare tunnel sets `httpHostHeader` to the public hostname (verified in the tunnel script), so Origin-vs-Host matches; `KURULTAI_PUBLIC_URL` is the fallback comparison target.
- A full reindex resets repo atoms' access times, so repo rows read hot right after a sync; that is accurate to the data and not corrected here.

### Sequencing

U1 first (unblocks every write test). U2–U6 are independent backend units. U7 lands the client API layer on top of them. U8–U12 are independent UI units after U7. U13 rebuilds and documents last.

---

## Implementation Units

| U-ID | Title | Key files | Depends on |
|---|---|---|---|
| U1 | Admin sign-in passes write guard | `src/http/auth.rs`, `src/http/mod.rs` | — |
| U2 | Full atom read and answer provenance | `src/http/mod.rs`, `src/types.rs`, `src/synthesize/mod.rs` | — |
| U3 | Store API totals and tiers | `src/store/mod.rs`, `src/http/mod.rs` | — |
| U4 | Repo index API | `src/store/mod.rs`, new `src/http/repos.rs` | — |
| U5 | Agent list DTO | `src/http/agents.rs`, `src/store/mod.rs` | — |
| U6 | Repo allowlist for indexing | `src/connectors/github.rs`, `deploy/server-001/sync-and-reindex-repos.sh` | — |
| U7 | Client API layer | `website/src/api.ts`, `website/src/types.ts` | U2–U5 |
| U8 | Inspect, Ask, Pulse | `website/src/next/V2Shell.tsx`, `website/src/next/gen/worksurface/worksurface.tsx`, `website/src/next/App.tsx` | U7 |
| U9 | Hey | `website/src/next/App.tsx`, `website/src/next/gen/worksurface/worksurface.tsx` | U7, U1 |
| U10 | Repos browser | `website/src/repos/`, `website/src/next/App.tsx` | U7 |
| U11 | Store inside /ui/ | `website/src/next/gen/store-db/`, `website/src/next/App.tsx` | U7 |
| U12 | Settings, menu, agents, Ontology | `website/src/next/gen/settings-access/`, `website/src/next/AgentConnectModal.tsx`, `website/src/next/V2Shell.tsx`, worksurface ontology | U7, U1 |
| U13 | Bundle, docs, indexes | `ui/`, `docs/`, INDEX files | U1–U12 |

### U1. Admin sign-in passes write guard

- **Goal:** a verified admin browser session can use write routes in production.
- **Requirements:** R1, R2; KTD1.
- **Dependencies:** none.
- **Files:** `src/http/auth.rs`, `src/http/mod.rs` (guard layering near the `write_route_guard` layer, `api_status`, in-crate `#[cfg(test)]` guard scenarios), `src/http/hey.rs` (refusals return the same `read_only` JSON), `src/http/cf_access.rs` (reuse only), `tests/acceptance_write_policy.rs` (unchanged pure decision tests). The Cloudflare scenarios live in-crate because `test_gate` and `sign_as` are `#[cfg(test)] pub(crate)` and unreachable from integration tests.
- **Approach:**
  1. Layer the guard with hub state so it can reach the Cloudflare gate.
  2. On a refused decision, run the identity, admin-list, and same-origin checks from KTD1.
  3. Read the admin list through an injectable source so tests avoid `set_var`.
  4. Return 403 for a verified admin on a cross-origin or origin-less request; keep 401 for everyone else, with a `read_only` error code the client can tell apart from an invalid token.
  5. Add `can_write` to `/api/status`, computed from the same token, identity, and admin-list checks; true on the zero-auth loopback path Hey already allows.
  6. When shared write is active and `KURULTAI_ADMIN_TOKEN` is unset (today's 503 `NoTokenConfigured`), a verified same-origin admin still passes; everyone else keeps the 503.
- **Patterns to follow:** `src/http/hey.rs` `require_writer` and `email_is_admin`; `cf_access.rs` test helpers `test_gate` and `sign_as`.
- **Test scenarios:**
  - Verified admin email, same-origin POST to `/api/openrouter/key` under shared write passes the guard.
  - Verified non-admin email gets 401 with a read-only message.
  - Verified admin with a foreign `Origin` gets 403.
  - Verified admin with no `Origin`, `Referer`, or `Sec-Fetch-Site` gets 403.
  - Shared write with no admin token configured: verified admin passes, anonymous request gets 503.
  - Non-admin Hey post returns 401 with the `read_only` code.
  - `/api/status` reports `can_write: true` for a verified admin and the admin token, `false` for a non-admin email and an agent bearer.
  - Empty admin list refuses everyone (not permit-all).
  - Admin token bearer still passes; agent bearer still refused on proposal decide.
  - Expired or wrong-audience Cloudflare JWT gets 401.
  - `write_route_decision` pure tests stay unchanged and green.
- **Verification:** all cases pass; an admin session can decide a proposal and post in Hey on a local daemon with a test gate.

### U2. Full atom read and answer provenance

- **Goal:** the UI can load any atom in full and know which synthesizer answered.
- **Requirements:** R3, R4, R5; KTD5.
- **Dependencies:** none.
- **Files:** `src/http/mod.rs` (route and handler, `api_status`), `src/types.rs` (`Answer`, `Citation`), `src/synthesize/mod.rs`, `src/mcp/brain.rs` (citation builder, synthesizer accessor), tests in `src/http/mod.rs` and `src/synthesize/mod.rs`.
- **Approach:**
  1. Add `GET /api/atoms/{id}` over `Store::get`, returning the atom without its embedding and with `memory_tier`. In hub mode, apply the principal's team visibility rule and return 404 outside it.
  2. Add `atom_id` to `Citation` in both citation builders.
  3. Add `synthesizer` to `Answer`, set at each production site, including the extractive fallback after an OpenRouter error.
  4. Report the configured synthesizer in `/api/status`.
- **Patterns to follow:** `api_db_table_browse_and_rejects_unknown` handler test in `src/http/mod.rs`.
- **Test scenarios:**
  - Existing atom id returns content, source, tags, trust lane, memory tier, and no embedding field.
  - Unknown id returns 404 JSON.
  - Hub principal requesting another team's team-visibility atom gets 404.
  - Ask with no OpenRouter key returns `synthesizer: "extractive"` and citations each carrying `atom_id`.
  - Simulated OpenRouter failure returns `synthesizer: "extractive"`, not `openrouter`.
  - `/api/status` includes the synthesizer key.
- **Verification:** handler and synthesizer tests pass; existing ask and MCP citation tests still pass with the new fields.

### U3. Store API totals and tiers

- **Goal:** Store can page accurately and filter by source and memory tier.
- **Requirements:** R18, R19; KTD2, KTD6.
- **Dependencies:** none.
- **Files:** `src/store/mod.rs` (db rows query and a count method), `src/http/mod.rs` (`/api/db/{table}` handler), tests in `src/http/mod.rs`.
- **Approach:**
  1. Add a default-Err count method reusing the db rows WHERE builder.
  2. Return `total` and the distinct `sources` alongside `rows`; add a `source` filter.
  3. Replace the `tier` filter on `corpus_tier` with a memory-tier filter derived from `last_accessed_at`, and return `memory_tier` per row.
- **Patterns to follow:** `count_by_tier` thresholds; existing db rows sort whitelist.
- **Test scenarios:**
  - 120 atoms, `limit=50&offset=50` returns 50 rows and `total` 120.
  - `source=repos` returns only repo atoms and a matching total.
  - `tier=hot` returns recently accessed atoms and atoms indexed in the last 48h, and the hot total matches `count_by_tier` on an all-trusted fixture.
  - Quarantined atom row carries its quarantine reason.
  - Unknown table still returns 400.
- **Verification:** tests pass; totals match counts from `kurultai status` on a fixture store.

### U4. Repo index API

- **Goal:** the server lists repos and file trees from the fixed layout.
- **Requirements:** R14, R15, R16; KTD2, KTD3.
- **Dependencies:** none.
- **Files:** `src/store/mod.rs` (file index method), new `src/http/repos.rs`, `src/http/mod.rs` (merge router), `src/http/INDEX.md`, tests in `src/http/repos.rs`.
- **Approach:**
  1. Add a default-Err store method returning one light row per chunk for a source.
  2. Build owner/repo/path in Rust: strip `#cN`, take the first two segments as owner/repo.
  3. Serve list, tree, and file endpoints; file chunks use exact `path` or `path#` prefix matching, ordered by chunk number.
  4. Include quarantined counts and the latest indexed time.
- **Patterns to follow:** `src/http/collections.rs` router module shape.
- **Test scenarios:**
  - `Bartlett-Roofs/yam/dbt/a.sql`, `Bartlett-Roofs/middleman/x.rs`, `duketopceo/.github/ci.yml`, and `duketopceo/a/b.rs` parse to `Bartlett-Roofs/yam`, `Bartlett-Roofs/middleman`, `duketopceo/.github`, and `duketopceo/a`.
  - A folder with 600 files returns all 600 entries.
  - File path with `_` does not match a sibling via wildcard.
  - Chunks `#c10` and `#c2` order as 2 then 10.
  - Source with no atoms returns an empty list, not an error.
- **Verification:** tests pass; a fixture index of three repos lists all three with correct counts.

### U5. Agent list DTO

- **Goal:** the agent modal knows which agents are live, reserved, or revoked.
- **Requirements:** R25, R26.
- **Dependencies:** none.
- **Files:** `src/http/agents.rs`, `src/store/mod.rs` (seat and grant summary method), `src/http/onboarding.rs` (MCP enabled flag includes OAuth), tests in `src/http/agents.rs`.
- **Approach:**
  1. Add a default-Err store method summarizing live seats, live OAuth grants, and latest refresh per codename.
  2. Extend the handler DTO with `revoked`, `reserved`, counts, and last refresh; leave the `Agent` type unchanged.
  3. Report MCP enabled when the shared secret or OAuth config is present.
- **Patterns to follow:** codename revoke stamping in `src/store/mod.rs`; `device::RESERVED_CODENAMES`.
- **Test scenarios:**
  - Revoked codename with no live seat or token is `revoked: true`.
  - Revoked primary key with a live OAuth token is `revoked: false`.
  - `luke` is `reserved: true`.
  - Onboarding reports MCP enabled with OAuth on and no shared secret.
- **Verification:** tests pass; mint then revoke on a local daemon flips the flag.

### U6. Repo allowlist for indexing

- **Goal:** checkouts no longer in the sync list stop being indexed.
- **Requirements:** R17; KTD7.
- **Dependencies:** none.
- **Files:** `src/connectors/github.rs` (or the module holding `walk_code_files`), `deploy/server-001/sync-and-reindex-repos.sh`, `docs/deploy.md`, tests beside the connector.
- **Approach:**
  1. Parse an optional comma-separated `repos` key from the source config at init.
  2. Skip owner and repo directories outside the allowlist during the walk.
  3. Have the sync script write the key into `[sources.repos]` only when a repo list file exists: accept `owner/repo` lines, prefix bare names with `KURULTAI_REPOS_ORG`; with no list file, leave the key unset. Before the full reindex, warn and abort if an owner directory under the root has no entry in the list.
  4. Refuse a full reindex when the allowlist matches no directory under the root.
  5. Document that the allowlist names full `owner/repo`, so a root holding several orgs must list each.
- **Patterns to follow:** the `extensions` key parsing in the same connector.
- **Test scenarios:**
  - No `repos` key walks every directory as today.
  - `repos = "o/a"` indexes `o/a` and skips `o/b` and `p/a`.
  - Whitespace and trailing commas in the key are tolerated.
  - Allowlist naming only missing repos refuses the full reindex with an error and deletes nothing.
  - Sync script with no list file leaves `repos` unset; with a two-org list writes both orgs' entries.
- **Verification:** tests pass; a full index with the allowlist drops atoms of excluded repos.

### U7. Client API layer

- **Goal:** the UI client matches the real response shapes.
- **Requirements:** R3–R7, R14–R19, R25, R27; KTD8.
- **Dependencies:** U2, U3, U4, U5.
- **Files:** `website/src/api.ts`, `website/src/types.ts`, new pure helpers under `website/src/` (activity cursor, presence age, message ordering, memory tier label), matching `*.test.ts`, `website/package.json` test glob if needed.
- **Approach:**
  1. Fix `fetchActivity` to read `{next_seq, events}` and keep a cursor.
  2. Make `askBrain` return the full answer object.
  3. Add `fetchAtom`, `fetchRepos`, `fetchRepoTree`, `fetchRepoFile`; extend `fetchDbTable` and `fetchAgents`.
  4. Stop converting failures to empty arrays; callers receive errors.
  5. Treat a 401 carrying the `read_only` code as a read-only refusal, not an invalid token; do not clear the stored token or re-probe auth.
  6. Read `can_write` from status and expose it to the shell.
- **Patterns to follow:** `website/src/proposals.test.ts`.
- **Test scenarios:**
  - Activity parser maps a `{next_seq, events}` payload and resets when `next_seq` goes backwards.
  - Message ordering sorts ascending by created time.
  - Presence age older than 15 minutes is stale.
  - A non-OK response rejects rather than resolving to `[]`.
  - A `read_only` 401 leaves the stored token in place.
- **Verification:** `npm test` passes with the new helper tests; TypeScript compiles.

### U8. Inspect, Ask, Pulse

- **Goal:** the three read panels show real data and honest states.
- **Requirements:** R3–R8, R27.
- **Dependencies:** U7.
- **Files:** `website/src/next/V2Shell.tsx`, `website/src/next/App.tsx`, `website/src/next/gen/worksurface/worksurface.tsx`, `website/src/next/gen/inspector/` (if reused).
- **Approach:**
  1. Inspect fetches the full atom on select, including results outside the loaded graph; render search errors.
  2. Ask and explain render answer, citations (clicking opens Inspect), gaps, confidence, and the synthesizer badge.
  3. Pulse uses server counts, the activity cursor, and one stable interval created from a ref, not a per-render callback.
  4. Escape closes the panel only when focus is not in a text field.
  5. For atoms not in the loaded graph, or when the brain canvas is hidden, hide the trace action and show a "not shown on the brain map" note.
- **Patterns to follow:** legacy `website/src/components/InspectorPanel.tsx` field layout.
- **Test scenarios:**
  - Test expectation: covered by U7 helper tests; UI wiring verified by the smoke in Verification.
- **Verification:** on a local daemon with fixture data, selecting a warm node shows content; Ask without a key shows the extractive badge; Pulse shows an event after a search.

### U9. Hey

- **Goal:** Hey threads, messages, reactions, tasks, and presence work.
- **Requirements:** R9–R13, R27.
- **Dependencies:** U7, U1.
- **Files:** `website/src/next/App.tsx`, `website/src/next/gen/worksurface/worksurface.tsx`, `website/src/next/gen/chatboard/`, `website/src/next/V2Shell.tsx` (keep WorkSurface mounted across tab switches).
- **Approach:**
  1. Create threads through `POST /api/hey/threads`, then open the new thread.
  2. Render messages ascending and attach reactions to their targets.
  3. Poll while open; refresh silently.
  4. Task button opens a text input; compose, new, task, edit, and delete show only when `can_write` is true, otherwise a read-only note.
  5. Keep WorkSurface mounted across panel tab switches and drive its active tab from the panel tab, so Hey draft, selected thread, Ask question, and Ask answer all survive.
- **Patterns to follow:** existing Hey DTOs in `website/src/types.ts`.
- **Test scenarios:**
  - Test expectation: ordering, presence age, and reaction grouping covered by U7 helpers; wiring verified by smoke.
- **Verification:** locally, create a thread, post, react, add a task, switch tabs and back with the draft intact; ask a question, click a citation, return to Ask with the answer still shown; an agent post appears within one poll.

### U10. Repos browser

- **Goal:** every repo and file is reachable.
- **Requirements:** R14–R16, R27; KTD4.
- **Dependencies:** U7.
- **Files:** `website/src/repos/RepoFloorplan.tsx` (replace with a browser component), `website/src/repos/floorplan.ts` and `floorplan.test.ts` (delete if no longer used), `website/src/repos/` tree helper and test, `website/src/next/App.tsx`, `website/src/next/v2shell.css` (layout only, existing tokens), `website/src/repos/INDEX.md`.
- **Approach:**
  1. Repo picker from `GET /api/repos`, defaulting to the repo with the most files.
  2. Breadcrumb plus sorted folder and file list with counts.
  3. File selection shows chunks; a chunk opens Inspect.
  4. Remove the dead manifest fetch and the floorplan from the view path; wire the close control or remove it.
  5. When the side panel is open on wide screens, apply the existing panel inset as right padding on the full-canvas view container (Repos, Ontology, Store).
- **Patterns to follow:** existing `website/src/repos/floorplan.test.ts` test shape.
- **Test scenarios:**
  - Tree helper groups `a/b/c.rs` and `a/d.rs` under `a` with correct counts.
  - Folder listing sorts folders before files, then by name.
- **Verification:** with a fixture of a 600-file folder, every file is listed; error and empty states render when the API fails or returns nothing.

### U11. Store inside /ui/

- **Goal:** Store is a working view inside the served app.
- **Requirements:** R18, R19, R27; KTD6.
- **Dependencies:** U7.
- **Files:** `website/src/next/gen/store-db/store-view.tsx` (fix CSS import), `website/src/next/App.tsx` and `website/src/next/V2Shell.tsx` (route "Open Store" to the view), `website/src/next/gen/worksurface/worksurface.tsx` (Store tab tier and link), `website/src/next/gen/store-db/INDEX.md`.
- **Approach:**
  1. Mount StoreView as a V2Shell view, offering the atoms table only. Add Store as a fourth item in the top-bar view switch and the command palette; "Open Store" selects it and closes the side panel.
  2. Bind filters, sort, and paging to `/api/db/atoms` with `total`. Add a source dropdown fed by the response's `sources`, and show corpus tier as its own column beside memory tier; sorting by memory tier orders by last access.
  3. Row detail loads the full atom.
  4. Store tab shows the real memory tier from `GET /api/atoms/{id}` and links to the view.
- **Patterns to follow:** legacy `website/src/components/DbView.tsx` request wiring.
- **Test scenarios:**
  - Test expectation: memory-tier label mapping covered by U7 helpers; wiring verified by smoke.
- **Verification:** locally, search, filter by source, page to the last page, and open a quarantined row showing its reason.

### U12. Settings, menu, agents, Ontology

- **Goal:** the remaining dialogs and the Ontology view behave honestly.
- **Requirements:** R20–R26, R27; R2 (promote labelled CLI-only).
- **Dependencies:** U7, U1.
- **Files:** `website/src/next/gen/settings-access/settings-access.tsx`, `website/src/next/App.tsx`, `website/src/next/V2Shell.tsx`, `website/src/next/AgentConnectModal.tsx`, `website/src/next/gen/worksurface/worksurface.tsx` (ontology section), `website/src/auth.ts`.
- **Approach:**
  1. Settings: wire the token form to `saveToken` and re-run the auth probe; replace the inline focus ref with a mount-only focus; add a close button; rename the presence section.
  2. Menu: a small toast region for action results; close on outside click.
  3. Agents: hide revoked, hide revoke on reserved, show counts and last refresh, show load errors, use the corrected MCP flag.
  4. Ontology: correct the empty copy, make atom-backed instances open Inspect and render the rest as plain labels, reload proposals and classes on view open, label promote as CLI-only, and hide decide controls when `can_write` is false.
  5. Hide or disable Connect OpenRouter when `can_write` is false, with the read-only note.
- **Patterns to follow:** existing `HumanAccess` token flow in the same file.
- **Test scenarios:**
  - Test expectation: wiring verified by smoke; no new pure logic beyond U7 helpers.
- **Verification:** locally, saving a token re-authenticates; the dialog keeps focus in a field across status polls; a revoked agent disappears from the list.

### U13. Bundle, docs, indexes

- **Goal:** the shipped bundle and docs match the code.
- **Requirements:** all.
- **Dependencies:** U1–U12.
- **Files:** `ui/` (rebuilt), `docs/deploy.md`, `docs/plans/INDEX.md`, `src/http/INDEX.md`, `website/src/next/INDEX.md`, other INDEX files for new or removed files, `CHANGELOG.md`.
- **Approach:**
  1. Commit website changes, rebuild the bundle with node 22, commit `ui/`, and confirm a second rebuild yields no diff.
  2. Add INDEX rows for new files and remove rows for deleted ones.
  3. Note the admin-write behavior and repo allowlist in docs.
- **Test scenarios:**
  - Test expectation: none -- build artifact and documentation only.
- **Verification:** the agent-index audit passes and the bundle stamp matches HEAD.

---

## Verification Contract

| Gate | Command | Applies to |
|---|---|---|
| Rust format | `cargo fmt --check` | U1–U6 |
| Rust lint | `cargo clippy --all-targets -- -D warnings` | U1–U6 |
| Rust tests | `CARGO_TARGET_DIR=/tmp/kt-pr1-target cargo test` | U1–U6 |
| Postgres build | `cargo check --features postgres` | U2–U5 (default-Err methods) |
| Website tests | `cd website && npm test` | U7, U10 |
| Website types and build | `mise x node@22 -- bash scripts/build-ui.sh` | U7–U13 |
| Agent index | the repo's agent-index audit script under `scripts/` | U13 |
| Smoke | run the daemon locally on a fixture store, open `/ui/`, exercise each page per unit Verification | U8–U12 |

## Definition of Done

- Every requirement R1–R27 is met and traced to a unit.
- All gates in the Verification Contract pass locally and in CI (Lint & Test, Brain UI build, Postgres store, macOS smoke, Container build).
- No page in scope renders a failed request as empty data.
- The `ui/` bundle stamp matches the committed `website/` tree.
- After merge and redeploy, on server-001: as admin, post in Hey, decide a proposal, and Connect OpenRouter; as a non-admin viewer, see the read-only note; Repos lists all synced repos and opens a file in the largest one. (Post-merge owner check; it does not block the PR.)
- Dead code from replaced paths (floorplan view wiring, manifest fetch, array-coercing fetchers) is removed, and no abandoned-attempt code remains in the diff.
