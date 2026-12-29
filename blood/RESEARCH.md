# Kurultai Blood rewrite research and plan

Read-only research on `main` at `82d77bc664ac7a02e2064d2bd480ba39e99c069c` (`docs(agent): hierarchical INDEX.md map for folder-accurate search (#224)`, 2026-08-16). Implementation lives on `feat/blood-core-rewrite` in `/Users/lukekimball/dev/kurultai-blood`. Main checkout was not modified.

## 1. Repo state

- Rust crate `kurultai` v0.4.1, edition 2021, MIT. `main` at `82d77bc`; local clean. `origin/main` was `a25ffd8005a763346f2ed2c11e3bbfd14d522df0` in a shallow clone.
- Tree is about 389 MB including `.worktrees` and `website/node_modules`; `src/` is about 872 KB with roughly 86 `.rs` files across `src/` and `tests/`.
- Node 22 (`.nvmrc`) for `website/` (Vite/three.js brain preview) and `web/` (Next.js + Clerk app); `ui/` holds Rust-embedded assets; also `skills/`, `scripts/`, `docs/plans`.
- Build/test surfaces found: `cargo build`, `cargo test --locked`, `cargo nextest run --locked`, `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo audit`, `cargo build --release --locked`; UI: `node --experimental-strip-types --test website/src/brain/layout/*.test.ts`, `bash scripts/build-ui.sh`, then `git add -- ui/ && git diff --cached --exit-code -- ui/`; agent map: `python3 scripts/audit-agent-index.py`.
- `.github/workflows/ci.yml` has jobs for agent index, check, UI, macos-smoke, security, and postgres-store (`pgvector/pgvector:pg16`, `KURULTAI_TEST_DATABASE_URL=postgres://kurultai@localhost:5432/kurultai_test`, `KURULTAI_FEATURE_HUB=1`, features `postgres`). README notes `deploy.yml` does not push a host and staging is not fully wired. Other workflows were not fully read.
- No Blood rewrite docs were found in the repo.

## 2. What Kurultai does and its surfaces

Kurultai is a local knowledge brain for agents and humans: it indexes notes, chats, JSON dumps, Dayflow, Pond, and code checkouts into a store, then serves search/ask/recall/citations over CLI, MCP, and HTTP.

- CLI (`src/main.rs`): `init [--agent ...]`, `index --full`, `search`, `ask`, `who-knows`/`who_knows`, `status [--metrics]`, `promote`, `mcp [--agent-id --namespace]`, `daemon [--port 8421 --no-poll --poll-interval --no-watch]`, `export`, `import [--force --combine --write-config]`, `prune --generated`, `doctor`, `admin key {issue --name --mesh --max-tier public|private --tools --rules-doc, revoke --name, list}`.
- MCP (`src/mcp/server.rs`): stdio newline JSON-RPC 2.0, protocol `2024-11-05`, max line 1,048,576. Tools: `search`, `recall`, `cite`, `remember`, `ask`, `who_knows`, `promote`, `ontology_get`, `ontology_promote`. HTTP/SSE (`POST /mcp`, `GET /mcp/sse`, Bearer secret) filters to read-only tools (`ask`, `cite`, `ontology_get`, `recall`, `search`, `who_knows`).
- HTTP (`src/http/mod.rs`): routes include `/health`, `/api/status`, `/api/metrics`, `/api/atoms`, `/api/graph`, `/api/ontology`, `/api/touch`, `/api/activity`, `/api/promote`, `/api/search`, `/api/recall`, `/api/ask`, `/api/open`, `/search`, `/ask`, `/cite`, `/who_knows`, plus embedded UI. Default bind is loopback unless `KURULTAI_HUB_BIND` allows more. Layers include Hub API auth, write-route guard, no-store, tracing.
- Auth: `HubAuth` (`None` default or `ApiKey` via `KURULTAI_HUB_AUTH`) checks `KURULTAI_HUB_API_KEYS` (plaintext or SHA-256 hex) only on `/api/` paths. Shared-write promotion/touch requires `KURULTAI_ADMIN_TOKEN` under `WriteMode::SharedClosed`; Solo is fail-closed for writes. Loopback `POST /ingest` exists only with `KURULTAI_INGEST_SECRET` and uses dump ingestion plus quality gate/containment.
- Admin keys (`src/security/admin_keys.rs`): separate SQLite admin-key DB, SHA-256 hashed tokens, mesh/tier/tools/rules claims. At HEAD, `AdminKeyStore`/`resolve_by_hash`/`KeyClaims`/`mesh_*` appear only in that module and CLI wiring; runtime enforcement in HTTP/MCP/query was not found. Treat admin key issuance as storage/CLI only until verified otherwise.
- Hey board: no Hey board feature was found in `src/` or docs at HEAD. The repo has `skills/hey-board/SKILL.md`, root `hey.md`, and `skills/hey-board/INDEX.md` (protocol notes). Hosted lanes in workspace notes (`knowledge.shippedit.dev` / `work.shippedit.dev`, `hey_post`, stdio bridge) are external/overlay/hosted facts; where that code lives is unknown and not in this HEAD tree.
- Features (`src/features.rs`): `fts` on, `brain_ui` on, `mcp_http` on, `local_embed` via cfg feature, `shared_write` default off, `hub` default off/not shipped. `KURULTAI_FEATURE_<ID>` env overrides.
- Config/storage: `~/.config/kurultai/config.toml`; sources markdown/json/inbox/dayflow/pond/github; default embed `openai/text-embedding-3-large` (3072) or local `AllMiniLML6V2` (384); runtime poll 300s, nightly full sync hour 3, reranker `openai/gpt-4o-mini`; SQLite store under `~/.local/share/.../kurultai/{dev/,}store.db`.

