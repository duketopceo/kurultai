---
title: Hot cache file and search/recall hard abstain - Plan
type: feat
date: 2026-12-27
artifact_contract: ce-unified-plan/v1
artifact_readiness: implementation-ready
product_contract_source: ce-plan-bootstrap
execution: code
depth: deep
---

# Hot cache file and search/recall hard abstain - Plan

## Goal Capsule

- **Objective:** agents start a session with a tiny, cited, always-loadable slice of the brain, and `search` / `recall` refuse to return weak top-k matches when nothing clears a relevance floor.
- **Means:** a sweep-refreshed `hot-cache.md` next to the store, plus a mode-aware relevance floor on the existing hybrid pipeline, wired through CLI, HTTP, and MCP.
- **Authority:** Requirements win on behavior. KTDs win on mechanism.
- **Execution profile:** sequential units U1–U8. Rust core plus docs, skill, and acceptance tests. No Brain UI work.
- **Stop conditions:** stop if the cache would ingest itself, leak quarantine or cross-scope atoms, or if the floor would require an LLM or API key. Stop if HTTP `/api/search` would stop returning a JSON array (`src/eval/mod.rs` deserializes that array).
- **Product Contract preservation:** bootstrapped in this plan from the 2026-12-27 request. No upstream brainstorm.

---

## Product Contract

### Summary

Two complementary retrieval changes. First, `kurultai sweep` writes a compact markdown hot cache of high-value trusted facts, each line cited, so an agent can load a small session brief and drill in with `cite`, `recall`, or `search`. Second, `search` and `recall` gain the same honesty `ask` already has via `src/query/gaps.rs`: when no candidate is relevant enough, they return an empty set plus an explicit abstain status instead of the nearest weak matches.

### Problem Frame

Agents either dump too much brain into context or start cold and guess. Separately, hybrid retrieval always returns the top-k of whatever ranked, even when FTS matched nothing useful and sqlite-vec returned distant neighbors. `ask` already names gaps after retrieval. `search` and `recall` still hand those weak hits to the caller. RRF scores on `SearchResult.score` are rank contributions (`1/(60+rank)`), and `src/query/hybrid.rs` drops the per-arm FTS and vector scores at fusion, so a cutoff on the public score would be meaningless. The reranker reorders ids and leaves `score` unchanged.

### Actors

- A1. Human operator running CLI `search`, `sweep`, and `cache`.
- A2. Coding agent using MCP `search`, `recall`, `cite`, and the portable skill.
- A3. HTTP client, including `kurultai eval`, which posts to `/api/search` and expects a JSON array of hits.
- A4. Hub caller whose reads are already filtered by `SearchFilter` (team lane, provenance scope).

### Requirements

- R1. Sweep emits and refreshes a compact markdown hot cache of high-value, frequently used, or recently active facts: preferences, decisions, and active project context.
- R2. Every fact line in the cache carries a provenance citation (atom id plus `source` / `source_id`) so a caller can drill deeper with `cite`, `recall`, or `search`.
- R3. The cache is strictly token-budgeted. Generation never writes a file over the configured budget.
- R4. The cache includes only `trusted` atoms. Quarantine never appears. Visibility follows the same read filter as default search: solo installs stay on the local store; hub generation never copies `personal` atoms into a shared cache and never mixes team lanes.
- R5. Cache generation works with no LLM and no API key. Optional LLM refinement runs only when a live synthesizer is configured, and a failed refine keeps the deterministic file.
- R6. The cache file lives outside every enabled source `root_path`, so markdown ingest and the daemon watcher cannot re-index it.
- R7. `kurultai init --agent` (cursor, claude, codex, hermes) and `skills/kurultai-brain/SKILL.md` tell the agent where the cache is and that it must stay small. They do not paste the cache body into MCP config or skill text.
- R8. `search` and `recall` apply a relevance floor on CLI (search), HTTP (`/api/search`, `/api/recall`), and MCP (`search`, `recall`). There is no CLI `recall` today; adding one is out of scope.
- R9. The floor decision is defined separately for FTS-only (`NullEmbedder`), hybrid, and reranked modes. It does not treat `SearchResult.score` (RRF plus boosts) as a probability.
- R10. When no candidate clears the floor, the caller receives an empty result set and an explicit abstain status and reason. Weak top-k matches are omitted.
- R11. A caller can opt out and receive today's raw top-k (`raw` / `--raw`).
- R12. Default HTTP `/api/search` and `/api/recall` bodies stay JSON arrays so existing clients and `src/eval/mod.rs` keep working. Abstain metadata travels beside the array (headers, and a second MCP content block, matching the existing degraded-arm pattern).
- R13. Floor and cache honor existing trust-lane, quarantine opt-in, noisy-source sequester (`pond`), project scope on recall, supersede defaults, hub `SearchFilter::admits`, and provenance scope.
- R14. `ask` keeps its current gap report. This plan does not make `ask` hard-abstain.

