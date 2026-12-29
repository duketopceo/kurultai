# Kurultai Blood core rewrite (experimental branch)

This directory is the isolated Blood rewrite of Kurultai's deterministic core on branch `feat/blood-core-rewrite`. It is not merged to `main` and not released.

The Blood package (`package.blood`, toolchain `0.0.23`) compiles to a single binary with a JSON CLI. It ports pure decision logic from the Rust crate at `ba8f795fbdd18e05553c457f31a0bb9e048c7618`, plus one adapted MIT vector cosine kernel from BloodDB (see `ECOSYSTEM.md` and `THIRD-PARTY-NOTICES.md`), and proves the port against an independent Python reference, golden fixtures, and a Rust differential oracle.

Phase 1/2 wiring adds an optional Blood sidecar behind Cargo feature `blood-core` (default off) and runtime flag `blood_core` (default off). Storage, SQL execution, network, auth, and HTTP transport stay in the Rust host. When the feature and runtime flag are on, MCP, CLI, and HTTP read paths validate host-built BloodQL typed plans with Blood, then execute the existing Rust store calls; hybrid retrieval also dispatches RRF fusion and post-RRF ranking (soft-label boost, quality boost, and rerank order) to Blood with validated host-built requests. BloodQL remains an internal typed plan boundary, never raw SQL; any rejection, mismatch, or sidecar failure falls back to the original Rust path.

## What is in this branch

| Path | Purpose |
|------|---------|
| `main.blood` | Deterministic core, JSON CLI dispatcher, BloodQL parser/planner, inline tests |
| `package.blood` | Blood package manifest (`kurultai_blood`, entry `kurultai_core.main`) |
| `tools/reference.py` | Independent Python transcription of the Rust semantics (not upstream code) |
| `tools/parity.py` | Runs `kurultai-core` against fixtures and compares to expected JSON |
| `tools/gen_fixtures.py` | Generates golden fixtures from `reference.py` |
| `tools/selftest_reference.py` | Hard-coded assertions for the reference implementation |
| `fixtures/` | 207 golden JSON input/expected pairs plus one malformed-input exit case (208 parity fixtures total) |
| `PARITY-STATUS.md` | Claim boundary: verified, unverified, caveats, known limits |
| `RESEARCH.md` | Repo/architecture research, rewrite blockers, BloodQL assessment, phased plan |
| `ECOSYSTEM.md` | BloodDB, blood-browser, wirelab, and bloodql evaluation; adoption boundary and blockers |
| `THIRD-PARTY-NOTICES.md` | MIT attribution and full notice for the adapted BloodDB vector kernel |
| `../src/blood_core.rs` | Rust host boundary: strict sidecar client, typed BloodQL plan, host plan encoder, strict FTS, RRF, and ranking output validation, store-backed gate bridge |
| `../src/blood_core_tests.rs` | Rust differential oracle over 184 non-BloodQL fixtures plus 23 typed BloodQL checks and malformed-dump rejection parity |
| `../tests/blood_sidecar.rs` | Feature-gated integration tests: typed plan, real SQLite store gate parity, missing binary, default-off flag |
| `../tests/blood_hook.rs` | Runtime flag test: gate dispatches to fake sidecar, then falls back to Rust when flag is off, binary is missing, or timeout config is invalid |
| `../tests/blood_rrf_sidecar.rs` | Runtime RRF fusion tests: Blood dispatch, request arm parity, real-binary parity, and Rust fallbacks for invalid output, sidecar failure, and timeout |
| `../tests/blood_ranking_sidecar.rs` | Runtime ranking tests: soft-label boost, quality boost, and rerank order dispatch, request shape, real-binary parity, empty-order behavior, and invalid-output, missing-binary, and timeout fallbacks |
| `../tests/blood_reads_mcp.rs` | MCP read-path tests: feature off/on dispatch, exact plan validation, RRF and ranking dispatch logging, trust/project/source/cite/who_knows parity, auth gate, and fail-closed fallbacks |
| `../tests/blood_reads_cli.rs` | CLI read-path test: feature off/on dispatch for `search` and `who-knows`, BloodQL/FTS/RRF/ranking request log, and fixture output parity |
| `../tests/blood_reads_http.rs` | HTTP read-path tests: feature off/on dispatch for search GET/POST, recall, cite, and who_knows, RRF and ranking dispatch logging, bearer auth rejection before dispatch, exact plans, and fail-closed fallbacks with store-invariance checks |
| `../tests/blood_sidecar_hardening.rs` | Sidecar boundary tests: timeout with process-group cleanup, binary path validation, inherited environment scrubbing, stdout/stderr caps, malformed output, and stderr truncation |
| `../tests/blood_sidecar_config.rs` | Runtime timeout config tests: unset/empty defaults, valid bounds, invalid-value rejection, and configured timeout enforcement on a hung sidecar |