## 3. Architecture map

- Entrypoints: `src/main.rs` (CLI/daemon/MCP), `src/lib.rs`/modules, `src/http/mod.rs` (HTTP + UI), `src/mcp/server.rs` (stdio/HTTP MCP).
- Runtime: Tokio (`full`), async traits, reqwest/rustls, axum/tower, rusqlite (`bundled`, `backup`), sqlite-vec pinned `0.1.9`, optional sqlx 0.8.6 + pgvector, optional fastembed, `notify` for file watch.
- Store/migrations: `src/store/migrations.rs` schema version 10. Migrations add atoms, content hashes, FTS5 `atoms_fts` (porter/unicode61), trust lane/quarantine, quality audit, merge candidates, ingestion jobs, label vocabulary/soft labels, visibility, ontology tables with seeded classes/links, corpus tier/visibility labels. `ensure_vec_table` creates `atoms_vec USING vec0(embedding float[dim])` and rejects dimension mismatch.
- SQLite store: WAL, busy timeout, batched upsert transactions, FTS joins before `LIMIT`, BM25 score transformed `1/(1+abs(bm25))`, vector overfetch with Rust-side trust/project filters, FTS query sanitized (split whitespace, keep alnum/`_`/`-`, drop ASCII-lowercased stopwords, quote each token).
- Postgres store (feature `postgres`): sqlx pool, advisory-lock migration, pgvector table, generated `search_tsv` + GIN, `plainto_tsquery('english')` + `ts_rank`, visibility/team fields; personal atoms refused. `open_hub_store` requires `hub` feature and cfg `postgres`.
- Pipeline: `IndexPipeline` fetches connectors, full sync deletes source, applies source corpus/visibility defaults, runs quality gate before embedding, quarantines in-batch content-hash duplicates and clears embeddings, hash-skips fresh embeddings, upserts batch, finalizes inbox jobs, and spawns near-dupe pass.
- Quality/retrieval: gate (`src/quality/gate.rs`), merge/near-dupe (`src/quality/merge.rs`, `near_dupe.rs`, `promote.rs`), hybrid retrieval + RRF (`src/query/hybrid.rs`, `rrf.rs`), LLM rerank order (`src/rerank/mod.rs`), soft-label/quality boosts, citations, ontology.
- Brain/synthesis/embedding: `src/brain/mod.rs` agent views cap excerpts at 400 chars; `src/mcp/brain.rs` BrainService; `src/synthesize/mod.rs` calls OpenRouter chat or extractive fallback; `src/embed/mod.rs` calls OpenRouter embeddings or null/local embedder; `src/rerank/mod.rs` calls OpenRouter chat or null reranker.
- Daemon/export: `src/daemon/mod.rs` poller/watcher/nightly sync; `src/export/mod.rs` `.kurultai` gzipped tar pack with manifest/schema/embed dim, import replace/combine.
- Visibility/trust: `TrustLane` default trusted, parse fail-closed to quarantine; `VisibilityScope` personal/team/company; `CorpusTier` public/private; soft labels capped at 16; project defaults to `default`; solo search applies trust/project filters, not hosted visibility.
- Migration risk: schema v10 with FTS5 and vec0 virtual tables, partial indexes, Postgres parity, embedded UI assets, auth/write-policy behavior, export pack format v1, and hosted hub expectations (auth, shared write, visibility, ontology) are all behavior surfaces that a rewrite must preserve or intentionally version.