### Key Flows

- F1. Nightly or manual sweep finishes consolidation, then rebuilds the hot cache from trusted, in-scope atoms and writes it atomically under the token budget.
- F2. An agent session reads the cache (file path from the skill, or MCP `hot_cache`), then calls `cite` / `search` / `recall` for any line that needs depth.
- F3. A `search` or `recall` query whose candidates all fail the floor returns `[]` plus abstain status `below_floor`. The same query with `raw` returns the previous top-k.
- F4. A query with zero store hits still returns `[]`. Status distinguishes `no_coverage` from `below_floor` from a degraded arm.

### Acceptance Examples

- AE1. After sweep on a trusted fixture corpus with no API key, the cache file exists, every fact line cites an atom id, the estimated token count is within budget, and no quarantine atom id appears.
- AE2. A cache line citing `source` + `source_id` can be fetched with MCP `cite` and returns that atom's excerpt.
- AE3. FTS-only search for a nonsense query that still produces weak vectorless FTS noise, or a query whose hits fail the lexical floor, returns abstain with empty hits. The same query with raw returns the unfiltered top-k.
- AE4. Hybrid mode: a query whose nearest vectors all sit beyond the distance ceiling, and whose FTS arm is empty, abstains. A query with a close vector neighbor or a solid FTS hit returns those hits.
- AE5. With a live reranker, search and recall still drop candidates that fail the arm-evidence floor. Rerank may change order. It cannot add an id or keep a below-floor hit. `NullReranker` uses the same gate. `ask` on the same query still returns an answer plus gaps.
- AE6. HTTP `/api/search` and `/api/recall` without `envelope` still return a JSON array. On abstain the array is empty and response headers carry status and reason. `envelope=true` returns `{status, reason, results, degraded}`.
- AE7. MCP `search` / `recall` keep the first content block as a JSON array. On abstain a second text block carries `{status, reason}`.
- AE8. A hub team caller never receives another team's atoms or `personal` atoms in search, recall, or a hub-generated cache. Solo cache contains only atoms the default trusted search filter would return.
- AE9. `include_quarantine=true` may return quarantine hits that clear the floor. The default cache and default search still exclude them.
- AE10. Placing the cache path under an enabled markdown `root_path` is rejected at generation time. The default path is the store directory, which connectors do not walk.

### Scope Boundaries

In scope: hot cache generation and refresh, CLI read/refresh, MCP read tool, skill and init pointers, relevance floor for search and recall on CLI/HTTP/MCP, config, tests, FEATURE_MATRIX rows.

