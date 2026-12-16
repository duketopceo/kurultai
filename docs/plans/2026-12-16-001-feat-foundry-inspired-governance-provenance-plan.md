---
title: "feat: Foundry-inspired ontology approval, exact provenance, source visibility"
date: 2026-12-16
type: feat
artifact_contract: ce-unified-plan/v1
artifact_readiness: implementation-ready
product_contract_source: legacy-requirements
execution: code
authority: "Luke directive — lightweight Kurultai-native rebuild of three Helix Foundry ideas (Apache 2.0); no Helix dependency or code copy"
depth: standard
origin: "Inspiration: github.com/HelixDB/helix-foundry — proposed ontology + human approval, exact provenance, source-scoped visibility"
status: active
---

# feat: Foundry-inspired ontology approval, exact provenance, source visibility

**Target repo:** `duketopceo/kurultai` (AGPL-3.0, Herzog LLC)  
**Inspiration (not dependency):** [Helix Foundry](https://github.com/HelixDB/helix-foundry) (Apache 2.0) — three product ideas reimplemented in Kurultai's Rust style.

**Stop when:** each idea has a documented data model, enforcement point, and sequenced follow-up ships; ship one slice at a time.

**Do not:** add HelixDB/Foundry crates; copy Foundry source; multi-tenant SaaS; password hub accounts; deploy or infra changes in this program.

---

## Goal capsule

Kurultai already has **O3 ontology proposals** (human decide), **HUB visibility scopes** (`personal` / `team` / `company`), and **write-policy provenance** (`agent_id`, `project_id`, hub write log). This plan closes the gap to Foundry-grade **exact lineage** (device + agent + conversation + message), **source-bound visibility** (work vs personal enclaves), and **richer proposed ontology** (categories/links between memories) — by extending those subsystems, not parallel stores.

---

## Idea 1 — Proposed ontology with human approval

### What exists today

| Area | State |
|------|--------|
| O1 seed | `OntologyEntity`, `OntologyLink`, promote atom→class (`POST /api/ontology/promote`) |
| O3 queue | `OntologyProposal` kinds `promote_atom` / `new_link` / `new_entity`; MCP `ontology_propose` / `ontology_decide`; REST `/api/ontology/proposals*`; Brain review panel ([#313](https://github.com/duketopceo/kurultai/pull/313)) |
| Human lane | Direct `create_entity` / `create_link` for trusted operators ([#316](https://github.com/duketopceo/kurultai/pull/316)) |
| Bulk review | [PR #540](https://github.com/duketopceo/kurultai/pull/540) (bulk approve/reject) — land separately if not on `main` |

### Gap

- Agents cannot yet propose **lightweight category/schema** changes (new classes, typed links between *memories*) as first-class drafts beyond O3's three kinds.
- Approved ontology is not yet tied to **provenance** (who proposed, from which conversation).
- No explicit "publish" gate: approved links are live immediately in store (correct for O1; needs UX + retrieval policy clarity).

### Data model change (follow-up ships)

- Extend `OntologyProposal.payload` (or add kinds) for `propose_class`, `propose_memory_link` (atom↔atom or atom↔entity) without new tables initially.
- Optional `provenance_json` on `ontology_proposals` referencing [`AtomProvenance`](../../src/types.rs) shape (reuse JSON schema).
- `status: pending | approved | rejected` unchanged; apply path only on approve.

### API / MCP

- Existing: `ontology_propose`, `ontology_decide`, list/filter proposals.
- Follow-up: document proposal kinds in MCP schema; Brain bulk actions when #540 merges.

### Approval flow

1. Agent calls `ontology_propose` → row `pending`, **no** entity/link mutation.
2. Human uses Brain panel or `ontology_decide(approve=true)` → `decide_proposal` applies mutation + audit actor.
3. Reject → status only.

### Tests

- Extend `tests/acceptance_ontology.rs` for new kinds.
- Regression: duplicate pending proposal dedupe (existing).

### Sequenced follow-ups (one PR each)

1. **Ship 2** (this program): provenance foundation on atoms.
2. Provenance on `ontology_proposals` + cite in Brain review.
3. `propose_memory_link` kind + zero-LLM extract edges stay `References` until approved.
4. Bulk approve UX + MCP (consume #540).
5. Retrieval: optional `only_approved_ontology` filter on graph/ask (default off).

---

## Idea 2 — Exact provenance

### What exists today

| Area | State |
|------|--------|
| Atom identity | `source`, `source_id`, `metadata` (`source_uri`, `file_path`, …) |
| Write policy | `WriteContext` stamps `agent_id`, `project_id`, `write_transport` ([#221](https://github.com/duketopceo/kurultai/issues/221)) |
| Hub | HUB-4 `hub_activity` + principal `agent_id` on hub writes ([#247](https://github.com/duketopceo/kurultai/pull/247)) |
| Broker | `X-Kurultai-{agent,chat,session,device}` on relayed MCP ([#2026-09-28 plan](2026-09-28-001-feat-device-broker-agent-onboarding-plan.md)) |
| Gaps | No first-class **conversation_id** / **message_id** on atoms; ingest/index paths don't persist broker stamps |

### Gap

Facts cannot be traced to **exact** chat message lineage across MCP, ingest, and connector index paths in one queryable field.

### Data model change

- **`knowledge_atoms.provenance_json`** (schema **v18**), type [`AtomProvenance`](../../src/types.rs):

  | Field | Meaning |
  |-------|---------|
  | `capture_kind` | `legacy` \| `indexed` \| `agent_write` \| `ingest` |
  | `device_id` | Device or broker device stamp |
  | `agent_id` | Writer agent / seat codename |
  | `conversation_id` | Chat/thread (`x-kurultai-chat` / namespace) |
  | `message_id` | Source message (`x-kurultai-message-id`) |
  | `write_transport` | `mcp` \| `http` \| `ingest` \| `index` |
  | `captured_at` | RFC3339 stamp at capture |

- **SQLite:** migration 018 column; v19 enriched legacy backfill. (Note: multi-vector plan draft also mentions v18 — solo SQLite v18/v19 here is **provenance**, not `atoms_multivec`; renumber multivec if both land.)
- **Postgres hub:** `ALTER TABLE … ADD COLUMN IF NOT EXISTS provenance_json` + same backfill.
- **Backward compatible:** empty/missing → `legacy` on migration; upsert preserves provenance when `content_hash` unchanged.

### API / MCP surface

- **This slice:** provenance round-trips on store reads (`GET /api/atoms`, export pack) via `KnowledgeAtom` JSON.
- **Follow-up:** expose subset on `AgentAtomView` / `cite` / `Citation` for agents.

### Enforcement

- **Write time:** `crate::provenance::stamp_atom` / `stamp_indexed` after `WriteContext::stamp` (metadata keys kept for compat).
- **Headers:** `x-kurultai-device`, `x-kurultai-chat`, `x-kurultai-message-id` (+ broker relay).
- **Env:** `KURULTAI_DEVICE_ID` optional on index path.

### Tests

- `src/provenance.rs` unit tests.
- `tests/acceptance_write_policy.rs`: `remember` persists `provenance_json`.
- Store migration opens at v18.

### Sequenced follow-ups

1. ✅ **Ship 1 (landed in companion PR):** column + stamping on remember/ingest/index/MCP HTTP seat path.
2. MCP stdio + `remember` optional `message_id` tool arg.
3. Hub writes copy principal + activity row pointer into provenance.
4. Citation + Brain inspector UI for lineage.
5. Bulk revoke by `provenance.agent_id` + conversation (operator CLI).

---

## Idea 3 — Source-scoped visibility

### What exists today

| Area | State |
|------|--------|
| HUB-1 | `VisibilityScope`: `personal` \| `team` \| `company` on atoms |
| HUB-5 | Per-source `default_visibility_scope` at ingest |
| AE5 | Hub search filters `team` by principal `team_id`; `company` shared |
| Solo | `project_id` metadata namespaces recall ([`SearchFilter.project`](../../src/store/mod.rs)) — hygiene, not crypto isolation |
| Corp tier | `corpus_tier` + `visibility_labels` (KTD15) |

### Gap

Foundry-style rule: **a fact is visible only to agents that can see its source** (e.g. work Slack vs personal notes). Kurultai has coarse scopes and project namespaces but no **`source_grant`** binding agent/seat → allowed `source` (+ optional conversation).

### Data model change (follow-up)

- `source_visibility` table or JSON on `hub_api_keys` / `agent_seats`: `{ allowed_sources: [], allowed_conversations: [] }`.
- Atom field: `source_scope_id` OR derive from `provenance.conversation_id` + configured source registry ([#133](https://github.com/duketopceo/kurultai/issues/133)).
- Default: existing atoms `personal` + full solo access (no behavior change).

### Migration

- No v18 visibility change; defaults unchanged.
- Future migration adds nullable `source_scope_id` with backfill `NULL` (= inherit `visibility` only).

### Enforcement

| Layer | Rule |
|-------|------|
| Ingest | Tag atom with source's default scope (existing HUB-5) + future scope id |
| Search / ask | Extend `SearchFilter` with `visible_sources` from principal; SQL `WHERE source IN (…)` + conversation predicate on `provenance_json` |
| MCP | Filter before RRF merge (fail closed) |

### API / MCP

- Follow-up: `GET /api/hub/me` returns visible source set.
- MCP search/ask inherit hub principal or solo "see all local sources".

### Tests

- Extend `tests/acceptance_visibility.rs` with source-bound fixtures.
- AE5-style: work agent cannot `search` personal `pond` source when scoped.

### Sequenced follow-ups

1. **Ship 2:** provenance `conversation_id` populated (dependency).
2. Config: `sources.<name>.visibility_enclave` in `config.toml`.
3. Hub seat grants + enforce at `PostgresStore` query layer.
4. Solo: optional `KURULTAI_FEATURE_SOURCE_SCOPE` filter using provenance + project.
5. RBAC tie-in ([#115](https://github.com/duketopceo/kurultai/issues/115)).

---

## Cross-cutting: program sequence

| Order | Ship | Status |
|-------|------|--------|
| 1 | Plan + provenance v18/v19 + remember lineage + memory links + scope flag | **this PR** |
| 2 | MCP/cite + Brain inspector expose provenance | next |
| 3 | Hub seat device/agent grants wired into search without env | next |
| 4 | Ontology proposal provenance fields | later |

---

## Verification (program)

- `cargo fmt --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test --locked`
- Note: `main` may fail unrelated clippy in `src/quality/gate.rs` until [PR #546](https://github.com/duketopceo/kurultai/pull/546) merges — do not fix in provenance PRs unless asked.

---

## Owner decisions (Luke, 2026-12-16)

1. **Message ids — both.** Keep `x-kurultai-message-id` (and chat header). Add optional `conversation_id` + `message_id` on MCP `remember`, `POST /api/remember`, and ingest query params. **Explicit params beat headers.**
2. **Visibility v1 — device + agent.** Scope by where a fact came from (provenance `device_id` + `agent_id`), not conversation/source string. Shipped behind `KURULTAI_FEATURE_PROVENANCE_SCOPE` (default off) via `SearchFilter::with_caller_provenance_from_env()`.
3. **Legacy provenance — enrich.** Migration v19 idempotently copies `source`, `source_id`, metadata `agent_id` / `project_id` / `write_transport` into `provenance_json` while keeping `capture_kind: legacy` (SQLite + Postgres).
4. **Ontology — memory links now.** `propose_memory_link` proposal kind + MCP `propose_memory_link` + `POST /api/ontology/proposals/memory-link`; reuse O3 approve/reject; approved links only in `list_ontology_links` (`status = approved`).

## Open questions

_None after owner decisions above. Hub-wide seat grants and MCP `cite` provenance exposure remain sequenced follow-ups._