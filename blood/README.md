# Kurultai Blood core rewrite (experimental branch)

This directory is the isolated Blood rewrite of Kurultai's deterministic core on branch `feat/blood-core-rewrite`. It is not merged to `main` and not released.

The Blood package (`package.blood`, toolchain `0.0.23`) compiles to a single binary with a JSON CLI. It ports pure decision logic from the Rust crate at `82d77bc664ac7a02e2064d2bd480ba39e99c069c` and proves the port against an independent Python reference, golden fixtures, and a Rust differential oracle.

Phase 1/2 wiring adds an optional Blood sidecar behind Cargo feature `blood-core` (default off) and runtime flag `blood_core` (default off). Storage, network, CLI, MCP, and HTTP behavior stay in the Rust host. BloodQL remains an internal typed plan boundary, never raw SQL, and is not executed by the retrieval pipeline yet.

## What is in this branch

| Path | Purpose |
|------|---------|
| `main.blood` | Deterministic core, JSON CLI dispatcher, BloodQL parser/planner, inline tests |
| `package.blood` | Blood package manifest (`kurultai_blood`, entry `kurultai_core.main`) |
| `tools/reference.py` | Independent Python transcription of the Rust semantics (not upstream code) |
| `tools/parity.py` | Runs `kurultai-core` against fixtures and compares to expected JSON |
| `tools/gen_fixtures.py` | Generates golden fixtures from `reference.py` |
| `tools/selftest_reference.py` | Hard-coded assertions for the reference implementation |
| `fixtures/` | 92 golden input/expected pairs, including malformed-input exit case |
| `PARITY-STATUS.md` | Claim boundary: verified, unverified, caveats, known limits |
| `RESEARCH.md` | Repo/architecture research, rewrite blockers, BloodQL assessment, phased plan |
| `../src/blood_core.rs` | Rust host boundary: strict sidecar client, typed BloodQL plan, store-backed gate bridge |
| `../src/blood_core_tests.rs` | Rust differential oracle over 68 non-BloodQL fixtures plus 23 typed BloodQL checks |
| `../tests/blood_sidecar.rs` | Feature-gated integration tests: typed plan, real SQLite store gate parity, missing binary, default-off flag |
| `../tests/blood_hook.rs` | Runtime flag test: gate dispatches to fake sidecar, then falls back to Rust when flag is off or binary is missing |

## Ported behavior

- Quality gate: tag check, exact trusted content-hash duplicate check, 80-char minimum, boilerplate/thin check; same reason strings and check order.
- Merge: Unicode-aware body normalization, Jaccard similarity, field/resolution conflicts, exact-hash similarity, survivor selection, additive merge.
- Retrieval ranking: candidate limit (`limit*4` clamped `20..100`, saturating), RRF fusion with `k=60`, matched-by normalization, soft-label boost (`0.5`), quality-score boost (`0.15`, trusted only, clamp `0..1`), rerank order with last-duplicate-wins semantics, deterministic tie-breaks.
- FTS query sanitizer, project normalization/precedence, write-policy containment/actor/transport/promote decisions, memory tier classification.
- Dump atomizer: BOM stripping, simple YAML frontmatter, tag and hashtag parsing, Markdown heading chunks, 400-word chunks, quality score, title-from-path, Markdown/plain atom construction, content-addressed IDs.
- BloodQL prototype: typed parser/validator producing a query plan for `search`, `recall`, `cite`, `who_knows`.

## What is not ported

