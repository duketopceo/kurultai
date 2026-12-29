---
index: kurultai/v1
folder: src/mcp
parent: src/INDEX.md
updated: 2026-12-29
version: 14
---

# `src/mcp`

**Does:** MCP stdio + broker stdio relay + agent init
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`brain.rs`](brain.rs) | BrainService implementing AgentRead; `ask_with_web` ephemeral web augmentation + Jev sufficiency gate | `src/activity` · `src/brain` · `src/embed` · `src/eval` · `src/web` | `src/daemon/mod.rs` · `src/doctor.rs` · `src/http/mcp.rs` · `src/http/mod.rs` · `src/mcp/server.rs` | 2026-12-29 | 15 | 2026-12-29 batched markdown neighbor expansion; one post-expansion hub lane filter · 2026-12-28 noisy sources excluded in search predicates; policy results widen to exact limit · 2026-12-27 `reconcile_overview` (#607) |
| [`broker_stdio.rs`](broker_stdio.rs) | `mcp --broker` stdio↔broker relay: frames → `POST /mcp` with `X-Kurultai-Session` | `src/mcp/server.rs` · `reqwest` | `src/main.rs` | 2026-09-30 | 1 | 2026-09-30 added — agent lane holds no upstream credentials (plan 2026-09-28-001 U3) |
| [`init.rs`](init.rs) | kurultai init --agent cursor/claude/codex/hermes | `src/config` · `src/error` | `src/daemon/mod.rs` · `src/doctor.rs` · `src/http/mcp.rs` · `src/http/mod.rs` · `src/mcp/server.rs` | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`interface.rs`](interface.rs) | AgentRead trait | `src/synthesize` · `src/types` | `src/daemon/mod.rs` · `src/doctor.rs` · `src/http/mcp.rs` · `src/http/mod.rs` · `src/mcp/server.rs` | 2026-07-23 | 1 | 2026-08-16 indexed (v1 seed) |
| [`mod.rs`](mod.rs) | MCP module: stdio server + init wiring | — | `src/daemon/mod.rs` · `src/doctor.rs` · `src/http/mcp.rs` · `src/http/mod.rs` · `src/mcp/server.rs` | 2026-12-25 | 2 | 2026-12-25 drop `run_stdio` re-export · 2026-08-16 indexed (v1 seed) |
| [`server.rs`](server.rs) | MCP tool dispatch (search, ask, ontology_*, hey_*, collection_*, row_upsert); frame/error/response helpers pub(crate) for broker_stdio | `src/collections` · `src/error` · `src/mcp` · `src/ontology` · `src/project` · `src/write_policy` | `src/daemon/mod.rs` · `src/doctor.rs` · `src/http/mcp.rs` · `src/http/mod.rs` · `src/mcp/broker_stdio.rs` | 2026-12-25 | 11 | 2026-12-25 remove unused `run_stdio` · 2026-12-25 seat ontology promotes honour the proposal blocklist · 2026-12-25 proposals are attributed to the seat label and codename; stdio keeps the `mcp:` prefix |

## Recent

- 2026-12-29 — `brain.rs`: batched markdown neighbor expansion with one post-expansion hub lane filter (U6)
- 2026-12-28 — `brain.rs`: push noisy-source exclusions into store search; widen policy searches until exact limit or exhaustion
- 2026-12-27 — reconcile surface: per-source mode, dry run, archive commands, status (#607 U5)
- 2026-12-25 — `brain.rs`: remembered vectors record their model (#622)
- 2026-12-25 — dead code: unused `run_stdio`, `get_in_scope`, `with_noisy_sources` removed
- 2026-12-25 — with `provenance_scope` on, by-id reads and writes, neighbor text, ontology listings, collection rows and activity follow the seat scope
- 2026-12-25 — `brain.rs`: carry loaded config
- 2026-12-25 — `brain.rs`: `cite_scoped` picks the caller's team row (#115)
- 2026-12-25 — `brain.rs`: `*_outcome` variants of search views and recall carry `degraded` · `server.rs`: empty search/recall adds a `{"degraded":[...]}` content block
- 2026-12-25 — #115: ask multi-hop second pass no longer searches unscoped (cross-team leak); lane post-filter on every hit; scoped recall/cite helpers
- 2026-12-25 — `brain.rs`: atom list takes the hub team scope
- 2026-12-22 — `server.rs`: `collection_list` + `collection_query` (read-only) and `row_upsert` tools for typed collections U1

- 2026-09-30 — `broker_stdio.rs` (U3): `mcp --broker` relays JSON-RPC frames to the device broker `POST /mcp` with `X-Kurultai-Session`; `server.rs` frame helpers → pub(crate)
- 2026-09-17 — `brain.rs`: `ask_with_web` + `with_web_searcher`/`with_judge` — Perplexity augmentation behind sufficiency gate
- 2026-09-15 — `brain.rs`: `BrainService.tier_policy` + `with_tier_policy`; tier calls use configured policy (#325)
- 2026-09-11 — `ontology_propose`/`ontology_proposals` tools: agents submit drafts, humans decide via REST/UI (#118)
- 2026-09-04 — `server.rs` adds `hey_threads/read/poll` tools and read-only tool list
- 2026-08-16 — indexed this folder (v1 seed)