## Ported behavior

- Quality gate: tag check, exact trusted content-hash duplicate check, 80-char minimum, boilerplate/thin check; same reason strings and check order.
- Merge: Unicode-aware body normalization, Jaccard similarity, field/resolution conflicts, exact-hash similarity, survivor selection, additive merge.
- Retrieval ranking: candidate limit (`limit*4` clamped `20..100`, saturating), RRF fusion with `k=60`, matched-by normalization, soft-label boost (`0.5`), quality-score boost (`0.15`, trusted only, clamp `0..1`), rerank order with last-duplicate-wins semantics, deterministic tie-breaks.
- FTS query sanitizer (Rust Unicode whitespace separation), project normalization/precedence, deployment environment alias parsing and profile defaults (canonical name, storage path, default/CLI log filters, exact invalid-environment error), secret redaction (first `Bearer ` token terminated by Rust Unicode whitespace, first occurrence per `sk-`/`sk_live_`/`sk_test_` prefix with `prefix.len()+4` threshold), config validation (storage/model/dimension checks, `embed.backend` accepting `local`, `perplexity`, or omitted with Rust Unicode whitespace trimming and ASCII case folding, source-name duplicates, markdown `root_path`/`vault_path` rules, and exact error strings), MCP init agent-target parsing (`cursor`, `claude`, `codex`, `hermes`, `all`, `none` with ASCII case folding and exact invalid-agent errors) and the exact `init_walkthrough` text renderer, write-policy containment/actor/transport/promote decisions, memory tier classification.
- Dump atomizer: BOM stripping, simple YAML frontmatter (comments skipped), document metadata (`doc_title`, `doc_type`, `fm_*`), tag and hashtag parsing, Markdown heading chunks, 400-word chunks, quality score, title selection (frontmatter `title` then fenced-aware first H1 for non-code paths; cleaned filename fallback and code-path filename precedence), Markdown/plain atom construction, JSON/NDJSON record atomization (array/single-object/NDJSON parsing, title/content precedence, tags, metadata, canonical sorted/deduplicated fallback JSON with serde_json-compatible number and escaping behavior), content-addressed IDs.
- Extractive synthesis helpers: empty/extractive answer assembly with `Answer.synthesizer = "extractive"`, excerpt char offsets, citation metadata (`atom_id` omitted for web hits, `url` precedence, file path, section, title hash), graph-chain ordering/deduplication, confidence scoring, and `who_knows` aggregation with hit/citation/line caps.
- Markdown context expansion helpers: chunk metadata coordinates with Rust-compatible `u32` parsing, hit/neighbor excerpt selection and character caps, and newline-budgeted hit-first context merging under a character cap.
- MCP source diversification helper: per-source cap of 3, first-pass selection order, overflow preservation/fill, case-sensitive/Unicode source matching, and exact limit edge behavior.
- Soft-label normalization: trim label names, clamp scores to `[0, 1]`, preserve aliases and order, take at most 16 labels before filtering empty names, matching `types::normalize_soft_labels`.
- Agent atom view excerpt: clamp the excerpt cap to at least 1, compare summary byte length with the character cap, take summary characters when it reaches the cap, otherwise append content characters for the remaining budget, matching `AgentAtomView::from_atom`.
- BloodDB vector cosine helper (adapted MIT kernel): SIMD `f32x4` accumulation with f64 lane folding, scalar remainder, wide fallback, clamping, and finite/nonzero vector validation through JSON op `vector_cosine`; not wired to `vec0` or runtime retrieval.
- BloodQL prototype: typed parser/validator producing a query plan for `search`, `recall`, `cite`, `who_knows`.

## What is not ported

