# Kurultai Blood core rewrite (experimental branch)

This directory is the isolated Blood rewrite of Kurultai's deterministic core on branch `feat/blood-core-rewrite`. It is not merged to `main`, not released, and not wired into the Rust host.

The Blood package (`package.blood`, toolchain `0.0.23`) compiles to a single static binary with a JSON CLI. It ports pure decision logic from the Rust crate at `82d77bc664ac7a02e2064d2bd480ba39e99c069c` and proves the port against an independent Python reference plus golden fixtures.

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

BloodQL is a typed front-end plan layer. It does not execute SQL and does not replace SQLite FTS5 or `sqlite-vec`; a host would compile the plan into existing `SearchFilter`/store calls. No host execution is wired in this branch.

## Boundaries and safety caveats

- Blood `std.crypto` is early pre-alpha and unaudited. This branch uses `sha256` only for content-addressed atom IDs and parity fixtures, never for authentication, password storage, or signatures.
- The Blood core is deterministic and side-effect-free apart from stdout/stderr. Storage, network, filesystem watching, embedding/LLM calls, and MCP/HTTP transport remain host-owned.
- Do not treat this branch as a deployable service or a finished rewrite. See `RESEARCH.md` and `PARITY-STATUS.md`.