## 4. Blood rewrite scope

Clean port candidates implemented in this branch: quality gate reasons/order, merge/conflict/survivor/additive behavior, candidate limit/RRF/boost/rerank ordering, FTS query sanitizer, project normalization, write-policy decision logic, memory tier classification, dump frontmatter/tags/hashtags/chunking/quality-score/atomization, and a typed BloodQL parser/planner. Runtime wiring covers the gate, FTS sanitizer, RRF, and post-RRF ranking ops behind the default-off feature and flag; candidate selection, reranker invocation, and storage/network remain Rust-owned. MCP dispatch/schema and HTTP handlers are candidates to port later on `pkg/mcp` + `pkg/http` once storage and transport security are settled.

Hard blockers found in upstream Blood docs/source (`anomalyco/blood/pkg`):

- `pkg/bsqlite` is a pure-Blood SQLite reader/transaction engine with FTS5/JSON1/upserts/RETURNING support, but its write path explicitly does not support expression indexes, non-FTS5 virtual tables (so `atoms_vec` `vec0` cannot be written), `WITH RECURSIVE`, `RIGHT/FULL/NATURAL`, `REGEXP`, `MATCH` outside FTS5, custom collations, UTF-16, `ATTACH`, `ANALYZE`, or `EXPLAIN`. It also has WAL frame limits (262,144), fail-closed schema checks, writer admission/leases, and keyed-hash requirements.
- Blood TLS/crypto (`pkg/tls`, `pkg/crypto`) is early pre-alpha and unaudited; production HTTPS clients to OpenRouter would be unsafe to claim. This branch uses SHA-256 only for content addressing.
- Native dependencies and ecosystem gaps: local ONNX embeddings (`fastembed`), Postgres/pgvector integration, `notify` OS watching, rust-embed UI asset pipeline, packaging/install scripts, and broad Rust crate ecosystem behavior.
- `pkg/http` (HTTP/1.1+2, SSE, routing), `pkg/mcp` (sans-I/O MCP core + stdio runner), and `pkg/jsonrpc` exist and are plausible Blood-owned surfaces once TLS/storage gaps are closed; `pkg/pg` wire client exists without documented pgvector support.

Current architectural judgment: Blood owns the deterministic domain core now; Rust host retains storage (SQLite FTS5 + vec0 initially), embedding/LLM networking, OS watch, UI embedding, and packaging until bsqlite virtual-table writes and audited TLS exist. A full pure-Blood service rewrite today would require redesigning storage away from `vec0` and accepting unaudited TLS, or keeping a native sidecar, which contradicts a clean rewrite unless Khan accepts those tradeoffs.

## 5. BloodQL assessment

Today Kurultai has no query DSL. Query surfaces are CLI args, MCP JSON tool arguments, HTTP query/JSON bodies, and store-level filters (`SearchFilter { trusted_only, project }`, fixed SQL predicates, FTS5 MATCH + RRF/boosts). There is no arbitrary SQL execution endpoint.

A BloodQL layer is justified only as a typed, validated front-end DSL/planner that compiles into existing search/recall/cite/who-knows plans and `SearchFilter` values. It sits in front of SQL and existing retrieval; it should not replace SQLite FTS5/vec0/SQL and should not expose raw SQL. The prototype in `main.blood` implements parsing, validation, defaults, and JSON plan output with tests and parity fixtures; the Rust host validates typed plans behind the default-off feature and executes existing store calls, while SQL execution remains Rust-owned.

## 6. Branch strategy and phased plan