- Storage and query execution: SQLite schema/migrations, FTS5, `sqlite-vec`, Postgres/pgvector.
- Ingestion adapters: Markdown/json/NDJSON/inbox/Dayflow/Pond/GitHub connector wiring, pipeline orchestration, near-dupe passes, inbox finalize. JSON/NDJSON record atomization is ported as a pure Blood operation but is not wired into ingestion adapters.
- Network and services: HTTP transport/routing/auth middleware, MCP server/transport, embeddings, LLM synthesis/rerank calls, daemon polling/watching, export/import, admin keys.
- Rust-embedded Brain UI and packaging/install scripts.
- SQL execution of BloodQL plans (Blood validates typed read plans; the Rust host compiles and executes the existing store calls for MCP, CLI, and HTTP read paths).
- Runtime wiring of deterministic synthesis helpers: extractive answers, citations, graph chain, and `who_knows` aggregation are ported as pure Blood operations and fixture-verified, but synthesis service/read-path wiring and OpenRouter calls stay Rust-owned.
- Runtime wiring of markdown context expansion: `chunk_coords`, `hit_excerpt`, `neighbor_snippet`, and `merge_budgeted` are ported as pure Blood operations, but neighbor store lookups and `expand_markdown_context` execution stay Rust-owned and are not wired to Blood.
- Runtime wiring of MCP source diversification: `diversify_by_source` is ported as a pure Blood operation, but MCP search orchestration and brain service wiring stay Rust-owned and are not wired to Blood.
- Runtime vector retrieval: the adapted BloodDB cosine helper is a pure JSON sidecar operation; `sqlite-vec`/`vec0` search and embedding ranking stay Rust-owned. RRF fusion of the FTS and vector hit lists is wired separately.
- Ranking orchestration outside Blood: candidate truncation, atom loading, reranker invocation, and response shaping stay Rust-owned. Soft-label boost, quality-score boost, and rerank ordering dispatch to Blood behind the same default-off gates.
- Runtime soft-label persistence: `normalize_soft_labels` is a pure Blood operation, but store writes and Postgres ingestion remain Rust-owned.
- Runtime agent view construction: excerpt derivation is a pure Blood operation, but `AgentAtomView::from_atom` assembly and read-model population remain Rust-owned and are not wired to Blood.
- Runtime environment resolution: alias parsing and profile defaults are pure Blood operations, but `Environment::resolve` reads process environment variables and remains Rust-owned.
- Runtime secret redaction: `redact_secrets` is a pure Blood operation, but logging and redaction wiring remain Rust-owned.
- Runtime config validation: `config_validate` is a pure Blood operation, but config file loading and runtime validation remain Rust-owned.
- Runtime MCP init wiring: `agent_target` and `init_walkthrough` are pure Blood operations, but MCP config file writes, docs provisioning, and `kurultai init` orchestration remain Rust-owned and are not wired to Blood.
- Postgres/pgvector and local embeddings (explicitly out of this phase).

See `PARITY-STATUS.md` for the exact verification boundary and `RESEARCH.md` for why these stay host-owned for now.

## Build and verify

Requires Blood toolchain `0.0.23`.

```bash
export PATH="$HOME/.blood/bin:$PATH"
cd blood
blood check
blood test
blood build --release -o kurultai-core
python3 tools/selftest_reference.py
python3 tools/parity.py
```

`parity.py` expects `kurultai-core` in this directory (ignored by git). The binary reads a JSON file path from `std.os.args()[0]`; without an argument it reads stdin. It writes one JSON object to stdout; malformed input writes an error to stderr and exits `1`.

## Rust host sidecar (Phase 1/2)

