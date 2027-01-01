---
index: kurultai/v1
folder: src
parent: INDEX.md
updated: 2026-12-30
version: 49
---

# `src`

**Does:** Rust CLI + daemon (main product)
**Up:** [`INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../docs/agent-index.md)

## Children

- [`app/`](app/INDEX.md) — CLI application orchestration
- [`brain/`](brain/INDEX.md) — Agent read-model + graph doctrine
- [`provenance/`](provenance/INDEX.md) — Provenance visibility audit (dry-run)
- [`broker/`](broker/INDEX.md) — Per-device broker daemon: upstream seat session + minted `sess_*` chat keys + `/mcp` relay
- [`config/`](config/INDEX.md) — config.toml load/merge
- [`connectors/`](connectors/INDEX.md) — Source ingest adapters
- [`daemon/`](daemon/INDEX.md) — Poll + fs watch
- [`embed/`](embed/INDEX.md) — Embeddings (cloud / local / null)
- [`export/`](export/INDEX.md) — Export/import packs
- [`governor/`](governor/INDEX.md) — MemOrch-style pre-injection memory governor
- [`hub/`](hub/INDEX.md) — HUB-4 issued keys + write activity (postgres)
- [`http/`](http/INDEX.md) — Daemon HTTP + Brain UI + MCP SSE
- [`ingest/`](ingest/INDEX.md) — Ingest jobs
- [`mcp/`](mcp/INDEX.md) — MCP stdio + agent init
- [`memory/`](memory/INDEX.md) — Memory / tier helpers
- [`ontology/`](ontology/INDEX.md) — Typed property graph helpers
- [`pipeline/`](pipeline/INDEX.md) — Index pipeline
- [`quality/`](quality/INDEX.md) — Trust lanes, promote, near-dupe
- [`query/`](query/INDEX.md) — FTS/hybrid search + RRF
- [`rerank/`](rerank/INDEX.md) — Optional rerank
- [`security/`](security/INDEX.md) — Paths, redaction, hub keys
- [`store/`](store/INDEX.md) — SQLite kernel + optional Postgres hub store
- [`synthesize/`](synthesize/INDEX.md) — ask / who-knows
- [`eval/`](eval/INDEX.md) — retrieval eval runner + metrics + Jev judge
- [`web/`](web/INDEX.md) — ephemeral Perplexity search (`ask --web`)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`activity.rs`](activity.rs) | In-memory activity events for Brain UI / status | — | `src/mcp/brain.rs` | 2026-12-25 | 2 | 2026-12-25 recorded query is clipped (#614) · 2026-08-16 indexed (v1 seed) |
| [`art.rs`](art.rs) | Tono Ring terminal banner art: compact/wide Unicode + ASCII, TTY and width policy | — | `src/main.rs` · `tests/cli_smoke.rs` | 2026-12-29 | 3 | 2026-12-29 KURULTAI_BANNER override; unknown TTY width falls back to compact · 2026-08-16 indexed (v1 seed) |
| [`collections.rs`](collections.rs) | Typed collections: schema validation, property coercion, collection/row CRUD on atoms, relation links, visibility, query | `src/embed` · `src/error` · `src/hashutil` · `src/provenance` · `src/store` · `src/types` · `src/write_policy` | `src/export/mod.rs` · `src/http/collections.rs` · `src/mcp/server.rs` | 2026-12-25 | 2 | 2026-12-25 row vectors record their model (#622) · 2026-12-22 added — typed collections U1 |
| [`receipts.rs`](receipts.rs) | Keep Receipts receiving side: `context_tombstone` preset schema, bulk receipt import, privacy guard (no secret/verbatim sync) | `src/collections` · `src/embed` · `src/store` · `src/write_policy` | `src/http/collections.rs` | 2026-12-27 | 1 | 2026-12-27 added — Keep Receipts tombstone receipt sync |
| [`doctor.rs`](doctor.rs) | kurultai doctor PASS/FAIL/WARN diagnostics | `src/config` · `src/embed` · `src/environment` · `src/error` · `src/mcp` | — | 2026-08-13 | 1 | 2026-08-16 indexed (v1 seed) |
| [`environment.rs`](environment.rs) | KURULTAI_ENV paths (dev/staging/prod store locations) | `src/error` | `src/app/context.rs` · `src/config/loader.rs` · `src/doctor.rs` · `src/logging.rs` · `src/types.rs` | 2026-12-25 | 2 | 2026-12-25 remove unused `requires_embed_api_key` · 2026-08-16 indexed (v1 seed) |
| [`error.rs`](error.rs) | KurultaiError and Result | — | `src/app/context.rs` · `src/config/loader.rs` · `src/config/mod.rs` · `src/connectors/appflowy.rs` · `src/connectors/dayflow.rs` | 2026-07-18 | 1 | 2026-08-16 indexed (v1 seed) |
| [`features.rs`](features.rs) | Versioned feature flags (fts, brain_ui, mcp_http, shared_write, remote_ingest, hub, web_search, blood_core) | — | — | 2026-12-29 | 9 | 2026-12-29 `blood_core` Cargo feature flag (default off) · 2026-12-25 tests follow fallible `set` · 2026-12-25 feature ids match any case · 2026-12-25 env `false` beats stored values · 2026-12-25 stored web_search override · 2026-10-03 `remote_ingest` flag (non-loopback /ingest) · 2026-09-17 `web_search` flag (ask --web) |
| [`hashutil.rs`](hashutil.rs) | Content hashing for incremental index skip | — | `src/connectors/dayflow.rs` · `src/connectors/github.rs` · `src/connectors/pond.rs` · `src/http/auth.rs` · `src/http/ingest.rs` | 2026-12-22 | 3 | 2026-12-22 `hex_encode` shared with OAuth · 2026-08-16 indexed (v1 seed) |
| [`lib.rs`](lib.rs) | Crate root: module graph and public error/env re-exports | — | — | 2026-12-25 | 8 | 2026-12-25 add settings module · 2026-09-17 `eval` + `web` module exports · 2026-09-16 `connect` module export |
| [`logging.rs`](logging.rs) | tracing-subscriber setup | `src/environment` · `src/error` | — | 2026-07-21 | 1 | 2026-08-16 indexed (v1 seed) |
| [`connect.rs`](connect.rs) | `kurultai connect` device-authorization CLI — code → poll → omaseal/key-file → `wire_agent`; persistent seat-id + seat-scoped credential names | `src/error` · `src/mcp` · `src/security` · `src/webui` · `reqwest` | — | 2026-12-25 | 3 | 2026-12-25 clear error on a Cloudflare Access login redirect (#362) · 2026-09-19 seat file `<config>/seat-id` (`{hostname}-{rand}`) + `{lane}-{codename}-{seat}-agent-token` cred names · 2026-09-16 added |
| [`login.rs`](login.rs) | `kurultai login` device-code flow for hosted agent tokens | `src/error` · `reqwest` · `dirs` | — | 2026-09-06 | 1 | 2026-09-06 added |
| [`main.rs`](main.rs) |  CLI entry: init, index, search, ask [--web], eval, daemon [--demo], mcp [--broker], connect, login, export, broker, sweep  | — | — | 2026-12-29 | 29 | 2026-12-29 Blood read dispatch preserved with temporal search filters · 2026-12-29 MCP help guard skips --env/--log values · 2026-12-28 command-scoped lazy index runtime; status/search skip connectors · 2026-12-28 serve opts into lazy reader pool; other commands stay writer-only |
| [`metrics.rs`](metrics.rs) | Prometheus text for GET /api/metrics + client-perf sample store | — | `src/http/mod.rs` | 2026-09-20 | 2 | 2026-09-20 client family: per-metric bounds (fps vs ms), `observe_client` + `ClientReport` for POST /api/metrics/client (#102) · 2026-08-16 indexed (v1 seed) |
| [`project.rs`](project.rs) | project_id namespacing for shared-store sessions (#184) | — | `src/mcp/server.rs` | 2026-08-14 | 1 | 2026-08-16 indexed (v1 seed) |
| [`sweep.rs`](sweep.rs) | Consolidation sweep (U5): content-hash dedupe→supersede, stale ontology prune, tier/quarantine census, Hey report post | `src/memory` · `src/store` · `src/types` | `src/main.rs` · `src/daemon/mod.rs` | 2026-12-29 | 2 | 2026-12-29 skip ontology maintenance when the store has no ontology tables (#630) · 2026-10-04 added (U5) |
| [`types.rs`](types.rs) | KnowledgeAtom, Config, search/ask types, visibility scope, OntologyProposal | `src/environment` | `src/brain/mod.rs` · `src/config/loader.rs` · `src/config/mod.rs` · `src/connectors/appflowy.rs` · `src/connectors/dayflow.rs` · `src/pipeline/mod.rs` · `tests/acceptance_visibility.rs` · `src/ontology/mod.rs` | 2026-12-30 | 10 | 2026-12-30 `SourceKind::Catalog` (#133) · 2026-12-25 `KnowledgeAtom.embed_model` (#622) · 2026-12-25 `OntologyConfig`, `ClassifiedMarker` |
| [`testutil.rs`](testutil.rs) | Test-only process-env isolation: `EnvGuard` serializes `set_var` mutations + restores on drop (nextest-safe) | — | `src/http` tests · `src/app` tests | 2026-09-30 | 1 | 2026-09-30 added for parallel env tests |
| [`selfhost.rs`](selfhost.rs) | `KURULTAI_SELFHOST=1` bootstrap: first-run config (notes source) + minted access key | `src/config` · `src/mcp/init.rs` | `src/main.rs` | 2026-11-07 | 1 | 2026-11-07 added |
| [`webui.rs`](webui.rs) | `kurultai webui` — probe/spawn daemon, print URL, open browser | `src/error` | `src/main.rs` · `src/connect.rs` | 2026-09-16 | 2 | 2026-09-16 `open_browser` pub(crate) for `connect` · 2026-09-15 added (#329) |
| [`provenance.rs`](provenance.rs) | Exact atom lineage + scope matching (`atom_matches_scope`, seat grants) | `src/types` · `src/write_policy` | `src/mcp/brain.rs` · `src/http/ingest.rs` · `src/http/mcp.rs` · `src/pipeline/mod.rs` · `src/store` · `src/provenance/audit.rs` | 2026-12-17 | 2 | 2026-12-17 `atom_matches_scope_with_flag` + scope-for-caller hardening · 2026-12-16 Foundry-inspired ship 1 |
| [`write_policy.rs`](write_policy.rs) | Write provenance + SharedClosed quarantine containment | — | `src/mcp/server.rs` · `src/quality/promote.rs` · `src/provenance.rs` | 2026-12-25 | 3 | 2026-12-25 proposals are attributed to the seat label and codename; stdio keeps the `mcp:` prefix · 2026-12-16 WriteContext device/chat/message hint fields |
| [`openrouter_connect.rs`](openrouter_connect.rs) | OpenRouter OAuth PKCE Connect: S256 verifier/challenge, auth URL, code exchange, pending-state store, 0600 key file, expiry-401 message helper, loopback CLI | `src/error` · `src/security` · `src/webui` · `reqwest` · `sha2` · `base64` | `src/main.rs` · `src/http/openrouter.rs` · `src/embed/mod.rs` · `src/synthesize/mod.rs` | 2026-11-07 | 1 | 2026-11-07 added — no expiry param in OpenRouter docs |
| [`settings.rs`](settings.rs) | Owner settings: overrides, validation, live model and web search wrappers | `src/eval` · `src/rerank` · `src/web` | `src/http/settings.rs` · `src/app` | 2026-12-25 | 3 | 2026-12-25 `set`/`apply` validate · 2026-12-25 repo list bounds, batch apply · 2026-12-25 added |

## Recent

- 2026-12-30 — `src/store/postgres.rs`: postgres feature clippy for default batch ontology test
- 2026-12-30 — `ontology/`, `pipeline/`, `store/`, `tests/`: batched ontology upkeep, one atomic extracted graph write per source run, and rollback/retry coverage
- 2026-12-30 — `connectors/`, `pipeline/`, `config/`, `types.rs`: structured source contract with typed objects/edges and catalog adapter (#133)
- 2026-12-29 — `sweep.rs` / `store/`: Postgres sweep skips ontology maintenance when the store has no ontology tables (#630)
- 2026-12-29 — `blood_core.rs` / `blood_core_tests.rs`: sync main struct fields and Blood fixture counts for the `origin/main` merge.
- 2026-12-29 — `main.rs`: Blood read dispatch preserved with temporal search filters
- 2026-12-28 — add strict Blood ranking validation for soft-label boost, quality boost, and rerank order.
- 2026-12-28 — validate Blood FTS sanitizer output and document runtime FTS wiring.
- 2026-12-28 — added Blood sidecar boundary and differential tests
- 2026-12-29 — perf recovery U7 review fixes: banner env override, unknown-TTY compact fallback, MCP global-flag guard
- 2026-12-29 — perf recovery U7: Tono Ring compact/wide Unicode + ASCII CLI art with TTY, width, NO_COLOR and plain policy
- 2026-12-29 — perf recovery U6: batched markdown neighbor expansion in store/query/brain; required batch method with Postgres team-scope and SQLite multi-chunk tests
- 2026-12-28 — perf recovery U5: persisted scan cursors, processor-scope invalidation, changed-only pipeline/store writes, scoped near-dupe
- 2026-12-28 — CLI commands scope index runtime: reads/status avoid connectors; daemon starts serving before lazy ingest init
- 2026-12-28 — `main.rs`: daemon serve uses lazy reader bootstrap; CLI commands remain writer-only
- 2026-12-28 — `mcp/brain.rs`, `store/`: exact search limits with noisy sources excluded before truncation
- 2026-12-28 — review fixes for batched reconcile steps: lock strength, no idle write lock, stale input hash (#607 U4)
- 2026-12-28 — batched duplicate and pending steps, unchanged atoms unwritten on full index (#607 U4)
- 2026-12-27 — `receipts.rs` added: Keep Receipts tombstone receipt sync into `context_tombstone` collection
- 2026-12-28 — reconcile follow-ups: kept paths, restored rows, config merge (#607 U5)
- 2026-12-27 — reconcile surface: per-source mode, dry run, archive commands, status (#607 U5)
- 2026-12-27 — deleted-file reconcile, off by default (#607)
- 2026-12-27 — duplicate handling for pending and superseded rows (#607 U2)
- 2026-12-27 — folder scan manifest and root identity (#607)
- 2026-12-25 — `src/`, `tests/`, `docs/`: hub scoping review follow-up (#606)
- 2026-12-25 — `src/`, `tests/`, `docs/`: hub team read scoping (#606)
- 2026-12-25 — serialised hub schema setup, lock-timeout retries (#624)
- 2026-12-25 — `store/`, `hub/`: no schema DDL on connect when already applied (#624)
- 2026-12-25 — full index swaps a source atomically (#622)
- 2026-12-25 — query bounds: 4096-char clip, 32-term FTS cap, `/api/atoms` page cap (#614)
- 2026-12-25 — dead code: unused Rust items removed; stale `distill/` link dropped
- 2026-12-25 — `connectors/`, `pipeline/`, `http/`: pid in temp store dir names (#615)
- 2026-12-25 — `postgres.rs`: hub project filters skip rows with unparseable metadata (#612)
- 2026-12-25 — ontology auto-classification at index time (agent-lane proposals), no entities from code, one instance per document
- 2026-12-25 — `features.rs`: feature ids match any case; `main.rs`: index prints good sources before failing
- 2026-12-25 — with `provenance_scope` on, by-id reads and writes, neighbor text, ontology listings, collection rows and activity follow the seat scope
- 2026-12-25 — with `provenance_scope` off, seat writes keep the header device and stored codename
- 2026-12-25 — settings review fixes (PR2)
- 2026-12-25 — `features.rs`: stored web_search override; `lib.rs`: add settings module; `main.rs`: live judge and web search gate; `settings.rs` added
- 2026-12-25 — #115 review: hub keys refused on activity and note writes, blank teams rejected, `/mcp` 401 on a Postgres hub
- 2026-12-25 — `http/`: hub keys are refused on collections routes (#115)
- 2026-12-25 — #115 review: team condition in single-row lookups; hub key role default `viewer`; role docs corrected
- 2026-12-25 — `http/`, `store/`: admin-only device approval; unknown bearers are 401 on Postgres
- 2026-12-25 — `http/`: `/api/remember` guarded under SharedClosed: admin or agent key (quarantined), `agent_id` bound to the key, unknown bearer 401
- 2026-12-25 — `connect.rs`: a Cloudflare Access login redirect fails with a hint to use the API host instead of a JSON parse error (#362)
- 2026-10-02 — U3 zero-LLM edge extraction: `ontology/extract.rs` (`[[links]]`/`@mentions`/frontmatter rels → `references` edges + entity stubs post-upsert); `types.rs`: `OntologyLinkType::References`
- 2026-10-02 — `types.rs`: `Answer.gaps` (serde skip-if-empty, no wire break); `main.rs`: ask prints gaps
- 2026-09-30 — `main.rs`: `daemon --demo` flag + `demo_config_path()` (KURULTAI_DEMO_CONFIG or ./demo/config.toml); demo forces loopback bind, ignores `--bind`
- 2026-09-30 — device broker U1–U3 (plan 2026-09-28-001): `src/broker/` (loopback daemon, `sess_*` SQLite registry, `/mcp` relay w/ `X-Kurultai-*` stamps); `http/mcp.rs` seat-token auth → full surface vs secret → read-only; `mcp --broker` stdio relay; `Config.broker` + `security::read_agent_key`
- 2026-09-23 — prepared `/api/graph` payload (#324): `Store::atom_epoch` mutation counter + `http::graph_cache` serve param-keyed snapshots byte-for-byte; Postgres hub (untrackable epoch) assembles live
- 2026-09-20 — `metrics.rs` gains the client family (browser-reported nav/tier-load/fps/long-task/heap samples → `kurultai_client_*` series + `metrics.client` in `/api/status`); `daemon/mod.rs` gains `WATCH_MIN_INTERVAL` (30s floor between watch-triggered index cycles — sustained inotify streams could no longer hot-loop)
- 2026-09-18 — `eval/review.rs` + `Commands::Review`: pre-merge Jev commit gate (secrets/security/mismatch → exit 1)
- 2026-09-18 — `eval/mod.rs` judge circuit breaker (dead key / insufficient credits → labels-only, flagged); `main.rs` prints disable reason
- 2026-09-17 — `eval/` (runner + metrics + Jev judge), `web/` (Perplexity searcher), `brain.rs` `ask_with_web` + sufficiency gate, `main.rs` `eval` cmd + `ask --web`, `features.rs` `web_search` flag
- 2026-09-16 — `connect.rs` + `main.rs`: `kurultai connect <url>` (RFC 8628 device flow, omaseal/0600 key storage, `wire_agent` reuse) and `agent revoke [--instance-id]`
- 2026-09-15 — `main.rs`/`webui.rs`: `kurultai webui`, init `--key/--key-file/--no-key`, `daemon --bind` (#329)
- 2026-09-15 — `types.rs`: `Config.tier_policy` (serde-skipped, loader-populated) (#325)
- 2026-09-15 — `main.rs`: `brain_from_app` applies `config.tier_policy` (#325)
- 2026-09-15 — board v2 deletes (#320): store `delete_ontology_entity`/`delete_ontology_link`, DELETE routes, write guard covers DELETE
- 2026-09-14 — ontology board human write lane (#316): `http/ontology_write.rs` routes, `ontology/create_entity`+`create_link`, WRITE_ROUTES + agent refusal
- 2026-09-11 — O3 ontology proposal queue (#118): `types.rs` OntologyProposal; `store/` schema v15 + proposal CRUD; `ontology/` submit/decide; `http/proposals.rs` REST; `mcp/server.rs` propose tools
- 2026-09-06 — add `login.rs` and `kurultai login` subcommand; `http/device_auth.rs` device-code endpoints; schema v14
- 2026-09-04 — `http/`, `mcp/`, `ontology/`: message board REST, hey_* MCP tools, schema v12 sync, HubGate fixture updates
- 2026-09-01 — `types.rs`: HUB-5 `SourceConfig::default_visibility_scope` helper (personal/team/company)
- 2026-08-31 — `main.rs`: `init --doctor` diagnostic toggle reuses `doctor` spine