- Storage and query execution: SQLite schema/migrations, FTS5, `sqlite-vec`, Postgres/pgvector.
- Ingestion adapters: Markdown/json/NDJSON/inbox/Dayflow/Pond/GitHub connectors, pipeline orchestration, near-dupe passes, inbox finalize. JSON/NDJSON record atomization is not ported.
- Network and services: HTTP routes/auth, MCP server, embeddings, LLM synthesis/rerank calls, daemon polling/watching, export/import, admin keys.
- Rust-embedded Brain UI and packaging/install scripts.
- Host execution of BloodQL plans (typed plan boundary only in this phase).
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
- Binary path: `KURULTAI_BLOOD_CORE_BIN`, else `<repo>/blood/kurultai-core`.
- Host boundary: `src/blood_core.rs`. Calls spawn the Blood binary over stdin/stdout JSON. Storage remains Rust-owned: `quality::gate::evaluate` keeps the Rust path by default; when both compile feature and runtime flag are on, it asks the Rust store for the trusted content-hash match, loads that atom, and sends the gate decision to Blood. If the binary is missing or fails, the host logs a warning and falls back to the Rust gate.
- BloodQL: `BloodCore::plan` accepts only strict typed `BloodQlPlan` or typed `BloodQlError`; unknown fields, including `sql`, are rejected. No host query execution or raw SQL path is wired.
- Gate dispatch is the only production hook in this phase. Blood receives JSON and writes no storage or network calls; SHA-256 is used only for exact content-address lookup, never security.

Build the binary and run the Rust checks:

```bash
export PATH="$HOME/.blood/bin:$PATH"
(cd blood && blood build --release -o kurultai-core)
cargo test --locked --lib
cargo test --locked --features blood-core --lib blood_core
cargo test --locked --features blood-core --test blood_sidecar
cargo test --locked --features blood-core --test blood_hook
```

Current branch results: Rust baseline `242 passed`; feature lib tests `7 passed` (includes 68 Rust-vs-Blood fixtures plus 23 typed BloodQL checks) and full feature lib `249 passed`; sidecar integration `4 passed` including a real temporary SQLite store gate parity check; runtime hook `1 passed`.

## JSON CLI operations

`<binary> <file.json>` runs one of:

`ping`, `fts_sanitize`, `gate`, `normalize_body`, `jaccard`, `merge_conflict`, `bodies_similar`, `survivor`, `merge_additive`, `candidate_limit`, `rrf`, `soft_label_boost`, `quality_boost`, `rerank_order`, `quality_score`, `frontmatter`, `parse_tags`, `hashtag_tags`, `chunk_markdown`, `atomize_markdown`, `atomize_plain`, `project_normalize`, `resolve_project`, `write_policy`, `actor_transport`, `tier_classify`, `bloodql`.

## BloodQL prototype

Grammar:

```
<op> <query> [project <name>] [limit <1..50>] [tags <a,b,c>] [trusted|all]
```

- Ops: `search`, `recall`, `cite`, `who_knows`.
- `<query>` is one quoted or bare token. Quotes support `\"`, `\'`, `\\`, `\n`, `\t`, `\r`.
- Defaults: `limit=10` (`cite` forces `limit=1` and rejects `limit`/`tags`), `trusted=true`, `project=null`, `tags=[]`.
- Result: `{"ok":true,"plan":{...}}` or `{"ok":false,"error":{"code","message"}}`.

BloodQL is a typed front-end plan layer. It does not execute SQL and does not replace SQLite FTS5 or `sqlite-vec`; a host would compile the plan into existing `SearchFilter`/store calls. This phase exposes the validated plan type only: no host execution is wired, and raw SQL is rejected at the boundary.

## Boundaries and safety caveats

- Blood `std.crypto` is early pre-alpha and unaudited. This branch uses `sha256` only for content-addressed atom IDs and parity fixtures, never for authentication, password storage, or signatures.
- The Blood core is deterministic and side-effect-free apart from stdout/stderr. Storage, network, filesystem watching, embedding/LLM calls, and MCP/HTTP transport remain host-owned. The runtime gate hook is off unless the `blood-core` feature is compiled and `KURULTAI_FEATURE_BLOOD_CORE=1` is set.
- Do not treat this branch as a deployable service or a finished rewrite. See `RESEARCH.md` and `PARITY-STATUS.md`.