- Cargo feature: `blood-core` (default off in `Cargo.toml`).
- Runtime flag: `KURULTAI_FEATURE_BLOOD_CORE=1` (catalog id `blood_core`, default off).
- Binary path: `KURULTAI_BLOOD_CORE_BIN`, else `<repo>/blood/kurultai-core`. The path must be absolute, a regular file, and executable on Unix.
- Host boundary: `src/blood_core.rs`. Calls spawn the Blood binary over stdin/stdout JSON. Storage remains Rust-owned: `quality::gate::evaluate` keeps the Rust path by default; when both compile feature and runtime flag are on, it asks the Rust store for the trusted content-hash match, loads that atom, and sends the gate decision to Blood. If the binary is missing or fails, the host logs a warning and falls back to the Rust gate. FTS query sanitization follows the same rule in `SqliteVecStore::fts_search_ids`; sidecar output is accepted only if it matches the sanitizer token shape, is used only as the FTS5 MATCH query, and never bypasses the SQL trust/project predicates. Hybrid retrieval follows the same rule in `hybrid_search_filtered`: it sends `{"op":"rrf","arms":[...],"k":60.0}` preserving both arms in order (including empty arms), accepts only exact input-ID coverage with sorted unique `matched_by`, finite positive scores, and deterministic ordering, and otherwise logs a warning and falls back to the Rust `fuse_rrf_ids` result. Ranking dispatch then sends `soft_label_boost` with the query and ranked results, `quality_boost` with ranked results, and `rerank_order` with ranked results plus the live reranker's order. Ranking output is accepted only with exact input-ID coverage, sequential ranks, finite nonnegative scores, and unchanged input fields except for the operation's allowed boost score increase and appended provenance tag; rerank must preserve scores and provenance and an empty order does not dispatch. Any failure logs a warning and falls back to the corresponding Rust ranking function.
- Boundary hardening: each invocation has a 5-second wall-clock timeout by default. `KURULTAI_BLOOD_CORE_TIMEOUT_MS` overrides it with a plain integer from `1` to `60000` milliseconds; unset or empty uses the default, and invalid values make `BloodCore::from_env` return an error so callers fall back to Rust. `BloodCore::with_timeout` remains available for direct construction. Stdout (`1 MiB`) and stderr (`64 KiB`) are capped. On Unix the sidecar runs in its own process group and timeout/error cleanup sends `SIGKILL` to the group, then reaps the child. The child environment is cleared and only a fixed `PATH` is set. Empty, malformed, or non-object JSON output is rejected as a sidecar failure.
- BloodQL: `BloodCore::plan` accepts only strict typed `BloodQlPlan` or typed `BloodQlError`; unknown fields, including `sql`, are rejected. `encode_read_plan` quotes caller text and emits only fixed clauses, and `plan_read_exact` requires the sidecar's typed plan to equal the host request exactly.
- Read wiring (feature + flag on): MCP `search`, `recall`, `cite`, and `who_knows`; CLI `search` and `who-knows`; and HTTP `search` (GET/POST on `/api/search` and `/search`), `recall` (`/api/recall`), `cite` (`/cite`), and `who_knows` (`/who_knows`) validate a host-built plan through Blood, then execute the existing Rust SQL/store call. The sidecar cannot widen trust, project, limit, op, query, or visibility. Existing hub API-key auth middleware remains outermost on `/api/*` and the legacy `/search`, `/cite`, and `/who_knows` aliases, so rejected requests never dispatch a plan. Flag off, missing binary, rejection, mismatch, or transport failure uses the unchanged Rust path. FTS query sanitization also dispatches to Blood when enabled, falling back to the Rust sanitizer on any sidecar failure.
- Gate dispatch, FTS query sanitization, hybrid RRF fusion, hybrid ranking operations, and MCP/CLI/HTTP read-plan validation are the production hooks in this phase. Blood receives JSON and writes no storage or network calls; SHA-256 is used only for exact content-address lookup, never security.

Build the binary and run the Rust checks:

```bash
export PATH="$HOME/.blood/bin:$PATH"
(cd blood && blood build --release -o kurultai-core)
cargo test --locked --lib
cargo test --locked --features blood-core --lib blood_core
cargo test --locked --features blood-core --test blood_sidecar
cargo test --locked --features blood-core --test blood_hook
cargo test --locked --features blood-core --test blood_fts_sidecar
cargo test --locked --features blood-core --test blood_rrf_sidecar
cargo test --locked --features blood-core --test blood_ranking_sidecar
cargo test --locked --features blood-core --test blood_reads_mcp
cargo test --locked --features blood-core --test blood_reads_cli
cargo test --locked --features blood-core --test blood_reads_http
cargo test --locked --features blood-core --test blood_sidecar_hardening
cargo test --locked --features blood-core --test blood_sidecar_config
```

Current branch results: Blood inline tests `32 passed`; parity `208/208`; Rust baseline `721 passed`; feature lib blood-core checks `18 passed` (16 unit checks plus 2 differential tests covering 184 valid fixtures, 23 typed BloodQL checks, and 7 malformed JSON/NDJSON rejection cases); full feature lib `739 passed`; sidecar integration `4 passed` including a real temporary SQLite store gate parity check; runtime hook `1 passed` including invalid timeout fallback; FTS sidecar integration `2 passed` including real-binary Unicode whitespace parity and invalid-output fallback; RRF sidecar integration `2 passed` including real-binary parity, arm request assertions, and fallback coverage; ranking sidecar integration `1 passed` including real-binary parity, request shape, empty-order behavior, and invalid-output, missing-binary, and timeout fallbacks; MCP read integration `1 passed`; CLI read integration `1 passed`; HTTP read integration `1 passed`; sidecar hardening integration `6 passed`; sidecar config integration `1 passed`; all 10 Blood feature integration suites passed (20 tests total).

