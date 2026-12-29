---
index: kurultai/v1
folder: docs/plans
parent: docs/INDEX.md
updated: 2026-12-29
version: 23
---

# `docs/plans`

**Does:** LFG plans and work-order packs (live queue: phase-6-next)
**Up:** [`docs/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`2026-12-27-001-feat-hot-cache-hard-abstain-plan.md`](2026-12-27-001-feat-hot-cache-hard-abstain-plan.md) | Plan: sweep-built cited hot cache and search/recall relevance floor | `CONCEPTS.md` · `src/query` · `src/sweep.rs` | `src/mcp` · `src/http` · `skills/kurultai-brain` | 2026-12-27 | 1 | 2026-12-27 add |
| [`2026-12-27-004-feat-reconcile-surface-plan.md`](2026-12-27-004-feat-reconcile-surface-plan.md) | U5 of deleted-file reconcile: per-source mode, dry run, mass-delete flag, archive CLI, status | #607 | `src/app` · `src/pipeline` · `src/store` · `src/http` | 2026-12-27 | 1 | 2026-12-27 add |
| [`2026-12-27-003-feat-reconcile-deletions-plan.md`](2026-12-27-003-feat-reconcile-deletions-plan.md) | U3 of deleted-file reconcile: capped mark, 24h purge to archive, restore; off by default | #607 | `src/pipeline` · `src/store` · `src/quality` | 2026-12-27 | 1 | 2026-12-27 add |
| [`2026-12-27-002-feat-dedupe-pending-plan.md`](2026-12-27-002-feat-dedupe-pending-plan.md) | U2 of deleted-file reconcile: pending-removal table and one deterministic keeper per content hash | #607 | `src/store` · `src/quality` · `src/pipeline` | 2026-12-27 | 1 | 2026-12-27 add |
| [`2026-12-27-001-feat-scan-manifest-plan.md`](2026-12-27-001-feat-scan-manifest-plan.md) | U1 of deleted-file reconcile: folder scans report present and skipped paths plus root identity | #607 | `src/connectors` · `src/pipeline` · `src/store` | 2026-12-27 | 1 | 2026-12-27 add |
| [`2026-12-25-002-feat-design-system-plan.md`](2026-12-25-002-feat-design-system-plan.md) | PR4 of 4: self-hosted fonts, one token set, shared components, legacy fixes | — | `website/src` · `docs/design` | 2026-12-25 | 1 | 2026-12-25 add |
| [`2026-12-24-001-chore-deps-consolidate-plan.md`](2026-12-24-001-chore-deps-consolidate-plan.md) | Clear audit failures, consolidate dependency bumps, group weekly Dependabot PRs | — | Cargo · website · web · launch · .github | 2026-12-24 | 1 | 2026-12-24 add |
| [`2026-12-22-001-feat-notion-appflowy-into-kurultai-plan.md`](2026-12-22-001-feat-notion-appflowy-into-kurultai-plan.md) | Notion/AppFlowy features into typed kurultai collections, then deprecate both silos (U1 typed collections core shipped in #576) | Notion + AppFlowy exports (U2) | src/store · src/http · src/mcp · website/src | 2026-12-22 | 1 | 2026-12-22 add |
| [`2026-12-22-002-feat-mcp-oauth-plan.md`](2026-12-22-002-feat-mcp-oauth-plan.md) | OAuth 2.1 sign-in for MCP agents: no manual token minting (U1-U6 first PR) | MCP authorization spec | src/http/oauth · src/store · src/http/mcp.rs | 2026-12-22 | 1 | 2026-12-22 indexed |
| [`2026-12-23-001-chore-scrub-personal-data-plan.md`](2026-12-23-001-chore-scrub-personal-data-plan.md) | Scrub personal and infra identifiers from the public tree; deploy IDs move to host `.env` | — | `deploy/server-001` · docs · tests | 2026-12-23 | 1 | 2026-12-23 add |
| [`2026-12-25-001-feat-ontology-auto-classify-plan.md`](2026-12-25-001-feat-ontology-auto-classify-plan.md) | PR3 of 4: ontology auto-classification at index time, instance names and relations | — | `src/ontology` · `src/pipeline` · `website/src` · `ui/` | 2026-12-25 | 1 | 2026-12-25 add |
| [`2026-12-24-2358-fix-ui-pages-work-plan.md`](2026-12-24-2358-fix-ui-pages-work-plan.md) | PR1 of 4: make every non-brain UI page work on real data; CF admin writes; repo allowlist | — | `src/http` · `src/store` · `website/src` · `ui/` | 2026-12-24 | 1 | 2026-12-24 add |
| [`2026-12-16-001-feat-foundry-inspired-governance-provenance-plan.md`](2026-12-16-001-feat-foundry-inspired-governance-provenance-plan.md) | Foundry-inspired (no dep): provenance v18/19, remember lineage, device+agent scope flag, `propose_memory_link` | Luke decisions 2026-12-16 · O3 | `src/provenance` · `src/ontology` · `src/http` · `src/mcp` | 2026-12-16 | 2 | 2026-12-16 owner decisions + ship 2 slices |
| [`2026-10-07-001-feat-multi-vector-late-interaction-embed-plan.md`](2026-10-07-001-feat-multi-vector-late-interaction-embed-plan.md) | Late-interaction rerank lane for `pplx-embed-v2-late` (ColBERT, 128-dim/token, MaxSim): `MultiVectorEmbedder` trait, `atoms_multivec` sidecar table (schema v18), fastembed/`http` backends, dense+late blend rerank — dense v1 primary untouched | #424 | src/embed · src/store · src/search · evals | 2026-10-07 | 1 | HF pplx-embed-v2 drop → plan |
| [`2026-10-10-001-docs-program-overlay-plan.md`](2026-10-10-001-docs-program-overlay-plan.md) | Overlay on PR #420: difficulty/feasibility/simpler alternative per unit, new units U22-U28, embed_dim owner decision | PR #420 roadmap plan | ROADMAP.md | 2026-10-10 | 1 | 2026-10-10 created (repo program) |
| [`2026-10-06-001-feat-agent-shared-brain-wiring-plan.md`](2026-10-06-001-feat-agent-shared-brain-wiring-plan.md) | Remote shared-brain wiring: per-codename seat tokens over `api-*` hostnames, omaseal pickup, `instance_id` via `X-Kurultai-Chat`, shared_write containment | private agents-repo bridge | deploy · docs · ~/.config/kurultai | 2026-10-06 | 1 | session plan → implementation |
| [`2026-10-05-001-docs-program-roadmap-plan.md`](2026-10-05-001-docs-program-roadmap-plan.md) | Full program roadmap: verified current state, Now/Next/Later units U1-U21 linking child plans, classification of all dated plans (done/active/stale/superseded) | `ROADMAP.md` · merged PRs · open issues | `ROADMAP.md` · `docs/plans/` · `plans/` | 2026-10-05 | 1 | 2026-10-05 created (docs only) |
| [`2026-10-02-001-feat-supersede-bitemporal-plan.md`](2026-10-02-001-feat-supersede-bitemporal-plan.md) | Supersede/bi-temporal-lite (sweep U4): `supersedes:` frontmatter, `superseded_at/by` cols (schema v17), `--as-of`/`--include-superseded` on search+ask | 2026-10-01-001 | src/store · src/ontology · src/pipeline · src/ingest · src/main | 2026-10-02 | 1 | implemented same-day |
| [`2026-10-01-001-feat-competitive-feature-sweep-plan.md`](2026-10-01-001-feat-competitive-feature-sweep-plan.md) | Competitor sweep (gbrain/OpenViking/agent-memory lane): U1 pplx-embed backend, U2 gap-aware ask, U3 zero-LLM edge extraction, U4 supersede/bi-temporal-lite, U5 nightly consolidation sweep | competitor scan 2026-10-01 | src/embed · src/mcp · src/pipeline · src/store | 2026-10-04 | 2 | 2026-10-04 marked ✅ complete (all units merged) ·2026-10-01 research → feature plans |
| [`2026-09-30-001-feat-load-chaos-harness-plan.md`](2026-09-30-001-feat-load-chaos-harness-plan.md) | Repeatable load/chaos suite: `scripts/hammer.mjs` (read ramp, adversarial search, write races, soak) + Rust `tests/chaos.rs` (kill mid-write, disk pressure, cold start) + MCP stdio lane | — | scripts · tests | 2026-09-30 | 1 | hammer session → implementation-ready plan |
| [`2026-09-28-001-feat-device-broker-agent-onboarding-plan.md`](2026-09-28-001-feat-device-broker-agent-onboarding-plan.md) | Device broker: local daemon holds one upstream session; agents board with per-chat minted keys; full MCP proxy via RemoteBrainService | `docs/brainstorms/2026-09-28` | src/broker · src/mcp · src/http · src/mcp/init | 2026-09-28 | 1 | ce-brainstorm → ce-plan, decisions D1–D6 |
| [`2026-09-14-001-feat-ontology-flowsint-board-plan.md`](2026-09-14-001-feat-ontology-flowsint-board-plan.md) | Flowsint-style 2D board (`@xyflow/react`) replaces 3D ontology layout; human write lane for entity/link | #316 · O1 shipped | website/src · src/http | 2026-09-14 | 1 | session decisions → implementation-ready plan |
| [`2026-09-20-001-feat-wave-h-serve-path-plan.md`](2026-09-20-001-feat-wave-h-serve-path-plan.md) | Wave H phase plan: watcher floor + client perf telemetry first, then #325/#324/#323/#326 sequencing | #102 · #323–#326 | src/metrics · src/daemon · src/http · website/src | 2026-09-20 | 1 | instrument-before-optimize ordering |
| [`2026-09-25-001-feat-ui-ux-teardown-rebuild-plan.md`](2026-09-25-001-feat-ui-ux-teardown-rebuild-plan.md) | UI/UX teardown + rebuild: definitions doc → research (ThreeUI/VoltOps/bolt.new) → batch Kimi/GPT design gen → stitched `ui-next` parallel app → local preview → tagged cutover | user direction thread | website/src · docs/design · design-lab · ui | 2026-09-25 | 1 | Brain concept kept; frontend-only; no data/API loss |
| [`2026-09-16-001-feat-hey-admin-kanban-plan.md`](2026-09-16-001-feat-hey-admin-kanban-plan.md) | Hey admin lane (CF Access email + PATCH/DELETE), kanban view, lower-UI spacing, hosted redeploy (#331) | #331 | src/http · src/store · website/src · deploy | 2026-09-16 | 1 | knowledge.shippedit.dev rebuild slice |
| [`2026-09-17-001-feat-retrieval-evals-harness-plan.md`](2026-09-17-001-feat-retrieval-evals-harness-plan.md) | Retrieval evals: golden set + `kurultai eval` HTTP runner, Jev judge (OpenRouter decisions), opt-in `ask --web` Perplexity augmentation | — | evals · src/eval · src/web · src/mcp · tests | 2026-09-17 | 1 | next phase: retrieval quality |
| [`2026-09-15-002-feat-declarative-tier-policy-plan.md`](2026-09-15-002-feat-declarative-tier-policy-plan.md) | Declarative `[tiers]` rules: TierRule + classify_atom + config wiring (#325) | #325 | src/memory · src/config · src/mcp | 2026-09-15 | 1 | Wave H serve-path (CobbleDB-inspired) |
| [`2026-09-15-001-feat-ontology-board-delete-plan.md`](2026-09-15-001-feat-ontology-board-delete-plan.md) | Board v2: delete entities/links — store cascade, DELETE routes, edge/node menus | #320 | src/store · src/http · website/src | 2026-09-15 | 1 | follow-up slice to #316 |
| [`2026-09-12-001-feat-brain-neuron-motif-plan.md`](2026-09-12-001-feat-brain-neuron-motif-plan.md) | Brain neuron-motif visual language — soma + dendrite corona + traveling spikes; first-principles derivation; visual-only scope | fix/brain-cortex-doctrine baseline | website/src/brain | 2026-09-12 | 1 | ce-plan implementation-ready |
| [`2026-09-04-001-feat-dogfood-retrieval-board-ui-plan.md`](2026-09-04-001-feat-dogfood-retrieval-board-ui-plan.md) | Dogfood: pond sequester + hey board MCP/REST slice + non-Brain UI | — | — | 2026-09-04 | 1 | LFG implementation-ready |
| [`2026-09-05-002-feat-brain-first-principles-astra-plan.md`](2026-09-05-002-feat-brain-first-principles-astra-plan.md) | Brain 0→100 showcase + A2A chatboard (Astra-executed); adjacent to 001 | 2026-09-05-001 | website/src | 2026-09-05 | 1 | ce-plan implementation-ready |
| [`2026-09-03-001-feat-agent-message-board-plan.md`](2026-09-03-001-feat-agent-message-board-plan.md) | Agent message board requirements (hey.md) — full v1; slice in 2026-09-04 plan | — | — | 2026-09-03 | 1 | recovered on dogfood branch |
| [`2026-09-01-002-chore-v050-debloat-gated-auto-plan.md`](2026-09-01-002-chore-v050-debloat-gated-auto-plan.md) | v0.5.0 debloat: drop stub connectors, gated-auto auth nits (issued-key count in listen decision, `/api/open` gate) | — | src/connectors · src/http · src/main | 2026-09-01 | 1 | debloat chore plan |
| [`2026-07-21-001-feat-search-retrieval-rrf-plan.md`](2026-07-21-001-feat-search-retrieval-rrf-plan.md) | Search Retrieval RRF Diamond - Plan | — | — | 2026-07-21 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-21-002-feat-phase2-testing-gates-plan.md`](2026-07-21-002-feat-phase2-testing-gates-plan.md) | Phase 2 Testing Work Orders - Plan | — | — | 2026-07-24 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-23-001-chore-phase2-closeout-plan.md`](2026-07-23-001-chore-phase2-closeout-plan.md) | Phase 2 Closeout - Plan | — | — | 2026-07-24 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-23-001-feat-phase-3-synthesis-interface-plan.md`](2026-07-23-001-feat-phase-3-synthesis-interface-plan.md) | feat: Phase 3 Synthesis & Interface | — | — | 2026-07-23 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-23-002-chore-phase1-lfg-closeout-plan.md`](2026-07-23-002-chore-phase1-lfg-closeout-plan.md) | Phase 1 LFG Closeout - Plan | — | — | 2026-07-24 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-24-001-feat-phase-4-pond-dayflow-connectors-plan.md`](2026-07-24-001-feat-phase-4-pond-dayflow-connectors-plan.md) | feat: Phase 4 Pond + Dayflow connectors | — | — | 2026-07-24 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-25-001-feat-phase-4-github-connector-plan.md`](2026-07-25-001-feat-phase-4-github-connector-plan.md) | feat: Phase 4 GitHub filesystem code connector | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-25-002-chore-phase4-lfg-closeout-plan.md`](2026-07-25-002-chore-phase4-lfg-closeout-plan.md) | Phase 4 LFG Closeout - Plan | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-25-003-feat-phase-5-daemon-poll-plan.md`](2026-07-25-003-feat-phase-5-daemon-poll-plan.md) | feat: Phase 5 daemon background poll loop | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-25-004-feat-phase-5-notify-watch-plan.md`](2026-07-25-004-feat-phase-5-notify-watch-plan.md) | feat: Phase 5 notify filesystem watch | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-25-005-feat-v1-personal-installer-plan.md`](2026-07-25-005-feat-v1-personal-installer-plan.md) | feat: v1 personal agent installer (#72) | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-25-006-feat-v1-agent-zero-batch-plan.md`](2026-07-25-006-feat-v1-agent-zero-batch-plan.md) | feat: v1 Agent Zero batch (#72–#76) | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-25-007-chore-readme-install-cleanup-plan.md`](2026-07-25-007-chore-readme-install-cleanup-plan.md) | chore: clean terminal install + README redesign | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-25-008-fix-pr77-coderabbit-followup-plan.md`](2026-07-25-008-fix-pr77-coderabbit-followup-plan.md) | fix: PR #77 remaining CodeRabbit follow-up | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-25-009-feat-phase-5-local-embeddings-plan.md`](2026-07-25-009-feat-phase-5-local-embeddings-plan.md) | feat: Phase 5 local embeddings (fastembed/ONNX) | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-25-009-feat-web-github-login-multiuser-plan.md`](2026-07-25-009-feat-web-github-login-multiuser-plan.md) | feat: web GitHub login + multi-user single Kurultai model | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-25-010-feat-phase5-multi-agent-mcp-init-plan.md`](2026-07-25-010-feat-phase5-multi-agent-mcp-init-plan.md) | feat: Phase 5 multi-agent MCP init (Cursor / Claude Code / Codex) | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-25-011-feat-quality-labeling-trust-lanes-plan.md`](2026-07-25-011-feat-quality-labeling-trust-lanes-plan.md) | feat: Quality labeling bar with trust lanes (trusted vs quarantine) | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-26-001-feat-website-wow-brain-hermes-mcp-plan.md`](2026-07-26-001-feat-website-wow-brain-hermes-mcp-plan.md) | feat: website wow-brain + Simple/Technical toggle + Hermes MCP/SKILL | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-26-002-chore-phase5-lfg-closeout-plan.md`](2026-07-26-002-chore-phase5-lfg-closeout-plan.md) | Phase 4 Residual + Phase 5 LFG Closeout - Plan | — | — | 2026-07-26 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-26-002-feat-v0.3.0-unification-plan.md`](2026-07-26-002-feat-v0.3.0-unification-plan.md) | feat: v0.3.0 production unification — DB, backend, and unified UI | — | — | 2026-07-26 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-26-003-chore-phase5-milestone-finish-plan.md`](2026-07-26-003-chore-phase5-milestone-finish-plan.md) | Phase 5 Milestone Finish - Plan | — | — | 2026-07-26 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-26-003-chore-pr-window-cleanup-followup-plan.md`](2026-07-26-003-chore-pr-window-cleanup-followup-plan.md) | chore: Jul 25–26 PR window cleanup + review leftovers | — | — | 2026-07-26 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-26-003-feat-phase-6-yurt-terminal-art-plan.md`](2026-07-26-003-feat-phase-6-yurt-terminal-art-plan.md) | feat: Phase 6 first slice — Yurt terminal art + Launch signal | — | — | 2026-07-26 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-29-001-feat-kurultai-export-import-plan.md`](2026-07-29-001-feat-kurultai-export-import-plan.md) | Kurultai Export Import Pack - Plan | — | — | 2026-07-29 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-29-002-feat-brain-solar-layout-plan.md`](2026-07-29-002-feat-brain-solar-layout-plan.md) | feat: Brain memories solar-system layout toggle | — | — | 2026-07-29 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-29-003-feat-brain-electric-pulse-plan.md`](2026-07-29-003-feat-brain-electric-pulse-plan.md) | feat: Brain electric pulse (soft orbs + synapse zap + hover arc) | — | — | 2026-07-29 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-30-001-chore-phase6-next-work-orders-plan.md`](2026-07-30-001-chore-phase6-next-work-orders-plan.md) | chore: Phase 6 next work orders (post–v0.4.0) | — | — | 2026-08-01 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-30-002-feat-phase6-mcp-http-sse-plan.md`](2026-07-30-002-feat-phase6-mcp-http-sse-plan.md) | feat: Phase 6 — MCP over HTTP/SSE for remote agents | — | — | 2026-08-01 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-30-003-feat-phase6-metrics-thin-plan.md`](2026-07-30-003-feat-phase6-metrics-thin-plan.md) | Phase 6 P6-2 — Built-in metrics (thin slice) | — | — | 2026-08-01 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-31-001-feat-phase6-soft-labels-plan.md`](2026-07-31-001-feat-phase6-soft-labels-plan.md) | Phase 6 P6-3 — Soft multi-label scores (thin slice) | — | — | 2026-08-01 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-07-31-002-chore-phase6-atlas-gaps-plan.md`](2026-07-31-002-chore-phase6-atlas-gaps-plan.md) | chore: Phase 6 atlas / ontology / connector gap work orders | — | — | 2026-08-01 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-08-08-001-chore-cleanup-v030-branches-plan.md`](2026-08-08-001-chore-cleanup-v030-branches-plan.md) | Plan: Clean up stale v0.3.0 feature branches and worktrees | — | — | 2026-08-08 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-08-12-001-chore-phase6-next-queue-plan.md`](2026-08-12-001-chore-phase6-next-queue-plan.md) | chore: Phase 6 next queue — Wave B complete + Tiered Hub plans | — | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-08-12-001-feat-company-brain-hub-plan.md`](2026-08-12-001-feat-company-brain-hub-plan.md) | feat: Company brain hub — beat-live, then Postgres scopes, then Workers | — | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-08-12-001-feat-nimrod-shared-brain-path-plan.md`](2026-08-12-001-feat-nimrod-shared-brain-path-plan.md) | feat: Nimrod shared brain path — hub kernel around Kurultai retrieval | — | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-08-12-002-feat-config-not-code-adapters-plan.md`](2026-08-12-002-feat-config-not-code-adapters-plan.md) | feat: Config-not-code adapters (inbox, loopback ingest, folder format parity) | — | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-08-12-002-feat-gbrain-patterns-rust-port-plan.md`](2026-08-12-002-feat-gbrain-patterns-rust-port-plan.md) | feat: GBrain design patterns → Kurultai (Rust approach port) | — | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-08-12-002-feat-tiered-access-atom-scope-plan.md`](2026-08-12-002-feat-tiered-access-atom-scope-plan.md) | feat: Tiered access — atom visibility scope (HUB-1) | — | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-08-12-003-feat-rival-gbrain-hub-plan.md`](2026-08-12-003-feat-rival-gbrain-hub-plan.md) | Rival GBrain under company constraints | — | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-08-13-001-feat-solo-docs-ondevice-setup-plan.md`](2026-08-13-001-feat-solo-docs-ondevice-setup-plan.md) | feat: solo on-device docs setup (`init --docs`) | — | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-08-13-002-feat-v041-production-release-plan.md`](2026-08-13-002-feat-v041-production-release-plan.md) | feat: v0.4.1 production release prep | — | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-08-13-003-feat-hub2-postgres-store-plan.md`](2026-08-13-003-feat-hub2-postgres-store-plan.md) | feat: Postgres+pgvector Store for shared hub (HUB-2) | — | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-08-13-004-feat-brain-shape-algorithmic-ontology-plan.md`](2026-08-13-004-feat-brain-shape-algorithmic-ontology-plan.md) | feat: brain-shape FDG + algorithmic ontology | — | — | 2026-08-16 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-11-07-001-feat-brain-v2-explorable-wireframe-plan.md`](2026-11-07-001-feat-brain-v2-explorable-wireframe-plan.md) | feat: Brain v2 explorable wireframe cortex (tag regions, 50k atoms, path/whats-new) | `website/src/brain/v2/INDEX.md` | — | 2026-11-07 | 1 | 2026-11-07 added |
| [`2026-08-15-000-chore-wave-g-railway-sequence-plan.md`](2026-08-15-000-chore-wave-g-railway-sequence-plan.md) | Wave G sequence — Railway hub, then agent IDs, then desktop wrap | — | — | 2026-08-15 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-08-15-001-feat-hub3-railway-transport-plan.md`](2026-08-15-001-feat-hub3-railway-transport-plan.md) | feat: HUB-3 Railway transport — public/Tailscale bind + Postgres hub daemon | — | — | 2026-08-29 | 2 | 2026-08-29 LFG pin: ship U1–U4 only · 2026-08-16 indexed (v1 seed) |
| [`2026-08-15-002-feat-hub4-agent-ids-write-log-plan.md`](2026-08-15-002-feat-hub4-agent-ids-write-log-plan.md) | feat: HUB-4 agent IDs + write log — issued keys, team_id filter, activity | — | — | 2026-08-15 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-09-01-001-chore-final-stretch-to-v050-team-plan.md`](2026-09-01-001-chore-final-stretch-to-v050-team-plan.md) | chore: Final stretch to v0.5.0 Team — release hardening, queue cleanup, tag `v0.5.0` | — | — | 2026-09-01 | 1 | 2026-09-01 LFG plan: HUB-5 merged, final stretch |
| [`2026-09-05-001-feat-brain-ux-ontology-dashboard-plan.md`](2026-09-05-001-feat-brain-ux-ontology-dashboard-plan.md) | feat: Brain UX — ontology cortex + dashboard rework | — | — | 2026-09-05 | 1 | 2026-09-05 ce-plan: 1A/2A/3B product layer on Aug 13 foundation |
| [`2026-08-15-003-feat-desktop-brain-ui-wrap-plan.md`](2026-08-15-003-feat-desktop-brain-ui-wrap-plan.md) | feat: desktop Brain UI wrap — thin Tauri window over /ui/ | — | — | 2026-08-15 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-08-16-001-chore-agent-repo-index-plan.md`](2026-08-16-001-chore-agent-repo-index-plan.md) | chore: hierarchical agent INDEX.md tree | — | — | 2026-08-16 | 1 | 2026-08-16 indexed (v1 seed) |
| [`YEAR-1-MILESTONES.md`](YEAR-1-MILESTONES.md) | Kurultai Year 1 Milestones & Work Orders | — | — | 2026-09-01 | 2 | 2026-09-01 v0.5.0 shipped · 2026-08-16 indexed (v1 seed) |
| [`phase-1-closeout.md`](phase-1-closeout.md) | Phase 1 closeout — tracker hygiene | — | — | 2026-07-24 | 1 | 2026-08-16 indexed (v1 seed) |
| [`phase-1-complete.md`](phase-1-complete.md) | Phase 1 complete — wrap-up | — | — | 2026-07-24 | 1 | 2026-08-16 indexed (v1 seed) |
| [`phase-1-work-orders.md`](phase-1-work-orders.md) | CE Plan: Phase 1 Work Orders | — | — | 2026-07-21 | 1 | 2026-08-16 indexed (v1 seed) |
| [`phase-2-closeout-work-orders.md`](phase-2-closeout-work-orders.md) | CE Plan: Phase 2 Closeout Work Orders | — | — | 2026-07-24 | 1 | 2026-08-16 indexed (v1 seed) |
| [`phase-2-closeout.md`](phase-2-closeout.md) | Phase 2 closeout — tracker hygiene | — | — | 2026-07-24 | 1 | 2026-08-16 indexed (v1 seed) |
| [`phase-2-complete.md`](phase-2-complete.md) | Phase 2 complete — wrap-up | — | — | 2026-07-24 | 1 | 2026-08-16 indexed (v1 seed) |
| [`phase-2-graph-orchestration.md`](phase-2-graph-orchestration.md) | Phase 2 note: Graph orchestration (not linear agent chains) | — | — | 2026-07-21 | 1 | 2026-08-16 indexed (v1 seed) |
| [`phase-2-testing-work-orders.md`](phase-2-testing-work-orders.md) | CE Plan: Phase 2 Testing Work Orders | — | — | 2026-07-24 | 1 | 2026-08-16 indexed (v1 seed) |
| [`phase-4-closeout.md`](phase-4-closeout.md) | Phase 4 closeout — tracker hygiene | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`phase-4-complete.md`](phase-4-complete.md) | Phase 4 complete — wrap-up | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`phase-5-closeout.md`](phase-5-closeout.md) | Phase 5 closeout — tracker hygiene | — | — | 2026-07-26 | 1 | 2026-08-16 indexed (v1 seed) |
| [`phase-5-complete.md`](phase-5-complete.md) | Phase 5 complete — wrap-up | — | — | 2026-07-26 | 1 | 2026-08-16 indexed (v1 seed) |
| [`phase-6-atlas-gaps.md`](phase-6-atlas-gaps.md) | Phase 6 — Ontology / Atlas / connector gaps | — | — | 2026-08-13 | 1 | 2026-08-16 indexed (v1 seed) |
| [`phase-7-competitive-sweep-complete.md`](phase-7-competitive-sweep-complete.md) | Competitive sweep complete — wrap-up (U1–U5 merged) | — | — | 2026-10-04 | 1 | 2026-10-04 added |
| [`phase-6-next-work-orders.md`](phase-6-next-work-orders.md) | Phase 6 — next work orders (post–Wave B) | — | 2026-12-29 | 8 | 2026-12-29 current release → v0.8.0 · 7 | 2026-09-15 Wave H serve-path milestone (#323-#326) + board v2 shipped · 2026-09-14 Slice C renderer replaced: Flowsint 2D board (#316) · 2026-09-01 v0.5.0 released; next LFG v0.6.0+ |
| [`phase-6-work-orders.md`](phase-6-work-orders.md) | Phase 6 — work orders (post–v0.4.0) | — | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`2026-09-28-001-feat-device-broker-agent-onboarding-plan.md`](2026-09-28-001-feat-device-broker-agent-onboarding-plan.md) | Device broker + per-chat minted agent keys (local broker holds upstream session; agents board over loopback) | — | `src/broker` · `src/http/mcp.rs` · `src/mcp` | 2026-09-30 | 1 | U1–U3 implemented 2026-09-30 (daemon + registry + relay + seat auth) |
| [`2026-10-27-001-feat-hub-rbac-search-ask-plan.md`](2026-10-27-001-feat-hub-rbac-search-ask-plan.md) | feat: Hub RBAC on search/ask — roles + lane scoping (slice 1 of #115) | — | — | 2026-10-27 | 1 | 2026-10-27 added |
| [`2026-12-25-001-feat-settings-page-plan.md`](2026-12-25-001-feat-settings-page-plan.md) | Plan: Settings page and agent access controls (PR2) | — | — | 2026-12-25 | 1 | 2026-12-25 added |

## Recent

- 2026-12-29 — `phase-6-next-work-orders.md`: current release → v0.8.0
- 2026-12-27 — hot cache and search/recall hard abstain plan
- 2026-12-27 — `2026-12-27-004`: reconcile surface plan (#607 U5)
- 2026-12-27 — `2026-12-27-002`: duplicate handling plan (#607 U2)
- 2026-12-27 — `2026-12-27-001`: scan manifest plan (#607 U1)
- 2026-12-25 — design system plan
- 2026-12-25 — ontology auto-classify plan
- 2026-12-25 — `2026-12-25-001-feat-settings-page-plan.md` added
- 2026-12-22 — `2026-12-22-001`: Notion/AppFlowy into kurultai typed collections plan indexed (U1 shipped in #576)
- 2026-12-22 — MCP OAuth server (`feat/mcp-oauth`): per-approver seats, stable grace refresh, DCR cap eviction, Cursor callback
- 2026-11-07 — every plan now carries `status:` front matter (`completed` with `merged_prs`, `superseded`, `reference`, or `unverified` where no merged PR was found)
- 2026-10-05 — `2026-10-05-001`: program roadmap plan (U1-U21) classifying every dated plan; `ROADMAP.md` links it first
