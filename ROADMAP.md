# Kurultai Roadmap

Living audience roadmap: **solo → team → company**. Tracks [#122](https://github.com/duketopceo/kurultai/issues/122).

This doc sequences *who the product serves next* and what "done" means per stage. It is deliberately thin:

- Full program roadmap (current state, Now/Next/Later units, plan classification) → [`docs/plans/2026-10-05-001-docs-program-roadmap-plan.md`](docs/plans/2026-10-05-001-docs-program-roadmap-plan.md)
- Live work queue → [`docs/plans/phase-6-next-work-orders.md`](docs/plans/phase-6-next-work-orders.md)
- Dates, revenue targets, work orders → [`docs/plans/YEAR-1-MILESTONES.md`](docs/plans/YEAR-1-MILESTONES.md)
- Audience spine issues → [#25](https://github.com/duketopceo/kurultai/issues/25) (developer → solo) · [#27](https://github.com/duketopceo/kurultai/issues/27) (team → company) · [#10](https://github.com/duketopceo/kurultai/issues/10) (open-source launch)
- Program overlay (difficulty, feasibility, simpler alternatives per unit; extends PR #420) → [`docs/plans/2026-10-10-001-docs-program-overlay-plan.md`](docs/plans/2026-10-10-001-docs-program-overlay-plan.md)
- Active plans → [`docs/plans/2026-11-07-001-feat-brain-v2-explorable-wireframe-plan.md`](docs/plans/2026-11-07-001-feat-brain-v2-explorable-wireframe-plan.md) · [`docs/plans/2026-12-16-001-feat-foundry-inspired-governance-provenance-plan.md`](docs/plans/2026-12-16-001-feat-foundry-inspired-governance-provenance-plan.md)

Update this file when a stage flips or a scope decision changes — not per PR.

## Stage 1 — Solo: local excellence

*One person, one machine, every agent wired to one brain.* Solo kernel is **SQLite forever**.

### Shipped (v0.4.x–v0.7.x)

- [x] Hybrid search (FTS5 + optional vectors)
- [x] 8 MCP tools + MCP HTTP/SSE transport
- [x] Daemon + embedded Brain UI (`/ui/`)
- [x] Connectors (Dayflow, Pond, GitHub FS, inbox, JSON)
- [x] Export/import packs (`.kurultai`) and `init --docs`
- [x] Hot/warm/cold tiered graph load + pond/session sequester out of hot retrieval
- [x] Device-code hosted login + Cloudflare Access JWT (1Password-friendly)
- [x] Hey A2A board (MCP + REST + presence) + recall harness
- [x] Brain v2 default, what's-new badge, and 50k tiered load ([#503](https://github.com/duketopceo/kurultai/pull/503))
- [x] Brain monochrome ribbon-field background + lane default themes ([#513](https://github.com/duketopceo/kurultai/pull/513))
- [x] OpenRouter Connect (OAuth PKCE) CLI + hosted callback ([#506](https://github.com/duketopceo/kurultai/pull/506)) and UI SDK flow ([#509](https://github.com/duketopceo/kurultai/pull/509))
- [x] Live OpenRouter key reload and Connect an agent MCP panel ([#510](https://github.com/duketopceo/kurultai/pull/510))
- [x] Self-host quick start, onboarding, and local embeddings env ([#507](https://github.com/duketopceo/kurultai/pull/507))
- [x] Optimized Docker image, safe redeploy, GHCR publish, and deploy docs ([#505](https://github.com/duketopceo/kurultai/pull/505))
- [x] In-UI agent token minting, consolidated menu, and work lane hardening ([#557](https://github.com/duketopceo/kurultai/pull/557))

### Open work

| Item | Status | Notes |
|------|--------|-------|
| Brain viz / Explorer to 100%: layouts, perf, drill-down | Open | [#137](https://github.com/duketopceo/kurultai/issues/137) · [#140](https://github.com/duketopceo/kurultai/issues/140) · [#139](https://github.com/duketopceo/kurultai/issues/139); active plan [`2026-11-07-001`](docs/plans/2026-11-07-001-feat-brain-v2-explorable-wireframe-plan.md) |
| Cloud Brain UI tunnel (GitHub login → local daemon) — P6-4 | Open | [#101](https://github.com/duketopceo/kurultai/issues/101) |
| Full metrics + error tracking beyond thin slice — P6-2b | Open | [#102](https://github.com/duketopceo/kurultai/issues/102) |
| Connectors: AppFlowy, CodeGraph, more sources | Open | [#4](https://github.com/duketopceo/kurultai/issues/4) · [#78](https://github.com/duketopceo/kurultai/issues/78) · [#121](https://github.com/duketopceo/kurultai/issues/121) |
| Sign in with Anthropic (website account login) | Open | [#79](https://github.com/duketopceo/kurultai/issues/79) |

**Exit criteria:** fresh machine runs `init → index → ask → /ui/` without surprises; the owner's agents dogfood it daily without retrieval noise; Brain showcase holds at real corpus size.

## Stage 2 — Team: shared brain

*One hub, many agents + humans; visibility scopes enforced at ingest and query.* Shared tier uses Postgres/pgvector — never a converted personal `store.db`. Hub ships behind `KURULTAI_FEATURE_HUB` (default off).

### Shipped (v0.5.0)

- [x] HUB-1 `personal|team|company` scopes
- [x] HUB-2 `PostgresStore`
- [x] HUB-3 hub daemon bind policy (Tailscale / Railway)
- [x] HUB-4 device keys + durable write log
- [x] HUB-5 ingest-time scope tagging
- [x] HUB-6 acceptance suite AE1–AE5

### Open work

| Item | Status | Notes |
|------|--------|-------|
| RBAC on search/ask: personal vs promoted-shared vs company | In Progress | [#115](https://github.com/duketopceo/kurultai/issues/115): slice 1 shipped (roles + lane scoping on read paths, see [`docs/multi-user-kurultai.md`](docs/multi-user-kurultai.md#hub-rbac-115)). Open: personal→shared promote API, company org boundaries, `/mcp` scoping |
| Connectors: Slack channel allowlist, webhook runtime, Notion sync | Open | [#114](https://github.com/duketopceo/kurultai/issues/114) · [#134](https://github.com/duketopceo/kurultai/issues/134) · [#135](https://github.com/duketopceo/kurultai/issues/135) |
| Structured source contract (objects+edges+atoms); schema/lineage catalog ingest | Open | [#133](https://github.com/duketopceo/kurultai/issues/133) · [#130](https://github.com/duketopceo/kurultai/issues/130) |
| Store: Redis L2 hot cache; typed edge index + bulk import | Open | [#112](https://github.com/duketopceo/kurultai/issues/112) · [#131](https://github.com/duketopceo/kurultai/issues/131) |
| `web/` Next.js + Clerk team app | In Progress | Scaffold shipped; protected routes need keys |

**Exit criteria:** a second person joins a hub with a per-device key and sees only `team`+`company` atoms; AE suite stays green; onboarding needs no engineer.

## Stage 3 — Company: ontology-grade brain

*The brain becomes a typed, governed graph — agents propose, humans decide.*

### Landed

- [x] O1 labeled property graph seed (`src/ontology/` — seeded classes, promote atom→entity, `POST /api/ontology/promote`)
- [x] O3 proposal + approval queue (`ontology_propose`/`decide`, `/api/ontology/proposals*`, Brain UI review panel; [#313](https://github.com/duketopceo/kurultai/pull/313))
- [x] Exact atom provenance schema v18 + Foundry-inspired governance plan ([#559](https://github.com/duketopceo/kurultai/pull/559))
- [x] Ontology class tree counts and pending proposals queue UI fix ([#564](https://github.com/duketopceo/kurultai/pull/564))

### Open work

| Item | Status | Notes |
|------|--------|-------|
| Finish O1 primitives (entities/links/metrics); promote→typed object with audit | Open | [#116](https://github.com/duketopceo/kurultai/issues/116) · [#132](https://github.com/duketopceo/kurultai/issues/132) |
| Foundry-inspired governance & provenance follow-ups | In Progress | [`2026-12-16-001`](docs/plans/2026-12-16-001-feat-foundry-inspired-governance-provenance-plan.md): provenance on `ontology_proposals`, `propose_memory_link`, bulk approve, `only_approved_ontology` filter |
| Atlas: object class registry + corpus stats; projection views (strata/domains/timeline/attention) | Open | [#128](https://github.com/duketopceo/kurultai/issues/128) · [#129](https://github.com/duketopceo/kurultai/issues/129) |
| Versioned/git-backed knowledge definitions; multi-hop graph retrieval + citations | Open | [#119](https://github.com/duketopceo/kurultai/issues/119) · [#120](https://github.com/duketopceo/kurultai/issues/120) |
| Interactive graph view; business/ops dashboard; claim-level permissions | Open | [#117](https://github.com/duketopceo/kurultai/issues/117) · [#138](https://github.com/duketopceo/kurultai/issues/138) · [#188](https://github.com/duketopceo/kurultai/issues/188) |

**Brain gate:** ontology *layout* in BrainStage waits on O1 — Slice A (visual) landed, Slice B (O1 primitives) next, Slice C (typed hierarchy mode) after. See [`docs/plans/2026-08-13-004-feat-brain-shape-algorithmic-ontology-plan.md`](docs/plans/2026-08-13-004-feat-brain-shape-algorithmic-ontology-plan.md).

**Exit criteria:** ontology mode browses a typed hierarchy on a real (non-empty) brain; every ontology write is human-decided; multi-hop `ask` answers cite through entities/links.

## Cross-cutting

| Item | Status | Notes |
|------|--------|-------|
| Open-source launch: crates.io, Homebrew, Show HN (Launch F) | Open | [#10](https://github.com/duketopceo/kurultai/issues/10) |
| Ops: ARC, env hardening | Open | [#20](https://github.com/duketopceo/kurultai/issues/20) · [#29](https://github.com/duketopceo/kurultai/issues/29) |
| This roadmap — keep it living | In Progress | [#122](https://github.com/duketopceo/kurultai/issues/122) |
| Repo docs + version reconciliation (v0.7.0) and stale report/plan cleanup | Done | [#457](https://github.com/duketopceo/kurultai/pull/457) · [#458](https://github.com/duketopceo/kurultai/pull/458) · [#462](https://github.com/duketopceo/kurultai/pull/462) · [#504](https://github.com/duketopceo/kurultai/pull/504) |

## Non-goals / deferred

- **Multi-tenant SaaS** for many unrelated orgs on one Kurultai-operated platform — explicitly rejected.
- **Password/session hub accounts** — v1 is per-device API keys (+ verified CF Access JWT for humans).
- **Tier-gated UI redesign** — out of scope; Brain doctrine unchanged.
- **Replacing `.kurultai` export/import** — stays for offline solo; hub supersedes only shared tiers.
- Year-2 deferrals (managed cloud, centralized marketplace, mobile, HIPAA/FedRAMP, learning-to-rank, v2 graph queries) — see `YEAR-1-MILESTONES.md`.