## JSON CLI operations

`<binary> <file.json>` runs one of:

`ping`, `fts_sanitize`, `gate`, `normalize_body`, `jaccard`, `merge_conflict`, `bodies_similar`, `survivor`, `merge_additive`, `candidate_limit`, `rrf`, `soft_label_boost`, `normalize_soft_labels`, `agent_view_excerpt`, `quality_boost`, `rerank_order`, `quality_score`, `frontmatter`, `parse_tags`, `hashtag_tags`, `chunk_markdown`, `atomize_markdown`, `atomize_plain`, `atomize_json`, `atomize_ndjson`, `project_normalize`, `resolve_project`, `environment_profile`, `redact_secrets`, `config_validate`, `agent_target`, `init_walkthrough`, `write_policy`, `actor_transport`, `tier_classify`, `synthesize_extractive`, `graph_chain`, `who_knows`, `diversify_by_source`, `vector_cosine`, `context_chunk_coords`, `context_excerpts`, `context_merge`, `bloodql`.

## BloodQL prototype

Grammar:

```
<op> <query> [project <name>] [limit <1..50>] [tags <a,b,c>] [trusted|all]
```

- Ops: `search`, `recall`, `cite`, `who_knows`.
- `<query>` is one quoted or bare token. Quotes support `\"`, `\'`, `\\`, `\n`, `\t`, `\r`.
- Defaults: `limit=10` (`cite` forces `limit=1` and rejects `limit`/`tags`), `trusted=true`, `project=null`, `tags=[]`.
- Result: `{"ok":true,"plan":{...}}` or `{"ok":false,"error":{"code","message"}}`.

BloodQL is a typed front-end plan layer. It does not execute SQL and does not replace SQLite FTS5 or `sqlite-vec`; the Rust host compiles validated plans into existing `SearchFilter`/store calls. MCP, CLI, and HTTP read paths use this validation hook behind `KURULTAI_FEATURE_BLOOD_CORE=1`; raw SQL is rejected at the boundary.

## Boundaries and safety caveats

- Blood `std.crypto` is early pre-alpha and unaudited. This branch uses `sha256` only for content-addressed atom IDs and parity fixtures, never for authentication, password storage, or signatures.
- The Blood core is deterministic and side-effect-free apart from stdout/stderr. Storage, network, filesystem watching, embedding/LLM calls, and MCP/HTTP transport remain host-owned. The gate hook and MCP/CLI/HTTP read-plan adapters are off unless the `blood-core` feature is compiled and `KURULTAI_FEATURE_BLOOD_CORE=1` is set.
- JSON/NDJSON atomization rejects malformed or non-object records with a generic sidecar `BadInput` error; rejection behavior matches Rust, but exact serde_json diagnostic text is not reproduced. Fallback canonical JSON serialization is fixture-verified; exotic float boundaries outside the fixture set are not exhaustively tested.
- Sidecar boundary hardening bounds time, I/O, environment, and process cleanup, but does not sandbox the sidecar's filesystem or network access. Deterministic synthesis helpers, markdown context helpers, source diversification, soft-label normalization, agent view excerpt derivation, deployment environment profiles, secret redaction, config validation, and the adapted BloodDB vector cosine kernel are pure Blood operations; they do not perform network/LLM calls or store lookups and are not wired into runtime read paths. RRF fusion and post-RRF ranking operations are wired into hybrid retrieval behind the same default-off feature and flag. The vector kernel is MIT-licensed BloodDB code; see `THIRD-PARTY-NOTICES.md`. Timeout configuration accepts strict ASCII digits only (no signs, decimals, or whitespace); invalid values make each dispatch fall back to Rust. Unix uses the executable bit check and process-group `SIGKILL`; non-Unix targets only kill and reap the direct child and have not been tested on this branch.
- Do not treat this branch as a deployable service or a finished rewrite. See `RESEARCH.md` and `PARITY-STATUS.md`.
