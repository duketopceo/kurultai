---
index: kurultai/v1
folder: docs
parent: INDEX.md
updated: 2026-12-30
version: 27
---

# `docs`

**Does:** Product + agent docs
**Up:** [`INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../docs/agent-index.md)

## Children

- [`agent-zero/`](agent-zero/INDEX.md) — v1 Agent Zero issue pack (historical)
- [`archive/`](archive/INDEX.md) — Historical reports (superseded)
- [`brainstorms/`](brainstorms/INDEX.md) — Requirements / research notes
- [`design/`](design/INDEX.md) — UI/UX rebuild definitions + research bases (plan 2026-09-25-001)
- [`deploy/`](deploy/INDEX.md) — Hub / Railway operator recipes
- [`eval/`](eval/INDEX.md) — Eval notes
- [`ideas/`](ideas/INDEX.md) — Parked ideas
- [`research/`](research/INDEX.md) — Landscape research (agent-memory systems)
- [`plans/`](plans/INDEX.md) — LFG plans and work-order packs (live queue: phase-6-next)
- [`residual-review-findings/`](residual-review-findings/INDEX.md) — Review residual records
- [`screenshots/`](screenshots/INDEX.md) — Visual captures referenced by docs/PRs
- [`solutions/`](solutions/INDEX.md) — Documented past solutions

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`AGENT_CONNECTION_PROMPT.md`](AGENT_CONNECTION_PROMPT.md) | Copy-paste agent prompt for reading/writing the Kurultai brain (local MCP + hosted instances) | — | — | 2026-12-28 | 4 | 2026-12-28 fix routes, body fields and `login` flags; drop a nonexistent CLI command · 2026-11-09 notes the in-app Connect an agent panel · 2026-10-06 §B corrected: seat-token bearer on /mcp grants full write surface, `api-*` hostnames bearer-only |
| [`self-host.md`](self-host.md) | One-page self-host guide: Docker, TLS/tunnels, embeddings, backup, upgrade | `docker-compose.yml` | — | 2026-12-25 | 2 | 2026-12-25 who may approve `kurultai connect` · 2026-11-07 added |
| [`deploy.md`](deploy.md) | Hosted deploy flow: topology, redeploy, health, backup, rollback | `deploy/server-001/` | — | 2026-12-25 | 4 | 2026-12-25 issued hub keys cannot remember (#115) · 2026-12-25 who may approve devices and who may write · 2026-12-25 who may `POST /api/remember` on shared instances |
| [`AGENT_SETUP_PROMPT.md`](AGENT_SETUP_PROMPT.md) | Copy-paste agent setup prompt | — | 2026-12-29 | 3 | 2026-12-29 install tag v0.8.0 · 2 | 2026-10-19 install tag v0.4.0 → v0.7.0 · 2026-08-16 indexed (v1 seed) |
| [`PROJECT_SCOPING.md`](PROJECT_SCOPING.md) | Project scoping notes | — | — | 2026-08-14 | 1 | 2026-08-16 indexed (v1 seed) |
| [`agent-index.md`](agent-index.md) | Agent INDEX.md schema, skip list, update ritual | — | — | 2026-08-16 | 1 | 2026-08-16 indexed (v1 seed) |
| [`connectors-structured.md`](connectors-structured.md) | Structured connector contract: atoms plus typed objects and edges, catalog format, validation and limits | `src/connectors` · `src/pipeline` | `tests/structured_source.rs` | 2026-12-30 | 1 | 2026-12-30 added (#133) |
| [`crew-instance-node3.md`](crew-instance-node3.md) | Crew instance notes | — | — | 2026-12-25 | 2 | 2026-12-25 drop references to removed Rust functions · 2026-08-16 indexed (v1 seed) |
| [`mac-dev.md`](mac-dev.md) | macOS dev setup | — | 2026-12-29 | 3 | 2026-12-29 install tag v0.8.0 · 2 | 2026-10-19 install tag v0.4.1 → v0.7.0 · 2026-08-16 indexed (v1 seed) |
| [`multi-user-kurultai.md`](multi-user-kurultai.md) | Multi-user / hub product notes | — | — | 2026-12-25 | 7 | 2026-12-25 list scan cap and status allowlist (#606) · 2026-12-25 hub team read scoping (#606) · 2026-12-25 hub keys cannot remember; activity refused; MCP shared secret is operator-only (#115) |
| [`upstream-inspiration.md`](upstream-inspiration.md) | Upstream inspiration notes | — | — | 2026-07-21 | 1 | 2026-08-16 indexed (v1 seed) |
| [`keep-receipts.md`](keep-receipts.md) | Keep Receipts integration: tombstone receipt sync into `context_tombstone`, privacy contract, restore second hop | — | `src/receipts.rs` · `src/http/collections.rs` | 2026-12-27 | 1 | 2026-12-27 added |
| [`openrouter-connect.md`](openrouter-connect.md) | OpenRouter Connect: CLI, hosted flow, key storage, expiry handling | — | `src/openrouter_connect.rs` | 2026-11-07 | 2 | 2026-11-07 browser flow via @openrouter/sdk · 2026-11-07 added |
| [`provenance-scope-audit.md`](provenance-scope-audit.md) | Operator dry-run: `kurultai provenance scope-audit` before enabling provenance scope on a DB copy | `src/provenance/audit.rs` | `src/main.rs` | 2026-12-17 | 1 | 2026-12-17 added for Foundry-inspired scope ship |

## Recent

- 2026-12-30 — `connectors-structured.md`: structured source contract, catalog adapter, atoms vs objects guidance (#133)
- 2026-12-29 — `archive/INSTALL_REPORT.md`: current-release pointer → v0.8.0
- 2026-12-29 — `plans/phase-6-next-work-orders.md`: current release → v0.8.0
- 2026-12-29 — `AGENT_SETUP_PROMPT.md` + `mac-dev.md`: cargo install tags → v0.8.0
- 2026-12-28 — `AGENT_CONNECTION_PROMPT.md`: stale route, field and command references fixed
- 2026-12-27 — plans/ added hot cache and search/recall hard abstain plan
- 2026-12-27 — `keep-receipts.md` added: tombstone receipt sync + privacy contract
- 2026-12-27 — deleted-file reconcile, off by default (#607)
- 2026-12-27 — duplicate handling for pending and superseded rows (#607 U2)
- 2026-12-27 — `plans/`: scan manifest plan (#607)
- 2026-12-25 — `multi-user-kurultai.md`: scan cap, status allowlist (#606)
- 2026-12-25 — `multi-user-kurultai.md`: hub team read scoping (#606)
- 2026-12-25 — dead code: removed-function references and broken links fixed
- 2026-12-25 — design system: self-hosted fonts, one token set, shared components
- 2026-12-25 — settings page, settings API, agent access controls (PR2)
- 2026-12-25 — `deploy.md`: issued hub keys cannot remember (#115)
- 2026-12-25 — `multi-user-kurultai.md`: hub key limits and the MCP shared secret (#115)
- 2026-12-25 — `multi-user-kurultai.md`: hub keys are refused on collections routes (#115)
- 2026-12-25 — `multi-user-kurultai.md`: Hub RBAC role table corrected (#115)
- 2026-12-25 — `deploy.md`, `self-host.md`: who may approve devices
- 2026-12-25 — `deploy.md`: who may `POST /api/remember` on shared instances
- 2026-12-22 — MCP OAuth server (`feat/mcp-oauth`): per-approver seats, stable grace refresh, DCR cap eviction, Cursor callback
- 2026-12-17 — `provenance-scope-audit.md`: scope visibility dry-run guide
- 2026-11-09 — `AGENT_CONNECTION_PROMPT.md`: points to the Connect an agent panel
- 2026-11-07 — new `archive/` for root-level historical reports
- 2026-10-19 — `AGENT_SETUP_PROMPT.md` + `mac-dev.md`: cargo install tag refs bumped v0.4.x → v0.7.0 (stale since release)
- 2026-10-05 — plans/ added 2026-10-05-001 program roadmap plan (U1-U21, plan classification)
- 2026-09-30 — plans/ added 2026-09-30-001 load + chaos harness plan (scripts/hammer.mjs + tests/chaos.rs); hosted write-hammer evidence: ~133 wps, zero errors
- 2026-10-06 — `AGENT_CONNECTION_PROMPT.md`: remote MCP section documents seat-token write surface + api-* hostnames
- 2026-09-29 — `AGENT_CONNECTION_PROMPT.md` added: agent connect prompt ported from the archived private repo
- 2026-09-19 — `brainstorms/` connect-flow requirements doc
- 2026-09-12 — plans/ added 2026-09-12-001 Brain neuron-motif visual language plan (first-principles derivation)
- 2026-09-05 — plans/ added 002 Brain 0→100 showcase + A2A chatboard plan
- 2026-09-03 — `docs/plans/2026-09-03-001-feat-agent-message-board-plan.md` added
- 2026-09-01 — v0.5.0 Team released; queue and Year-1 milestones marked shipped
- 2026-09-01 — HUB-5 ✅ (#250) · HUB-6 ✅; final stretch to v0.5.0 plan added
- 2026-08-29 — `deploy/` HUB-3 Railway recipe; multi-user hosted-hub row
- 2026-08-16 — `agent-index.md` protocol for the repo-wide map
