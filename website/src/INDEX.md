---
index: kurultai/v1
folder: website/src
parent: website/INDEX.md
updated: 2026-12-25
version: 20
---

# `website/src`

**Does:** Dashboard React/TS source
**Up:** [`website/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

- [`repos/`](repos/INDEX.md) — Repos folder browser (v2)
- [`assets/`](assets/INDEX.md) — Static source assets (GLB etc.)
- [`brain/`](brain/INDEX.md) — 3D view
- [`components/`](components/INDEX.md) — Dashboard panels
- [`next/`](next/INDEX.md) — ui-next stitched design-lab app (parallel surface, plan U4)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`App.tsx`](App.tsx) | Brain dashboard shell: top pill, brain, floating inspector, right Command rail, bottom Mission Control | `website/src/state` · `website/src/api` · `website/src/perf` · `website/src/components/TopBar` · `website/src/components/BrainStage` · `website/src/components/CommandStrip` · `website/src/components/CommandRail` · `website/src/components/MissionControl` | — | 2026-09-20 | 6 | 2026-09-20 perf wiring: `initPerf`, `setPerfTier`, `tier_load_ms` sample per fetch (#102) · 2026-09-14 pass `onOntologyChanged` to BrainStage board (#316) · 2026-09-13 v2 chrome layout 2026-09-13 v2 chrome layout · 2026-09-11 mount ProposalsPanel (#118) · 2026-09-05 fetchGraph limit by load tier · 2026-09-04 token prompt + logout wiring · 2026-08-16 indexed (v1 seed) |
| [`api.ts`](api.ts) | Fetch wrappers for daemon /api/* | `website/src/types` · `website/src/auth` · `website/src/proposals` | — | 2026-12-25 | 15 | 2026-12-25 `fetchOntologyRelations` · 2026-12-25 agent token calls take a signal · 2026-12-25 Settings retries after 403 too · 2026-12-25 Settings retries without a refused stored key · 2026-12-25 settings calls, seats, source stats · 2026-12-25 `BulkDecideSummary.truncated` (#540) · 2026-12-25 `request` keeps caller headers; `openFile` sends `X-Kurultai-Open` · 2026-12-17 ontology `class_counts` + class instances endpoint (#564) · 2026-09-14 `createOntologyEntity`/`createOntologyLink` human-lane fns (#316) |
| [`auth.ts`](auth.ts) | Human token storage, probe open/locked, auth events | — | `website/src/main.tsx` · `website/src/api.ts` | 2026-12-25 | 2 | 2026-12-25 caller Authorization replaces the stored token · 2026-09-04 human access probe + settings events |
| [`openrouterConnect.ts`](openrouterConnect.ts) | Connect OpenRouter: SDK PKCE (dynamic import), posts key to daemon | `website/src/auth` | `website/src/next/App.tsx` | 2026-12-25 | 5 | 2026-12-25 refuses an exchange with no key · 2026-12-25 `postKey` retries without a refused stored key · 2026-12-25 one `fetchConnectInfo` onboarding read · 2026-11-09 `fetchMcpInfo`; no restart copy · 2026-11-07 added |
| [`assets.d.ts`](assets.d.ts) | Asset module declarations | — | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`main.tsx`](main.tsx) | Vite entry; probe auth; human gate only when locked | `website/src/App` · `website/src/auth` · `website/src/components/HumanAccess` | — | 2026-09-04 | 3 | 2026-09-04 probe open vs locked; HumanLoginGate · 2026-08-16 indexed (v1 seed) |
| [`perf.ts`](perf.ts) | Client perf reporter — nav/tier-load ms, FPS, long tasks, heap → POST /api/metrics/client (30s flush + pagehide) | `website/src/auth` | `website/src/App` · `website/src/components/BrainStage` | 2026-09-20 | 1 | 2026-09-20 added (#102 client half) |
| [`repoLattice.test.ts`](repoLattice.test.ts) | Repo lattice unit tests | `website/src/repoLattice.ts` | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`repoLattice.ts`](repoLattice.ts) | Repo lattice helper | — | `website/src/repoLattice.test.ts` | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`state.ts`](state.ts) | App state | `website/src/brain/layout/mode` · `website/src/types` | — | 2026-08-16 | 1 | 2026-08-16 indexed (v1 seed) |
| [`styles.css`](styles.css) | Dashboard CSS (black/white/purple) + v2 chrome grid | — | — | 2026-12-25 | 11 | 2026-12-25 `.proposals-bulk-failures` (#540) · 2026-12-25 `.onto-*` rules moved to `components/ontology-board.css` (#604) · 2026-09-19 mobile overflow fix: `.topbar-nav` hidden (dead `.nav-links` selector), strip/mission wrap moved after base rules (cascade order) · 2026-09-19 `kb-expanded` overlay styles + `.kb-panes` base grid + conversation-head flex for Expand button · 2026-09-18 Hey rail spacing fix: add missing `.panel-head` rule, kanban stacks vertically in rail, threads as chip row, `.kb-peer` max-width ellipsis · 2026-09-17 thin dark scrollbars; floating-inspector offset clears command rail · 2026-09-14 `.onto-*` board/menu/dialog styles (#316) · 2026-09-13 v2 chrome layout, chrome accent tokens 2026-09-13 v2 chrome layout, chrome accent tokens · 2026-09-11 `.proposals-*` review queue styles (#118) · 2026-09-04 human login + access panel styles · 2026-08-16 indexed (v1 seed) |
| [`types.ts`](types.ts) | TS types for atoms/graph/ontology | — | `src/brain/mod.rs` · `src/config/loader.rs` · `src/config/mod.rs` · `src/connectors/appflowy.rs` · `src/connectors/dayflow.rs` | 2026-12-25 | 6 | 2026-12-25 `OntologyRelation` · 2026-12-25 setting env/stored · 2026-12-25 settings types · 2026-12-17 OntologyResponse `classes` + `class_counts` (#564) · 2026-08-16 indexed (v1 seed) |
| [`proposals.ts`](proposals.ts) | O3 proposal type + describeProposal (pure, node-testable) | — | `website/src/api` · `website/src/proposals.test.ts` · `website/src/components/ProposalsPanel` | 2026-12-25 | 7 | 2026-12-25 readable classifier proposals · 2026-12-25 category and memory-link drafts get class and link tiers · 2026-12-25 bulk failure/selection helpers and local-day UTC bounds (#540) · 2026-12-17 memory_link + propose_class summaries (#564) · 2026-09-11 added (#118) |
| [`proposals.test.ts`](proposals.test.ts) | describeProposal unit tests | `website/src/proposals` | — | 2026-12-25 | 6 | 2026-12-25 category and memory-link drafts get class and link tiers · 2026-12-25 bulk selection, failure and UTC bound cases (#540) · 2026-12-17 propose_memory_link + propose_class describe cases (#564) · 2026-09-11 added (#118) |
| [`ontologyUi.ts`](ontologyUi.ts) | Class tree from API `classes` + `class_counts` | `website/src/types` · `website/src/next/gen/worksurface/worksurface` | `website/src/next/App.tsx` · `website/src/ontologyUi.test.ts` | 2026-12-25 | 3 | 2026-12-25 relation rows · 2026-12-17 added for ui-next ontology tab (#564) |
| [`ontologyUi.test.ts`](ontologyUi.test.ts) | buildClassTree unit tests | `website/src/ontologyUi` | — | 2026-12-25 | 3 | 2026-12-25 relation rows · 2026-12-17 added (#564) |
| [`version.ts`](version.ts) | UI version string | — | — | 2026-10-19 | 3 | 2026-10-19 bump to 0.7.0 · 2026-09-11 bump to 0.6.0 · 2026-08-16 indexed (v1 seed) |
| [`activity.ts`](activity.ts) | Pulse activity cursor and server-count mapping (pure) | `website/src/types` | `website/src/next/App.tsx` | 2026-12-25 | 1 | 2026-12-25 added |
| [`activity.test.ts`](activity.test.ts) | Activity cursor and Pulse count tests | `website/src/activity` | — | 2026-12-25 | 1 | 2026-12-25 added |
| [`hey.ts`](hey.ts) | Hey ordering, reaction grouping, presence age (pure) | — | `website/src/next/App.tsx` · `website/src/next/gen/worksurface/worksurface.tsx` | 2026-12-25 | 1 | 2026-12-25 added |
| [`hey.test.ts`](hey.test.ts) | Hey helper tests | `website/src/hey` | — | 2026-12-25 | 1 | 2026-12-25 added |
| [`api.test.ts`](api.test.ts) | Client response shapes, rejections and read-only refusals | `website/src/api` · `website/src/auth` | — | 2026-12-25 | 4 | 2026-12-25 agent token signal case · 2026-12-25 403 retry case · 2026-12-25 request header merging · 2026-12-25 added |
| [`answer.ts`](answer.ts) | Citation link target and confidence label (pure) | `website/src/types` | `website/src/next/AnswerView.tsx` | 2026-12-25 | 1 | 2026-12-25 added |
| [`memoryTier.ts`](memoryTier.ts) | Memory tier label (pure) | — | — | 2026-12-25 | 1 | 2026-12-25 added |
| [`repoTree.ts`](repoTree.ts) | Folder listing, breadcrumbs and default repo over the flat repo lists (pure) | `website/src/types` | — | 2026-12-25 | 1 | 2026-12-25 added |
| [`textEntry.ts`](textEntry.ts) | Whether Escape belongs to the focused field (pure) | — | `website/src/next/V2Shell.tsx` | 2026-12-25 | 1 | 2026-12-25 added |
| [`storeQuery.ts`](storeQuery.ts) | Store filters to `/api/db/atoms` params, and row mapping (pure) | `website/src/memoryTier` | `website/src/next/StoreScreen.tsx` · `website/src/next/gen/store-db/store-view.tsx` | 2026-12-25 | 1 | 2026-12-25 added |
| [`storeQuery.test.ts`](storeQuery.test.ts) | Tests for Store request and row mapping | `website/src/storeQuery` | — | 2026-12-25 | 1 | 2026-12-25 added |
| [`agents.ts`](agents.ts) | Agent roster: hide revoked, row summary (pure) | `website/src/api` | `website/src/next/AgentConnectModal.tsx` | 2026-12-25 | 3 | 2026-12-25 `regrantSeat` · 2026-12-25 roster shows revoked agents · 2026-12-25 added |
| [`agents.test.ts`](agents.test.ts) | Agent-level re-grant seat choice | `website/src/agents` | — | 2026-12-25 | 1 | 2026-12-25 added |
| [`settings.test.ts`](settings.test.ts) | Tests for token sign-in, agent roster and onboarding reads | `website/src/auth` · `website/src/agents` · `website/src/openrouterConnect` | — | 2026-12-25 | 2 | 2026-12-25 drop hidden-roster test · 2026-12-25 added |
| [`ui.test.ts`](ui.test.ts) | Tests for answer, memoryTier, repoTree and textEntry | `website/src/answer` · `website/src/memoryTier` · `website/src/repoTree` · `website/src/textEntry` | — | 2026-12-25 | 1 | 2026-12-25 added |
| [`agentConnect.ts`](agentConnect.ts) | Connect-dialog URL and shell snippets (pure) | — | `next/AgentConnectModal.tsx` | 2026-12-25 | 3 | 2026-12-25 JSON snippet is a full client config · 2026-12-25 `envNote` · 2026-12-25 added |
| [`agentConnect.test.ts`](agentConnect.test.ts) | Snippet tests | `agentConnect.ts` | — | 2026-12-25 | 2 | 2026-12-25 client config case · 2026-12-25 added |
| [`openrouterConnect.test.ts`](openrouterConnect.test.ts) | Connect-return key handling | `openrouterConnect.ts` | — | 2026-12-25 | 1 | 2026-12-25 added |

## Recent

- 2026-12-25 — ontology auto-classification at index time (agent-lane proposals), no entities from code, one instance per document
- 2026-12-25 — `api.ts`: Settings retries after 403 too; `openrouterConnect.ts`: refuses an exchange with no key; `agentConnect.ts`: full client config; `openrouterConnect.test.ts` added
- 2026-12-25 — `auth.ts`: caller Authorization replaces the stored token
- 2026-12-25 — `agents.ts`: roster shows revoked agents; `api.ts`: settings calls, seats, source stats; `settings.test.ts`: drop hidden-roster test; `types.ts`: settings types; `agentConnect.ts` added; `agentConnect.test.ts` added
- 2026-12-25 — bulk decide keeps failed items selected and lists errors; date filters send UTC bounds (#540)
- 2026-12-25 — ontology board styles moved to `components/ontology-board.css` (#604)
- 2026-12-25 — `/api/open`: custom header required, HEAD refused, not mounted with OAuth or admin token
- 2026-12-25 — review fixes: `writeAccess` (`can_post` for Hey), `requestGate` for Hey polling, poll timeouts, `applyToken` restores the previous token, memory tier column no longer sorts
- 2026-12-25 — `fetchConnectInfo()` replaces `fetchMcpInfo`/`fetchKeyPresent`; `api.ts` exports `errorText`; recent-atoms tiers come from `/api/atoms`
- 2026-12-25 — `api.ts` matches the daemon's response shapes and rejects on failure; `read_only` refusals keep the token; new pure helpers for activity, Hey, answers and repo trees
- 2026-12-17 — Ontology tab: `ontologyUi.ts`, API class counts, pending-only proposal queue (#564)
- 2026-11-09 — `brain/v2/`: ribbon-field background, lane default themes
- 2026-11-09 — `next/`: Connect an agent panel
- 2026-11-09 — `openrouterConnect.ts`: `fetchMcpInfo()` for the Connect an agent menu item
- 2026-11-07 — `repos/` child: Repos floorplan view
- 2026-10-19 — `version.ts` UI_VERSION 0.6.0 → 0.7.0 (was stale since the v0.7.0 release)
- 2026-09-20 — client perf telemetry (#102): `perf.ts` reporter (nav_ms, tier_load_ms, fps, long_tasks, heap_mb → `POST /api/metrics/client`); `App.tsx` inits + tags tier + reports per-load ms; `BrainStage` BrainHud feeds FPS samples
- 2026-09-19 — mobile overflow fix (`styles.css`): dead `.nav-links` selector replaced with `.topbar-nav`; command-strip/mission wrap rules moved into the ≤960px block *after* their base rules — equal-specificity cascade had silently dropped them
- 2026-09-19 — Hey whole-thread view: Chatboard gains `kb-expanded` portal overlay (Esc/close) + UUID thread labels shorten to 8 chars; HeyPanel active-thread resolution prefers id over name (UUID-named threads caused thread hopping); `styles.css` gains expanded-overlay rules + base `.kb-panes` grid
- 2026-09-18 — Hey rail spacing repair in `styles.css`: `.panel-head` rule added (HeyPanel/ProposalsPanel headers were unstyled), `.hey-kanban` stacks vertically inside the rail (columns no longer clipped), threads render as a wrapping chip row, `.kb-peer` ellipsis works; `ui/` rebuilt
- 2026-09-17 — density attenuation in `brain/BrainView.ts` (sprite/edge/corona/soma all scale with `sizeScale`); thin dark scrollbars + inspector rail offset in `styles.css`; `ui/` rebuilt
- 2026-09-15 — `api.ts` deleteOntologyEntity/deleteOntologyLink; OntologyBoard edge menu + delete-entity confirm + Escape (#320)
- 2026-09-14 — ontology board wiring: `App.tsx` passes `onOntologyChanged`; `api.ts` human-lane fns; `.onto-*` styles (#316)
- 2026-09-13 — v2 chrome layout: `CommandRail.tsx`, `MissionControl.tsx`, `LogsPanel.tsx`, `SettingsPanel.tsx`; `App.tsx` + `styles.css` grid; top pill, right rail, bottom strip, floating inspector, Settings + Logs tabs
- 2026-09-12 — brain/ neuron motif (plan 2026-09-12-001): `dendrite.ts`/`spikes.ts` new — soma facets, dendrite corona sprites, traveling activity-encoded spikes; BrainView wired; +13 tests
- 2026-09-12 — `brain/BrainView.ts` cortex-doctrine rebalance: pale-white nodes, tighter halos, per-synapse shimmer + zap tick
- 2026-09-11 — O3 review queue: `proposals.ts` (type + describeProposal), `proposals.test.ts`, api.ts proposal fns, `App.tsx` mounts `ProposalsPanel`, `.proposals-*` styles (#118)
- 2026-09-05 — tiered graph fetch: api.ts GraphQuery + App.tsx load-tier limits
- 2026-09-04 — human login: probe open/locked, Access settings, agent keys left alone
- 2026-09-04 — token prompt + 401 auth clear flow; TopBar logout/changeset
- 2026-08-16 — indexed this folder (v1 seed)
