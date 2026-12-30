# Kurultai Roadmap

Living audience roadmap: **solo → team → company**.

Snapshot: **2026-12-29**, after **v0.8.0**. Live backlog: **25 open issues, 0 open PRs** on GitHub. GitHub Issues is the work queue; this file records who the product serves next, what has shipped, and the open themes per stage.

Reference material:

- Long-form program plan: [`docs/plans/2026-10-05-001-docs-program-roadmap-plan.md`](docs/plans/2026-10-05-001-docs-program-roadmap-plan.md)
- Program overlay: [`docs/plans/2026-10-10-001-docs-program-overlay-plan.md`](docs/plans/2026-10-10-001-docs-program-overlay-plan.md)
- Active governance plan: [`docs/plans/2026-12-16-001-feat-foundry-inspired-governance-provenance-plan.md`](docs/plans/2026-12-16-001-feat-foundry-inspired-governance-provenance-plan.md)
- Brain Explorer plan: [`docs/plans/2026-11-07-001-feat-brain-v2-explorable-wireframe-plan.md`](docs/plans/2026-11-07-001-feat-brain-v2-explorable-wireframe-plan.md)

Update this file when a stage flips or a scope decision changes, not per PR.

## Stage 1 — Solo: local excellence

*One person, one machine, every agent wired to one brain.* Solo kernel is **SQLite forever**.