Out of scope: Brain UI, Redis L2 (#112), changing `ask` into a hard abstain, a new CLI `recall` command, learning-to-rank, writing the cache into agent rule files, auto-injecting the cache into every MCP tool response.

#### Deferred to Follow-Up Work

- Hard abstain on `ask` synthesis (today `ask` still answers and lists `gaps`).
- Golden-set queries labeled for abstain, beyond a small fixture slice in this plan.
- Per-project cache files. Recall stays project-scoped at query time; the v1 cache is one file per store (plus hub lane files if KTD8 requires them).
- Postgres hub FTS score parity beyond applying the same floor interface. Solo SQLite is the default path.

#### Outside this product's identity

- Shipping a hosted multi-tenant memory SaaS.
- Requiring an embedding or chat API key for search, recall, or cache generation.

---

## Planning Contract

### Key Technical Decisions

- KTD1. **Cache path is the store directory, never a source root.** Default file: sibling of `store.db` (for the documented default, `~/.local/share/kurultai/<env>/hot-cache.md`). `[storage].path` already points at `store.db` (`src/config/mod.rs`). Markdown ingest walks `root_path` through `walk_dump_files` in `src/ingest/dump.rs` and skips hidden directories, so a visible `hot-cache.md` under `Documents/kurultai` would be indexed. Generation refuses a resolved path that sits under any enabled source root. Governs R6, AE10.
- KTD2. **Sweep refreshes the cache; a small `cache` command reads or rebuilds it.** `kurultai sweep` already runs consolidation and is invoked from CLI and from the daemon after nightly full sync (`src/sweep.rs`, `src/daemon/mod.rs`). Add cache rebuild as the last sweep step. `--dry-run` reports the would-be line count and token estimate and writes nothing. `--no-cache` skips the write. `kurultai cache` prints the current file; `kurultai cache --refresh` rebuilds without the rest of sweep. A separate top-level command keeps `sweep --dry-run` honest and gives agents a print path that does not mutate the store. Governs R1.
- KTD3. **Deterministic selection, cited lines, hard budget.** Candidates are trusted, non-superseded, non-noisy (`DEFAULT_NOISY_SOURCES` in `src/mcp/brain.rs`) atoms that are hot under `TierPolicy` (`src/memory/tier.rs`: recent `last_accessed_at` or recent `indexed_at`), plus trusted atoms tagged or titled as preferences or decisions, plus ontology instances of seeded class Decision when that link exists. Rank by hotness, then `last_accessed_at`, then stable atom id. Each output line is one fact (title plus a short summary clipped like `AgentAtomView`) and ends with `cite:<atom_id> <source>/<source_id>`. Budget default: 800 tokens, estimated as `ceil(chars/4)` so the path needs no tokenizer crate and no API key. Drop lowest-ranked lines until the estimate fits. Config: `[cache] enabled`, `max_tokens`, `path` override. Governs R2, R3, R5.
- KTD4. **Optional LLM refine is off unless `Synthesizer::is_live()` and `[cache] llm_refine` is true.** Refine may rewrite wording. It must keep one citation per fact line and must re-check the token budget. Any error, timeout, or budget miss keeps the deterministic file. `ExtractiveSynthesizer` is not live (`src/synthesize/mod.rs`), so a no-key install never calls a model. Embedder liveness is unrelated: a key can enable synthesis while search stays FTS-only, and the reverse is not assumed. Governs R5.
- KTD5. **Agents are pointed at the cache; the cache is not pasted into context.** `kurultai init --agent` today only writes MCP server stanzas (`src/mcp/init.rs`). Keep that. Extend the init walkthrough and `skills/kurultai-brain/SKILL.md` with: load `hot_cache` (MCP) or the printed file path once per session; treat it as a brief; drill in with `cite` / `search` / `recall`; do not reload the whole brain. Add MCP tool `hot_cache` (read-only, returns the budgeted markdown plus `generated_at` and `token_estimate`) so stdio and HTTP MCP agents that cannot read the host filesystem still get the brief. Do not add the cache body to tool descriptions. Governs R7.
- KTD6. **Keep per-arm evidence; do not threshold RRF scores.** Today `fts_search_ids` returns a transformed BM25 (`1/(1+|bm25|)` on SQLite) and `vector_search_ids` returns `1/(1+distance)`, then `fuse_rrf_ids` ignores those scores (`src/query/rrf.rs`). Carry the arm scores on an internal candidate record through fusion. Public `SearchResult.score` stays the ranking score so existing rank order and clients stay stable. Governs R9.
- KTD7. **Floor is a per-candidate gate on search and recall only.** `hybrid_search_outcome` is shared by `ask` and `who_knows` through `hybrid_hits_filtered` (`src/mcp/brain.rs`). The floor must not run inside that shared function, or `ask` would hard-abstain and violate R14. Apply the gate in `search_scoped_hub_ctx`, `search_with_filter` (CLI `--as-of` / `--include-superseded`), and `recall_for_agent_ctx`, after hub admit, markdown context expand, and `apply_retrieval_policy`. A candidate survives when at least one live arm clears its floor. Arm evidence travels with the hit through rerank, because rerank only reorders ids.
  - FTS-only (`NullEmbedder`, vector arm skipped and not degraded): keep the hit only when it has an FTS arm score and salient-term coverage. Coverage reuses the tokenizer idea in `src/query/gaps.rs` (length ≥ 4, stopwords dropped): the hit's title, tags, and excerpt must contain at least one salient query term, or every salient term when the query has two or fewer salient terms. FTS MATCH is already an AND of sanitized tokens (`sanitize_fts_query` in `src/store/mod.rs`), so the extra coverage check catches short accidental matches after policy filtering.
  - Hybrid: a candidate survives if its FTS arm clears the FTS rule, or its vector distance is at or under `max_vector_distance`. Distance is recovered from the stored vector score (`distance = 1/score - 1`). A vector-only neighbor beyond the ceiling is dropped even if RRF ranked it first.
  - Reranked: rerank still runs on the fused list inside `hybrid_search_outcome`. The search/recall gate then drops failures using the preserved arm evidence. The reranker returns ids, not scores (`src/rerank/mod.rs`), and `apply_rerank_order` does not change `score`, so the gate never reads the public score and never lets rerank add an id. `NullReranker` skips the rerank branch; the same gate still runs.
  - Expanded markdown neighbors that lack arm scores survive only when they pass salient-term coverage. Otherwise they are dropped with the weak hits.
  - Degraded FTS with a live vector arm: vector rule only, and the abstain reason may be `below_floor` with `degraded` still reported. Both arms failed: empty results, status `degraded`, not a silent miss.
  - If retrieval policy removes every remaining hit, status is `no_coverage`, not `below_floor`.
  Default `max_vector_distance` is a conservative starting value recorded in config comments. U3 calibrates it on `evals/golden.json` (the `kurultai eval` default) plus the new abstain fixtures. CI eval fixtures under `tests/fixtures/evals/golden.json` stay the ranking suite and are not the calibration corpus. Governs R8, R9, R10, R14, AE3, AE4, AE5.
- KTD8. **Cache visibility matches the generator's read lane.** Solo sweep uses `SearchFilter::trusted(true)` with no hub team, which is today's local search. A hub daemon sweep writes one cache per team lane the hub serves, containing only atoms `SearchFilter::admits` would return for that lane, and never `personal`. If hub sweep cannot name the lanes safely, hub cache generation stays off and solo generation still ships. Personal atoms never enter a shared file. Governs R4, R13, AE8.
- KTD9. **Abstain is additive on the wire.** `/api/search` and `/api/recall` keep JSON array bodies (`degraded_response` in `src/http/mod.rs`). Add headers `X-Kurultai-Search-Status` (`ok` | `abstain`) and `X-Kurultai-Abstain-Reason` (`below_floor` | `no_coverage` | `degraded`). `envelope=true` (query or body) returns an object. MCP keeps the first text block as the array; on abstain it appends a second block, the same shape as today's empty `degraded` note. CLI `search` prints a single abstain line and a non-zero-but-documented exit only when `--strict` is set; default exit stays 0 so scripts that treat empty search as success keep working. `raw` skips the floor. Eval keeps posting the default body and therefore sees arrays; ranking metrics use `raw` or accept abstain as zero hits, and the eval client is updated in the same unit that changes search so a default-on floor cannot break `kurultai eval`. Governs R11, R12, AE6, AE7.
- KTD10. **Floor defaults on; `ask` is unchanged.** Search and recall are the surfaces that currently return weak top-k. `ask` already exposes `Answer.gaps` from `analyze_gaps`. Changing ask would alter synthesis and eval ask scores. Governs R14.

### High-Level Technical Design

Cache refresh sits after the existing sweep, and never writes into a watched source tree.

```mermaid
flowchart LR
  sweep[kurultai sweep or daemon nightly] --> consolidate[dedupe prune census]
  consolidate --> select[trusted hot and decision atoms]
  select --> budget[cite lines and token budget]
  budget --> file[hot-cache.md beside store.db]
  file --> skill[skill and init pointer]
  file --> mcp[MCP hot_cache]
  skill --> agent[agent session brief]
  mcp --> agent
  agent --> drill[cite search recall]
```

Relevance floor uses arm evidence, then ranks survivors with the existing RRF order.

```mermaid
flowchart TD
  q[query] --> arms[FTS arm and optional vector arm]
  arms --> evidence[keep per-arm scores]
  evidence --> fuse[RRF plus soft-label and quality boost]
  fuse --> rerank[optional rerank reorders ids]
  rerank --> policy[hub admit, context expand, retrieval policy]
  policy --> gate{search or recall, floor on, raw false}
  gate -->|no| topk[return top-k]
  gate -->|yes| pred{mode predicate on preserved arm evidence}
  pred -->|FTS-only| fts[FTS score plus salient-term coverage]
  pred -->|hybrid or reranked| hyb[FTS rule or vector distance ceiling]
  fts --> any{any survivor}
  hyb --> any
  any -->|yes| hits[return survivors in current rank order]
  any -->|no| abs[empty set plus abstain status]
```

| Mode | Embedder | Reranker | Floor inputs |
|---|---|---|---|
| FTS-only | `NullEmbedder` | `NullReranker` | FTS arm score, salient-term coverage |
| Hybrid | live embedder | `NullReranker` | FTS rule or vector distance |
| Reranked | live embedder | live reranker | same gate after rerank, using preserved arm evidence |
| Degraded vector | live embedder, vector failed | any | FTS rule only; report `degraded` |

### Assumptions

- Headless planning: the request already fixed the two features, trusted-only cache, provenance on every line, FTS-first operation, and abstain on search and recall. Those are settled.
- Token estimate `ceil(chars/4)` is good enough for a hard cap. A real tokenizer can replace the estimator later without changing the file format.
- Default floor-on is the requested product behavior. The compatibility valve is `raw`, stable array bodies, and headers.
- `ceil` budget and default 800 tokens are starting defaults for Luke to change in config, not calibrated constants.
- Solo `SearchFilter` does not hide `team` / `company` atoms today (`CONCEPTS.md` visibility scope). The cache follows that same solo rule. Hub filtering is the boundary that must not leak.
- CLI search has no `--include-quarantine` today. The floor applies to the hits CLI search already returns. Quarantine opt-in stays on HTTP and MCP.
- Exact `max_vector_distance` cannot be honestly fixed without a calibration run. The predicate is fixed; the number is an implementation calibration with a documented default.

### Sequencing

U1 then U2 then U3 (floor needs evidence, then surfaces). U4 then U5 then U6 (cache file, then sweep/CLI, then agent pointers). U7 can start after U3. U8 lands docs and matrix after behavior exists. U4 does not depend on the floor.

### System-Wide Impact

- **Agents:** fewer junk excerpts; a new optional brief. Skill text must say abstain means "the brain has nothing solid," not "retry with a broader dump."
- **Eval:** `/api/search` array contract stays. Default-on floor can change Recall@k on weak golden queries. U3 updates the eval client and records the metric delta.
- **Hub operators:** cache files are per lane or disabled. A shared file of personal atoms would be a scope bug.
- **Operators without keys:** both features work. Status output should mention cache path and whether the floor is on.

---

## Implementation Units

### U1. Preserve per-arm retrieval evidence

- **Goal:** fusion and rerank keep the FTS and vector arm scores the floor will need.
- **Requirements:** R9 (KTD6).
- **Dependencies:** none.
- **Files:** `src/query/hybrid.rs`, `src/query/rrf.rs`, `src/query/mod.rs`, `src/types.rs`, `src/store/mod.rs`, `src/store/postgres.rs`, `tests/retrieval_hybrid.rs`.
- **Approach:**
  1. Extend the internal fused candidate with optional FTS arm score and optional vector arm score, copied from the store tuples before RRF discards them.
  2. Keep `SearchResult.score` as the public ranking score.
  3. Thread the evidence through `hybrid_search_outcome` and `hybrid_hits_outcome` so search and recall can read it after boosts, rerank, hub admit, and markdown expand. Do not apply the floor in this unit.
  4. Postgres `fts_search_ids` already returns `ts_rank`. Store that arm score on the same internal field; do not compare it numerically to SQLite BM25 transforms.
- **Patterns to follow:** `HybridOutcome` already carries `degraded` beside results. Evidence stays beside results the same way, without changing the HTTP array shape.
- **Test scenarios:**
  - FTS-only fixture: every hit records an FTS arm score and no vector arm score.
  - Hybrid fixture with a live stub embedder: a dual-matched id records both arm scores; a vector-only id records only the vector score.
  - Rerank reorder leaves arm scores attached to the same atom ids.
  - Public `SearchResult.score` ordering matches today's RRF plus boost behavior on the existing hybrid tests.
- **Verification:** existing `tests/retrieval_hybrid.rs` still passes, and new assertions show arm scores survive fusion.

### U2. Relevance floor engine

- **Goal:** a pure, deterministic gate that drops candidates below the mode-specific floor.
- **Requirements:** R8, R9, R10, R13 (KTD7, KTD10).
- **Dependencies:** U1.
- **Files:** `src/query/floor.rs` (new, tests in the same module), `src/query/mod.rs`, `src/query/gaps.rs`, `src/config/file.rs`, `src/config/loader.rs`, `src/config/mod.rs`, `config.example.toml`.
- **Approach:**
  1. Add `apply_relevance_floor(query, candidates, mode, config) -> FloorOutcome` with status `ok` or `abstain` and reason `below_floor`, `no_coverage`, or `degraded`.
  2. Reuse salient-term extraction from gap analysis rather than inventing a second tokenizer. Export a narrow helper from `src/query/gaps.rs` if needed.
  3. Config `[retrieval] floor_enabled` default true, `max_vector_distance`, and FTS coverage rule as in KTD7.
  4. Empty candidate list with healthy arms is `no_coverage`. Non-empty list that the gate clears to empty is `below_floor`.
  5. `raw` is not handled here; callers skip the gate.
- **Execution note:** implement the gate test-first against fixtures for FTS-only, hybrid, and reranked candidate lists, including a vector-only neighbor beyond the ceiling.
- **Test scenarios:**
  - FTS-only: a hit whose excerpt shares a salient term survives; a hit with no salient-term overlap is dropped.
  - FTS-only nonsense query with zero candidates yields `no_coverage`.
  - Hybrid: vector distance under the ceiling survives with empty FTS; distance over the ceiling is dropped.
  - Hybrid: FTS survivor is kept even when its vector distance is missing.
  - Reranked list: a below-floor id is dropped even if rerank placed it first; an above-floor id keeps its rerank order relative to other survivors.
  - Quarantine atom is irrelevant to the gate itself; callers still filter lane before the gate.
  - `floor_enabled = false` returns the input list unchanged.
- **Verification:** unit tests cover the three modes and the abstain reasons without HTTP or MCP.

### U3. Wire floor through search and recall surfaces

- **Goal:** CLI search, HTTP search/recall, and MCP search/recall abstain by default and honor `raw`.
- **Requirements:** R8, R10, R11, R12, R13 (KTD7, KTD9).
- **Dependencies:** U2.
- **Files:** `src/mcp/brain.rs`, `src/mcp/server.rs`, `src/http/mod.rs`, `src/main.rs`, `src/eval/mod.rs`, `tests/acceptance_search.rs`, `tests/acceptance_http.rs`, `tests/acceptance_mcp.rs`, `tests/acceptance_hub_rbac.rs`, `tests/evals_search.rs`.
- **Approach:**
  1. Apply the floor in `BrainService` after `apply_retrieval_policy` on `search_scoped_hub_ctx`, `search_with_filter`, and `recall_for_agent_ctx`. CLI default search uses `search_views` → `search_scoped_hub_ctx`. CLI `--as-of` / `--include-superseded` uses `search_with_filter`. Both must abstain. Do not put the gate inside shared `hybrid_search_outcome`, because `ask` and `who_knows` call that path.
  2. Return status beside hits from those methods. Do not `touch_access` for candidates the floor dropped.
  3. CLI `search`: add `--raw` and `--strict`. On abstain, print status and reason, and print no hit lines.
  4. HTTP: add `raw` and `envelope` on `SearchQuery`, `SearchBody`, and `RecallBody`. Keep array responses by default. Set the new headers on every search/recall response.
  5. MCP: add `raw` to `search` and `recall` schemas. On abstain, append the status block. Update tool descriptions in one sentence.
  6. Eval client: keep deserializing an array from the default `/api/search` body. Send `raw: true` for ranking metrics so golden Recall@k stays a ranking measure; add one eval assertion that a nonsense query abstains when `raw` is false.
  7. Calibrate `max_vector_distance` on `evals/golden.json` plus fixtures; record the chosen default in config comments. Leave `tests/fixtures/evals/golden.json` as the CI ranking fixture.
- **Patterns to follow:** empty degraded MCP responses already append a second text block and keep the first block as an array (`src/mcp/server.rs`). HTTP already uses `X-Kurultai-Degraded`.
- **Test scenarios:**
  - Covers AE3. FTS-only acceptance search abstains on a below-floor query and returns hits with `raw`.
  - Covers AE4. Hybrid stub: distant-only neighbors abstain; a close neighbor returns.
  - Covers AE5. Live stub reranker cannot keep a floored-out id. The same query through `ask` still returns `Answer.gaps` and does not hard-abstain.
  - CLI `search --as-of` uses the same floor as default `search`.
  - Covers AE6. `/api/search` and `/api/recall` default bodies are arrays; abstain headers are set; `envelope=true` returns the object.
  - Covers AE7. MCP search and recall abstain blocks parse as `{status, reason}`.
  - Covers AE8. Hub team search still cannot see `personal` or another team's atoms, with the floor on.
  - Covers AE9. `include_quarantine=true` can return a quarantine hit that clears the floor; default search cannot.
  - Recall remains project-scoped: a hit from another project never appears, floor on or raw.
  - `kurultai eval` still parses `/api/search` against a local daemon.
  - Pond remains sequestered from unscoped search when the floor is on.
- **Verification:** acceptance tests for search, HTTP, MCP, and hub RBAC pass in FTS-only CI (no API key). Hybrid and rerank cases use stub embedder/reranker already used in retrieval tests.

### U4. Hot cache builder

- **Goal:** build a budgeted, cited markdown cache from the store with no API key.
- **Requirements:** R1, R2, R3, R4, R5, R6 (KTD1, KTD3, KTD4, KTD8).
- **Dependencies:** none.
- **Files:** `src/cache.rs` (new), `src/lib.rs`, `src/config/file.rs`, `src/config/loader.rs`, `config.example.toml`, `src/cache.rs` tests.
- **Approach:**
  1. Select candidates per KTD3 using `TierPolicy` and the trusted search filter.
  2. Render markdown with a short header (`generated_at`, token estimate, scope) and one fact line per atom, each ending with the citation.
  3. Enforce the token budget by dropping from the bottom of the rank list.
  4. Resolve the output path per KTD1 and refuse a path under any enabled source root.
  5. Write via temp file plus rename so readers never see a partial cache.
  6. If llm refine is enabled and `Synthesizer::is_live()`, attempt refine, then re-validate citations and budget.
- **Test scenarios:**
  - Covers AE1. Trusted hot atoms appear; quarantine atoms do not; every fact line contains `cite:` and the atom id; token estimate is ≤ `max_tokens`.
  - A corpus larger than the budget drops lower-ranked lines and stays within budget.
  - Pond atoms are omitted.
  - Superseded atoms are omitted.
  - Path under a configured markdown `root_path` returns an error and writes nothing.
  - Extractive synthesizer (no live model) still writes the deterministic file.
  - Refine stub that returns an over-budget or uncited body is discarded; the deterministic file remains.
  - Hub filter fixture: a team-lane build excludes `personal` atoms and another team's atoms.
- **Verification:** unit tests build a cache from an in-memory store with no network.

### U5. Sweep, daemon, and CLI cache commands

- **Goal:** sweep refreshes the cache; operators can print or rebuild it.
- **Requirements:** R1, R6 (KTD2).
- **Dependencies:** U4.
- **Files:** `src/sweep.rs`, `src/main.rs`, `src/daemon/mod.rs`, `src/sweep.rs` tests, `tests/collections.rs` if sweep integration lives there.
- **Approach:**
  1. After census, call the cache builder unless `--no-cache` or cache disabled.
  2. Dry-run computes the cache report and does not write.
  3. Include cache line count and token estimate in `SweepReport::summary`.
  4. Daemon nightly path already calls `sweep::run`; it picks up the refresh with no new scheduler.
  5. Add `kurultai cache` and `kurultai cache --refresh`.
  6. `status` prints the cache path and whether the file exists.
- **Test scenarios:**
  - Sweep writes the cache file next to a temp store.
  - Sweep `--dry-run` leaves any existing cache file unchanged.
  - Sweep `--no-cache` skips the write and still dedupes.
  - `cache --refresh` rewrites the file after a new trusted atom is indexed.
  - Missing store atoms produce a header-only cache within budget, not a crash.
- **Verification:** sweep unit tests cover write, dry-run, and skip. Daemon wiring is the existing nightly call with the new sweep step covered by the sweep test.

### U6. Agent pointers: init, skill, MCP `hot_cache`

- **Goal:** Cursor, Claude, Codex, and Hermes can find the brief without loading it into every prompt by default from this repo's skill.
- **Requirements:** R7, R2 (KTD5).
- **Dependencies:** U4, U5.
- **Files:** `src/mcp/init.rs`, `src/mcp/server.rs`, `src/http/mcp.rs`, `skills/kurultai-brain/SKILL.md`, `skills/kurultai-brain/README.md`, `docs/AGENT_SETUP_PROMPT.md`, `tests/acceptance_mcp.rs`.
- **Approach:**
  1. Init walkthrough prints the cache path and says to load it once per session.
  2. MCP tool `hot_cache` returns markdown, `generated_at`, and `token_estimate`. Missing file returns an empty brief and a reason, not an error that breaks the session.
  3. HTTP/SSE read-only MCP includes `hot_cache` because it is a read.
  4. Skill: add a short "Session brief" section. Keep the existing search-first loop. State the token budget and the drill-in tools. Do not embed a sample cache full of facts.
  5. Init still writes only MCP stanzas for each agent target.
- **Test scenarios:**
  - MCP `tools/list` includes `hot_cache`.
  - Covers AE2. A cache citation round-trips through `cite`.
  - `hot_cache` before any sweep returns an empty brief with a clear reason.
  - Init walkthrough text names the cache path for `--agent none` and for an MCP target.
  - HTTP MCP read surface allows `hot_cache` and still rejects `remember`.
- **Verification:** MCP acceptance tests cover the new tool. Skill and setup docs name the path and the drill-in tools.

### U7. Abstain and cache isolation fixtures

- **Goal:** lock quarantine, scope, FTS-only, hybrid, and budget gates in acceptance tests.
- **Requirements:** R4, R9, R13 (AE1, AE8, AE9).
- **Dependencies:** U3, U5.
- **Files:** `tests/acceptance_search.rs`, `tests/acceptance_visibility.rs`, `tests/acceptance_hub_rbac.rs`, `tests/acceptance_mcp.rs`, `evals/golden.json` only if a dedicated abstain query is added.
- **Approach:** add fixtures rather than relying on unit tests alone for lane and scope. Keep FTS-only as the default CI mode.
- **Test scenarios:**
  - Cache built from a mixed trusted/quarantine store contains no quarantine citation.
  - Hub recall with floor on cannot return another team's atom.
  - Provenance scope, when enabled, still hides out-of-scope atoms after the floor.
  - Token budget holds when summaries are long: lines clip, then lowest ranks drop.
- **Verification:** the new acceptance tests fail if quarantine or cross-scope text appears in the cache or in default search.

### U8. Docs, matrix, and glossary

- **Goal:** operators and agents can find the new behavior.
- **Requirements:** R7, R12.
- **Dependencies:** U3, U6.
- **Files:** `README.md`, `CONCEPTS.md`, `FEATURE_MATRIX.md`, `CHANGELOG.md`, `config.example.toml`, `docs/AGENT_SETUP_PROMPT.md`.
- **Approach:** document cache path, sweep refresh, `raw`, abstain headers, and FTS-only behavior. Add CONCEPTS entries for hot cache and relevance floor. Add FEATURE_MATRIX rows. No Brain UI copy.
- **Test expectation:** none -- documentation only. Matrix rows point at the acceptance tests from U3 and U7.
- **Verification:** README quick start still shows FTS search with no key, and mentions abstain plus `raw`.

---

## Verification Contract

Implementation gates, run from the repo root:

- `cargo fmt --all -- --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test --locked`
- `python3 scripts/audit-agent-index.py` when docs or indexes change

Behavioral gates:

- FTS-only (`NullEmbedder`, `NullReranker`): cache builds; search and recall abstain or return floored hits; no API key in the environment.
- Hybrid: stub or live embedder; vector distance ceiling drops far neighbors; FTS survivors remain.
- Rerank: stub live reranker reorders only floor survivors.
- Quarantine: default cache and default search omit quarantine; opt-in search may include it.
- Scope: hub RBAC tests stay green with the floor on; cache generation does not write personal atoms into a team file.
- Token budget: generated cache estimate stays ≤ configured `max_tokens` on the long-summary fixture.
- Compatibility: default `/api/search` JSON remains an array; `kurultai eval` parses it.

---

## Definition of Done

- U1–U8 meet their verification notes.
- Every cache fact line cites an atom id and `source` / `source_id`.
- Search and recall abstain with an explicit status on CLI, HTTP, and MCP, and `raw` restores top-k.
- Zero-key FTS-only operation still works for search, recall, and cache generation.
- FEATURE_MATRIX, CONCEPTS, skill, and setup docs describe the shipped behavior.
- No quarantine atom and no cross-scope atom appears in default cache or default retrieval tests.

---

## Risks and counterarguments

| Risk | Why it is real | Mitigation |
|---|---|---|
| Cache staleness | Sweep is nightly or manual. A fact remembered at noon is absent until refresh. | `cache --refresh`; skill says the brief can lag and `search` is authoritative. |
| Context rot | An always-loaded file grows or goes stale and crowds the session. | Hard token budget, cited one-liners, skill says load once and drill in. |
| Over-abstain | Lexical coverage and a tight distance ceiling hide paraphrases in FTS-only mode. | FTS-only cannot see paraphrases today either. `raw` restores top-k. Calibrate the vector ceiling on the golden set. |
| Under-abstain | FTS AND-match can still return incidental keyword hits. | Salient-term coverage on the excerpt. |
| Eval and client breakage | `/api/search` consumers expect an array. | KTD9 keeps the array; headers carry abstain. |
| Scope leak | A single cache file on a hub could mix lanes. | KTD8: per-lane files or hub generation off. |
| BM25 thresholds | Absolute BM25 cutoffs drift by corpus. | Floor uses arm membership, coverage, and vector distance, not a BM25 probability. |
| Strongest counterargument to the cache | Agents already have `search`. A file is another stale copy. | The file is a bounded brief with citations, not a second store. Search remains the drill-in path. |
| Strongest counterargument to default-on abstain | Existing scripts and evals expect top-k even when weak. | `raw`, stable arrays, eval ranking calls send `raw`. |

---

## Open Questions

- Q1. Deferred. Exact default `max_vector_distance` after golden-set calibration. Does not block the predicate design.
- Q2. Deferred. Whether hub cache generation ships in the same change or stays off until lane enumeration is proven. Solo cache does not wait on this.
- Q3. Deferred. Whether CLI `search --strict` should exit non-zero on abstain. Default exit 0 is the compatibility choice.

No blocking open questions. Luke can change the 800-token default and the floor-on default in review; both are config.

---

## Sources and Research

- `src/query/hybrid.rs` — FTS ∥ vector, RRF, soft-label boost, quality boost, optional rerank; arm scores dropped at fusion.
- `src/query/rrf.rs` — `RRF_K = 60`; fusion ignores raw arm scores.
- `src/store/mod.rs` — SQLite `bm25`, transformed arm score, `sanitize_fts_query` AND tokens, vector `1/(1+distance)`.
- `src/store/postgres.rs` — `ts_rank` FTS arm; same fusion contract.
- `src/rerank/mod.rs` — rerank returns ids; `NullReranker` when unconfigured.
- `src/embed/mod.rs` — `NullEmbedder` skips the vector arm without marking degradation.
- `src/query/gaps.rs` — deterministic `ask` gaps: empty, thin, quarantine-only, unmatched salient terms.
- `src/mcp/brain.rs` — `search_scoped_hub_ctx`, `recall_for_agent_ctx`, noisy-source policy, `touch_access`.
- `src/mcp/server.rs` — MCP `search` / `recall` schemas; empty degraded second content block.
- `src/http/mod.rs` — `/api/search`, `/api/recall`, `degraded_response` JSON arrays.
- `src/eval/mod.rs` — eval deserializes `/api/search` as an array of hits.
- `src/sweep.rs`, `src/daemon/mod.rs` — sweep steps and nightly invocation.
- `src/mcp/init.rs` — `init --agent` writes MCP stanzas only.
- `skills/kurultai-brain/SKILL.md` — search-first agent loop; no session brief today.
- `src/memory/tier.rs` — hot if accessed within `hot_access_days` or indexed within `hot_index_hours`.
- `CONCEPTS.md` — FTS-first, NullEmbedder, NullReranker, RRF, trust lane, visibility scope, AgentAtomView.
- `docs/solutions/architecture-patterns/fts-first-null-embedder-no-zero-vectors.md`
- `docs/solutions/architecture-patterns/trust-lanes-quality-gate.md`
- Prior plan `docs/plans/2026-10-01-001-feat-competitive-feature-sweep-plan.md` — gap-aware ask and nightly sweep, both shipped.