- Branch/worktree: `feat/blood-core-rewrite` in `/Users/lukekimball/dev/kurultai-blood`, created from `82d77bc`; main checkout read-only; sparse checkout of `blood/` and `scripts/blood/` to avoid iCloud dataless-file hangs. Never merge to `main` or release in this effort.
- Phase 0 (this branch): deterministic core + JSON CLI + BloodQL parser/planner + independent Python reference + golden fixtures + claim-boundary docs. Gates: `blood check`, `blood test`, release build, reference selftest, 92/92 parity fixtures, agent-index audit.
- Phase 1: add direct differential tests against actual Rust host functions (or extracted Rust oracle) for all ported pure functions; add property/fuzz cases for Unicode, chunk boundaries, float rounding, malformed JSON. Gate: parity against Rust oracle, not only Python.
- Phase 2: wire Blood core as a sidecar/library decision surface behind a Rust feature flag for gate/merge/ranking/BloodQL plan, keeping existing Rust storage/network; run existing Rust auth/write-policy/search tests. Gate: full `cargo test --locked`, clippy/fmt, acceptance suites, sidecar equivalence on real fixture stores.
- Phase 3: port MCP/HTTP dispatch on `pkg/mcp`/`pkg/http` or keep Rust transport while Blood owns planner/core; require audited TLS or a hardened host proxy before any external HTTPS. Gate: MCP/HTTP acceptance tests, auth fail-closed tests, write containment/promotion tests.
- Phase 4: evaluate storage migration. Only if bsqlite gains vec0/virtual-table writes (or an approved storage redesign lands) move SQLite/FTS/vector ownership to Blood; otherwise keep a documented native storage boundary. Gate: migration fixtures, dual-run compare, export/import compatibility, rollback plan.

## 7. Evidence files read (paths relative to main checkout)

- Repo/CI/build: `README.md`, `Cargo.toml`, `Cargo.lock`, `.github/workflows/ci.yml`, `rust-toolchain.toml`, `.nvmrc`, `config.example.toml`, `FEATURE_MATRIX.md`, `ACCEPTANCE_REPORT.md`, `CONCEPTS.md`, `AGENTS.md`, `INDEX.md`, `scripts/audit-agent-index.py`.
- CLI/features/config: `src/main.rs`, `src/features.rs`, `src/project.rs`, `src/write_policy.rs`, `src/memory/tier.rs`.
- MCP/HTTP/auth: `src/mcp/server.rs` (tools and HTTP filter), `src/mcp/brain.rs`, `src/http/mod.rs` (routes/layers/bind), `src/http/auth.rs`, `src/http/ingest.rs`, `src/security/admin_keys.rs`.
- Store/data: `src/store/migrations.rs`, `src/store/mod.rs` (schema, FTS/vector queries, `sanitize_fts_query` around lines 1695-1718), `src/store/postgres.rs`, `src/types.rs`.
- Pipeline/quality: `src/pipeline/mod.rs`, `src/quality/gate.rs`, `src/quality/merge.rs`, `src/quality/near_dupe.rs`, `src/quality/promote.rs`, `src/ingest/dump.rs`.
- Retrieval/synthesis: `src/query/rrf.rs`, `src/query/hybrid.rs`, `src/rerank/mod.rs` (`apply_rerank_order` lines 175-201), `src/synthesize/mod.rs`, `src/embed/mod.rs`, `src/brain/mod.rs`, `src/daemon/mod.rs`, `src/export/mod.rs`.
- Docs/skills: `docs/multi-user-kurultai.md`, `docs/PROJECT_SCOPING.md`, `docs/plans/phase-6-next-work-orders.md`, `docs/plans/phase-6-work-orders.md`, `docs/eval/gate0-rewrite.md`, `skills/kurultai-brain/SKILL.md`, `skills/hey-board/SKILL.md`, `hey.md`.
- Tests: `tests/acceptance_*.rs`, `tests/cli_smoke.rs`, `tests/json_ingestion_test.rs`, `tests/retrieval_hybrid.rs`, `tests/phase3_ask_test.rs`, `tests/phase4_connectors_test.rs`, `tests/phase5_daemon_test.rs` (fixtures `tests/fixtures/vault`, `tests/fixtures/code_repo`).
- Upstream Blood package docs/source: `pkg/bsqlite`, `pkg/http`, `pkg/mcp`, `pkg/mcp/stdio`, `pkg/jsonrpc`, `pkg/pg`, `pkg/tls`, `pkg/crypto` (capabilities/limitations noted above).

Exact line references for the pure Rust functions ported are in `tools/reference.py` header and code comments; Rust source was read at `82d77bc`.

## Open questions for Khan

1. Does "full rewrite in Blood" require replacing storage/network now despite `bsqlite` vec0/TLS blockers, or is a Blood core + Rust host boundary acceptable for this phase?
2. Where does hosted Hey-board/agent-presence code (`hey_post`, hosted lanes, bridge) live? It is not in this repo's HEAD.
3. Should BloodQL be a public/agent-facing grammar or an internal plan representation? Current prototype is plan-only and does not execute.
4. What is the required scope for Postgres/pgvector and local embeddings in a rewrite?
5. Is unaudited `std.crypto` SHA-256 acceptable for content addressing only, given the explicit "not production crypto" caveat?
6. Should the branch be pushed to a remote branch for review, or remain local in the isolated worktree?