### Shipped (v0.4.x–v0.8.x)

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
- [x] `kurultai connect` and remote MCP relay for Cursor, Claude, Codex, and Hermes ([#638](https://github.com/duketopceo/kurultai/pull/638))
- [x] Search-limit correctness, lazy SQLite readers, scoped runtime setup, persisted incremental scan cursors, batched neighbor expansion, and local benchmark harness ([#641](https://github.com/duketopceo/kurultai/pull/641))
- [x] Tono Ring CLI banners with Unicode/ASCII fallbacks and TTY/width/`NO_COLOR` gates ([#641](https://github.com/duketopceo/kurultai/pull/641))
- [x] Blood hybrid retrieval sidecar behind default-off `blood-core` feature and runtime flag ([#637](https://github.com/duketopceo/kurultai/pull/637))
- [x] Keep Receipts tombstone sync and shared-helper cleanup ([#634](https://github.com/duketopceo/kurultai/pull/634), [#639](https://github.com/duketopceo/kurultai/pull/639), [#640](https://github.com/duketopceo/kurultai/pull/640))

### Open work

| Item | Status | Issues |
|------|--------|--------|
| Brain visualization and Explorer completion: layouts, performance, interactions, drill-down | Open | [#137](https://github.com/duketopceo/kurultai/issues/137) · [#139](https://github.com/duketopceo/kurultai/issues/139) · [#140](https://github.com/duketopceo/kurultai/issues/140) |
| Local connectors: AppFlowy, CodeGraph, additional high-value sources | Open | [#4](https://github.com/duketopceo/kurultai/issues/4) · [#78](https://github.com/duketopceo/kurultai/issues/78) · [#121](https://github.com/duketopceo/kurultai/issues/121) |
| Sign in with Anthropic for website/account login | Open | [#79](https://github.com/duketopceo/kurultai/issues/79) |
| In-process ANN candidates (zvec/voyager) only when measurements justify it | Open | [#460](https://github.com/duketopceo/kurultai/issues/460) |

**Exit criteria:** fresh machine runs `init → index → ask → /ui/` without surprises; the owner's agents dogfood it daily without retrieval noise; Brain showcase holds at real corpus size.

## Stage 2 — Team: shared brain

*One hub, many agents + humans; visibility scopes enforced at ingest and query.* Shared tier uses Postgres/pgvector — never a converted personal `store.db`. Hub ships behind `KURULTAI_FEATURE_HUB` (default off).

### Shipped (v0.5.0–v0.8.x)

- [x] HUB-1 `personal|team|company` scopes
- [x] HUB-2 `PostgresStore`
- [x] HUB-3 hub daemon bind policy (Tailscale / Railway)
- [x] HUB-4 device keys + durable write log
- [x] HUB-5 ingest-time scope tagging
- [x] HUB-6 acceptance suite AE1–AE5
- [x] RBAC on search/ask: personal, promoted-shared, and company lanes ([#115](https://github.com/duketopceo/kurultai/issues/115))
- [x] Hub cross-team read paths closed for activity, ontology, Hey, and MCP ([#606](https://github.com/duketopceo/kurultai/issues/606))
- [x] Hub schema setup no longer runs ALTERs on every connect ([#624](https://github.com/duketopceo/kurultai/issues/624))

### Open work

| Item | Status | Issues |
|------|--------|--------|
| Postgres `sweep`: skip ontology prune when ontology tables are absent, or add the tables | Open (bug) | [#630](https://github.com/duketopceo/kurultai/issues/630) |
| Team connectors and ingest: Notion sync, webhook runtime, Slack channel allowlist + org ACL | Open | [#135](https://github.com/duketopceo/kurultai/issues/135) · [#134](https://github.com/duketopceo/kurultai/issues/134) · [#114](https://github.com/duketopceo/kurultai/issues/114) |
| Structured source contract (objects + edges + atoms) and schema/lineage catalog ingest | Open | [#133](https://github.com/duketopceo/kurultai/issues/133) · [#130](https://github.com/duketopceo/kurultai/issues/130) |
| Replayable ingestion and storage: durable reindex outbox, embedding/chunk versioning, Redis L2 hot cache, typed edge index + bulk import | Open | [#326](https://github.com/duketopceo/kurultai/issues/326) · [#323](https://github.com/duketopceo/kurultai/issues/323) · [#112](https://github.com/duketopceo/kurultai/issues/112) · [#131](https://github.com/duketopceo/kurultai/issues/131) |

**Exit criteria:** a second person joins a hub with a per-device key and sees only `team`+`company` atoms; AE suite stays green; onboarding needs no engineer.

## Stage 3 — Company: ontology-grade brain

*The brain becomes a typed, governed graph — agents propose, humans decide.*

### Landed

- [x] O1 labeled property graph primitives: entities, links, metrics, and promote atom→entity ([#116](https://github.com/duketopceo/kurultai/issues/116))
- [x] O3 proposal + approval queue ([#313](https://github.com/duketopceo/kurultai/pull/313))
- [x] Interactive knowledge graph view in Brain UI ([#117](https://github.com/duketopceo/kurultai/issues/117))
- [x] Exact atom provenance schema v18 + Foundry-inspired governance plan ([#559](https://github.com/duketopceo/kurultai/pull/559))
- [x] Ontology class tree counts and pending proposals queue UI fix ([#564](https://github.com/duketopceo/kurultai/pull/564))

### Open work

| Item | Status | Issues |
|------|--------|--------|
| Business/ops dashboard for analytics and operational controls | Open | [#138](https://github.com/duketopceo/kurultai/issues/138) |
| Atlas object class registry + corpus stats API, projection views (strata/domains/timeline/attention) | Open | [#128](https://github.com/duketopceo/kurultai/issues/128) · [#129](https://github.com/duketopceo/kurultai/issues/129) |
| Governance: claim-level permissions and versioned/git-backed knowledge definitions | Open | [#188](https://github.com/duketopceo/kurultai/issues/188) · [#119](https://github.com/duketopceo/kurultai/issues/119) |
| Multi-hop graph-augmented retrieval and better citations | Open | [#120](https://github.com/duketopceo/kurultai/issues/120) |

**Exit criteria:** ontology mode browses a typed hierarchy on a real (non-empty) brain; every ontology write is human-decided; multi-hop `ask` answers cite through entities/links.

## Cross-cutting

| Item | Status | Issues |
|------|--------|--------|
| Hosted API access: Cloudflare service token and stale token audit | Open | [#333](https://github.com/duketopceo/kurultai/issues/333) |

## Non-goals / deferred

- **Multi-tenant SaaS** for many unrelated orgs on one Kurultai-operated platform — explicitly rejected.
- **Password/session hub accounts** — v1 is per-device API keys (+ verified CF Access JWT for humans).
- **Tier-gated UI redesign** — out of scope; Brain doctrine unchanged.
- **Replacing `.kurultai` export/import** — stays for offline solo; hub supersedes only shared tiers.
- Year-2 deferrals (managed cloud, centralized marketplace, mobile, HIPAA/FedRAMP, learning-to-rank, v2 graph queries) — see [`YEAR-1-MILESTONES.md`](docs/plans/YEAR-1-MILESTONES.md).
