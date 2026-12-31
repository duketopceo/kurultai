---
index: kurultai/v1
folder: tests
parent: INDEX.md
updated: 2026-12-30
version: 29
---

# `tests`

**Does:** Rust integration + acceptance tests
**Up:** [`INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../docs/agent-index.md)

## Children

- [`fixtures/`](fixtures/INDEX.md) — Ingest corpora (do not add INDEX.md inside vault/code_repo)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`blood_sidecar.rs`](blood_sidecar.rs) | Blood sidecar integration: typed BloodQL, store-backed gate parity, missing binary, feature default | `src/blood_core` · `src/store` · `src/quality` | — | 2026-12-28 | 1 | 2026-12-28 added Phase 2 tests |
| [`blood_sidecar_config.rs`](blood_sidecar_config.rs) | Sidecar timeout env tests: bounded parsing, invalid values, configured timeout enforcement | `src/blood_core` | — | 2026-12-29 | 1 | 2026-12-29 indexed |
| [`blood_sidecar_hardening.rs`](blood_sidecar_hardening.rs) | Sidecar boundary hardening tests: process-group timeout cleanup, invalid binary paths, output/stderr caps | `src/blood_core` | — | 2026-12-29 | 1 | 2026-12-29 indexed |
| [`blood_hook.rs`](blood_hook.rs) | Runtime flag test: gate dispatches to Blood, flag-off and missing-binary fall back to Rust | `src/blood_core` · `src/quality` · `src/store` | — | 2026-12-28 | 1 | 2026-12-28 added runtime hook test |
| [`blood_fts_sidecar.rs`](blood_fts_sidecar.rs) | Runtime FTS sanitizer test: Blood dispatch, validated output, Unicode whitespace, fallbacks | `src/blood_core` · `src/store` | — | 2026-12-28 | 1 | 2026-12-28 added FTS sanitizer runtime test |
| [`blood_rrf_sidecar.rs`](blood_rrf_sidecar.rs) | Runtime RRF fusion test: Blood dispatch, request arm parity, real-binary parity, fallbacks | `src/blood_core` · `src/query` · `src/store` | — | 2026-12-28 | 1 | 2026-12-28 added RRF runtime sidecar test |
| [`blood_ranking_sidecar.rs`](blood_ranking_sidecar.rs) | Runtime ranking tests: soft-label boost, quality boost, and rerank-order dispatch, request shape, real-binary parity, and fallbacks | `src/blood_core` · `src/query` · `src/store` | — | 2026-12-28 | 1 | 2026-12-28 added ranking runtime sidecar test |
| [`blood_reads_cli.rs`](blood_reads_cli.rs) | CLI BloodQL read tests: plans, FTS sanitizer, RRF and ranking log assertions, feature gate and fallback | `src/blood_core` · `src/query` | — | 2026-12-28 | 3 | 2026-12-28 updated CLI read tests for ranking dispatch logging |
| [`blood_reads_http.rs`](blood_reads_http.rs) | HTTP BloodQL read tests: plans, FTS sanitizer, RRF and ranking log assertions, auth gate and fail-closed fallback | `src/blood_core` · `src/http` · `src/query` | — | 2026-12-29 | 4 | 2026-12-29 send hub key on gated legacy read aliases after main sync |
| [`blood_reads_mcp.rs`](blood_reads_mcp.rs) | MCP BloodQL read tests: plans, FTS sanitizer, RRF and ranking log assertions, auth gate and fail-closed fallback | `src/blood_core` · `src/mcp` · `src/query` | — | 2026-12-29 | 4 | 2026-12-29 retain temporary store directory across searches |
| [`reconcile.rs`](reconcile.rs) | Deleted-file reconcile: caps, purge timing, archive restore, renames and duplicates | `src/pipeline` · `src/store` | — | 2026-12-28 | 6 | 2026-12-28 `upsert_changed` written IDs · 2026-12-28 no-write-lock and stale input hash cases (#607) · 2026-12-28 batch chunking and unchanged-atom cases (#607) |
| [`bench_reconcile.rs`](bench_reconcile.rs) | Ignored timing run of full index over a large synthetic source | `src/pipeline` · `src/store` | — | 2026-12-28 | 1 | 2026-12-28 add (#607) |
| [`scan_manifest.rs`](scan_manifest.rs) | Folder scan manifests and root identity, on SQLite and Postgres | `src/connectors` · `src/pipeline` · `src/store` | — | 2026-12-27 | 1 | 2026-12-27 add (#607) |
| [`acceptance_mcp_oauth.rs`](acceptance_mcp_oauth.rs) | Acceptance tests: MCP OAuth discovery, registration, consent, tokens and `/mcp` bearer validation | `src/http/oauth` · `src/store/oauth.rs` | — | 2026-12-22 | 1 | 2026-12-22 indexed |
| [`acceptance_concurrency.rs`](acceptance_concurrency.rs) | Acceptance tests — multi-process SQLite safety (Track A: shared crew brain). | — | — | 2026-08-14 | 1 | 2026-08-16 indexed (v1 seed) |
| [`acceptance_hub_rbac.rs`](acceptance_hub_rbac.rs) | Acceptance tests — hub RBAC roles + lane scoping on search/ask/list/recall/cite (#115). | — | — | 2026-12-25 | 5 | 2026-12-25 status allowlist and absent-atom cases (#606) · 2026-12-25 team read paths: ontology, board, activity, status, `/mcp` (#606) · 2026-12-25 ontology promote scope, blank-team 401, Postgres `/mcp` 401 (#115) |
| [`acceptance_http.rs`](acceptance_http.rs) | Acceptance tests — HTTP API surface (KHAN-251). | — | — | 2026-12-25 | 3 | 2026-12-25 pid in temp store dir names (#615) · 2026-08-29 unprefixed alias auth tests · 2026-08-16 indexed (v1 seed) |
| [`acceptance_ingest.rs`](acceptance_ingest.rs) | Acceptance tests — ingest surface (KHAN-251). | — | — | 2026-08-14 | 1 | 2026-08-16 indexed (v1 seed) |
| [`acceptance_mcp.rs`](acceptance_mcp.rs) | Acceptance tests — MCP tool surface (KHAN-251). | — | — | 2026-12-22 | 5 | 2026-09-11 `ontology_proposals` in read-only surface list (#118) · 2026-09-04 include hey_* tools in read-only surface list · 2026-08-14 indexed (v1 seed) · 2026-12-22 read-only list adds `collection_list`/`collection_query` |
| [`full_index_replace.rs`](full_index_replace.rs) | Full index swaps a source atomically, on SQLite and Postgres | `src/pipeline` · `src/store` · `src/connectors` | — | 2026-12-25 | 4 | 2026-12-25 per-vector provenance cases (#622) · 2026-12-25 embedder calls only for changed atoms (#622) · 2026-12-25 unchanged rows, concurrent writes, non-blocking touch (#622) |
| [`ontology_auto_classify.rs`](ontology_auto_classify.rs) | Classification at index time: proposals only, caps, blocklist, no entities from code, upgrade cleanup, overhead measurement | `src/ontology` · `src/pipeline` | — | 2026-12-30 | 6 | 2026-12-30 batched ontology graph rollback, atomic retry, and duplicate-anchor coverage · 2026-12-28 multi-chunk incremental candidate and anchor tests · 2026-12-28 concurrency test passes borrowed atoms |
| [`acceptance_ontology.rs`](acceptance_ontology.rs) | Acceptance tests — ontology O1+O3 (KHAN-251, #118). | — | — | 2026-12-27 | 12 | 2026-12-27 schema 28 expectation (#607) · 2026-12-27 expects schema 27 · 2026-12-25 schema version 26 (#622) · 2026-09-06 sync schema version assertion to v14 |
| [`acceptance_search.rs`](acceptance_search.rs) | Acceptance tests — search surface (KHAN-251). | — | — | 2026-08-14 | 1 | 2026-08-16 indexed (v1 seed) |
| [`acceptance_visibility.rs`](acceptance_visibility.rs) | Acceptance tests — visibility / tiered access (KHAN-251). | — | — | 2026-09-01 | 2 | 2026-09-01 HUB-5 default_visibility_scope source + pipeline tests · 2026-08-16 indexed (v1 seed) |
| [`acceptance_provenance_scope.rs`](acceptance_provenance_scope.rs) | Legacy atom visibility under `atom_matches_scope` (prod scope rules) | `src/provenance.rs` | — | 2026-12-17 | 1 | 2026-12-17 legacy backfill stays visible for owner agent |
| [`acceptance_write_policy.rs`](acceptance_write_policy.rs) | Acceptance tests — shared-store write containment (Track A / A2). | — | — | 2026-12-25 | 2 | 2026-12-25 `/api/remember` in the write-route cases · 2026-08-16 indexed (v1 seed) |
| [`collections.rs`](collections.rs) | Typed collections integration: schema validation, coercion, idempotent/partial upsert, concurrency, containment, visibility delete scope, entity-backed relations, sweep, export, HTTP + MCP tools | `kurultai::collections` · `kurultai::store` · `kurultai::http` · `kurultai::mcp` | — | 2026-12-22 | 1 | 2026-12-22 added — typed collections U1 |
| [`keep_receipts.rs`](keep_receipts.rs) | Keep Receipts receiving side: import idempotence, privacy guard rejections, ensure-collection | `kurultai::receipts` · `kurultai::collections` · `kurultai::store` | — | 2026-12-27 | 1 | 2026-12-27 added |
| [`chaos.rs`](chaos.rs) | Chaos tests — SIGKILL mid-write WAL recovery, cold-start bound, disk pressure (ignored) — hermetic scratch DBs | spawned daemon subprocess | tmp dirs | 2026-09-30 | 1 | plan 2026-09-30-001 U4 |
| [`cli_smoke.rs`](cli_smoke.rs) | Phase 1 CLI smoke (#5 / #23) — binary against fixture vault; Tono Ring banner modes, widths, env override, plain and NO_COLOR. | — | — | 2026-12-29 | 6 | 2026-12-29 review-fix art regressions: env off, plugin plain consumer, MCP global-flag help and protocol stream · 2026-12-28 unknown reconcile source names (#607) · 2026-12-27 dry run and reconcile commands (#607) |
| [`inbox_adapter_test.rs`](inbox_adapter_test.rs) | Inbox tray + dump format parity + gate heuristics (AE1–AE7), incremental cursor and finalize retry. | — | — | 2026-12-28 | 2 | 2026-12-28 incremental drop and finalize-failure retry coverage · 2026-08-16 indexed (v1 seed) |
| [`install_script_test.rs`](install_script_test.rs) | Personal installer script smoke (#72) — bash syntax + dry-run / help. | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`json_ingestion_test.rs`](json_ingestion_test.rs) | Integration tests for U1.1–U1.3: schema migration v006, ingestion_jobs store | — | — | 2026-12-25 | 2 | 2026-12-25 `ontology` field · 2026-08-16 indexed (v1 seed) |
| [`phase3_ask_test.rs`](phase3_ask_test.rs) | Phase 3 integration: extractive ask + who_knows on fixture vault. | — | — | 2026-07-23 | 1 | 2026-08-16 indexed (v1 seed) |
| [`phase4_connectors_test.rs`](phase4_connectors_test.rs) | Phase 4: Dayflow fixture index → FTS hit. | — | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`phase5_daemon_test.rs`](phase5_daemon_test.rs) | Phase 5: daemon poll_once indexes without full sync. | — | — | 2026-07-25 | 1 | 2026-08-16 indexed (v1 seed) |
| [`sync_repos_script_test.rs`](sync_repos_script_test.rs) | Repo sync script allowlist against stub `git`/`docker`: unset without a list, multi-org write, abort on unlisted owner, bad entries | `bash` | `deploy/server-001/sync-and-reindex-repos.sh` | 2026-12-28 | 3 | 2026-12-28 `reconcile` line survives the config merge (#607) · 2026-12-25 missing-checkout abort and restart decision · 2026-12-25 added |
| [`retrieval_hybrid.rs`](retrieval_hybrid.rs) | Phase 2 (#23) hybrid retrieval integration — FTS ∥ vector → RRF → stub rerank. | — | — | 2026-12-25 | 2 | 2026-12-25 fixture gains `degraded` · 2026-08-16 indexed (v1 seed) |
| [`stress_http.rs`](stress_http.rs) | HTTP stress test — 1000 mixed read/write requests against the Axum stack. | `kurultai` crate public HTTP API | — | 2026-08-31 | 1 | 2026-08-31 added stress test |
| [`structured_source.rs`](structured_source.rs) | Structured source contract: catalog registry, objects/edges indexing, mixed atoms+objects, validation failures, default compatibility | `kurultai::connectors` · `kurultai::pipeline` · `kurultai::store` | — | 2026-12-30 | 1 | 2026-12-30 added (#133) |
| [`evals_search.rs`](evals_search.rs) |  Eval harness: run_eval over served fixture app, matcher variants, stub-judge nDCG, judge circuit-breaker, ignored live Jev smoke  | `src/eval` · `src/http` | `tests/fixtures/evals/` | 2026-09-18 | 3 | 2026-09-18 review_commits flagging-judge test · 2026-09-18 review_commits flagging-judge test · 2026-09-18 judge circuit-breaker test (FailingJudge → 3 calls then disabled) · 2026-09-17 added |
| [`acceptance_ask_web.rs`](acceptance_ask_web.rs) | `ask_with_web` acceptance — sufficiency gate, source=web citations, null-searcher degrade | `src/web` · `src/mcp` | — | 2026-09-17 | 1 | 2026-09-17 added |

## Recent

- 2026-12-30 — `ontology_auto_classify.rs`: batched ontology graph rollback, atomic retry, and duplicate-anchor upkeep coverage
- 2026-12-30 — `structured_source.rs`: catalog adapter, structured-only and mixed batches, validation and existing-connector default coverage (#133)
- 2026-12-29 — `blood_reads_mcp.rs` keeps the temp store alive; `blood_reads_http.rs` sends hub auth on gated legacy aliases after main sync.
- 2026-12-29 — sync `origin/main`; Blood read suites cover main scoping and degraded outcomes
- 2026-12-28 — add ranking runtime sidecar test and assert ranking dispatch in read suites.
- 2026-12-28 — add FTS sanitizer sidecar and BloodQL read integration test rows; assert sanitizer dispatch in read suites.
- 2026-12-28 — added Blood sidecar integration tests
- 2026-12-29 — `cli_smoke.rs`: KURULTAI_BANNER off, plugin plain consumer, MCP global-flag help and protocol stream regressions
- 2026-12-29 — `cli_smoke.rs`: Tono Ring banner modes, 40/80 width gates, ASCII fallback, NO_COLOR and MCP leak checks
- 2026-12-28 — `ontology_auto_classify.rs`: incremental multi-chunk candidate/anchor tests; `inbox_adapter_test.rs`: incremental cursor and finalize retry
- 2026-12-28 — `reconcile.rs`: `upsert_changed` written-ID coverage; `ontology_auto_classify.rs`: borrowed atoms
- 2026-12-28 — review fixes for batched reconcile steps: lock strength, no idle write lock, stale input hash (#607 U4)
- 2026-12-28 — batched duplicate and pending steps, unchanged atoms unwritten on full index (#607 U4)
- 2026-12-27 — `keep_receipts.rs`: receipt import + privacy guard coverage
- 2026-12-28 — reconcile follow-ups: kept paths, restored rows, config merge (#607 U5)
- 2026-12-27 — reconcile surface: per-source mode, dry run, archive commands, status (#607 U5)
- 2026-12-27 — deleted-file reconcile, off by default (#607)
- 2026-12-27 — schema 27 expectation
- 2026-12-27 — `scan_manifest.rs` added (#607)
- 2026-12-25 — `acceptance_hub_rbac.rs`: status allowlist, absent atom (#606)
- 2026-12-25 — `acceptance_hub_rbac.rs`: team read paths (#606)
- 2026-12-25 — `full_index_replace.rs` added (#622)
- 2026-12-25 — `acceptance_http.rs`: pid in temp store dir names (#615)
- 2026-12-25 — `ontology_auto_classify.rs`: provenance, concurrency, privacy and rename cases
- 2026-12-25 — `ontology_auto_classify.rs`
- 2026-12-25 — ontology auto-classification at index time (agent-lane proposals), no entities from code, one instance per document
- 2026-12-25 — `acceptance_ontology.rs`: schema 22 assertion
- 2026-12-25 — `acceptance_hub_rbac.rs`: ontology promote scope, blank-team 401, Postgres `/mcp` 401
- 2026-12-25 — `acceptance_hub_rbac.rs`: shared `rel_path` / `source_id` across teams, role lane limits
- 2026-12-25 — `acceptance_write_policy.rs`: `/api/remember` in the write-route cases
- 2026-12-25 — `retrieval_hybrid.rs`: fixture gains `degraded`
- 2026-12-25 — `sync_repos_script_test.rs`: abort and restart cases
- 2026-12-22 — MCP OAuth server (`feat/mcp-oauth`): per-approver seats, stable grace refresh, DCR cap eviction, Cursor callback
- 2026-12-22 — `collections.rs`: typed collections U1 coverage; `acceptance_mcp.rs` read-only tool list; `acceptance_ontology.rs` schema v20
- 2026-12-17 — `acceptance_provenance_scope.rs`: legacy provenance scope acceptance
- 2026-09-30 — `cli_smoke.rs`: `daemon --demo` fails closed without config; `demo/config.toml` parses
- 2026-09-18 — `evals_search.rs` `review_commits` flagging-judge test
- 2026-09-18 — `evals_search.rs` FailingJudge circuit-breaker test
- 2026-09-17 — `evals_search.rs` + `acceptance_ask_web.rs` + `fixtures/evals/golden.json`: offline eval harness + ask-web acceptance
- 2026-09-11 — `acceptance_ontology.rs` v15; `acceptance_mcp.rs` read-only list gains `ontology_proposals` (#118)
- 2026-09-06 — `acceptance_ontology.rs`: sync schema version assertion to v14
- 2026-09-04 — `acceptance_mcp.rs` / `acceptance_ontology.rs`: update tool list + schema version assertions
- 2026-09-01 — `acceptance_visibility.rs`: HUB-5 `default_visibility_scope` source + pipeline tests
- 2026-08-31 — added `stress_http.rs` — 1000 request mixed-load HTTP stress test
