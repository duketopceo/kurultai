---
index: kurultai/v1
folder: .
updated: 2026-12-30
version: 68
---

# `.`

**Does:** Kurultai repo root — start here
**Up:** — · **Protocol:** [`docs/agent-index.md`](docs/agent-index.md)

## Search recipe

1. Pick a **child folder** below (surfaces).
2. Open that folder's `INDEX.md` — file rows say what it does, needs, and touches.
3. Open the file. Use [`CONCEPTS.md`](CONCEPTS.md) for domain words only.
4. After you edit a file: bump its row (ver / stamp / 3-line changelog) and prepend **Recent** here and on every parent. Then `python3 scripts/audit-agent-index.py`.

Live product queue: [`docs/plans/phase-6-next-work-orders.md`](docs/plans/phase-6-next-work-orders.md) — HUB-5 ✅ (#250) · HUB-6 ✅; next LFG: final stretch to v0.5.0. [`docs/plans/YEAR-1-MILESTONES.md`](docs/plans/YEAR-1-MILESTONES.md) updated 2026-09-01.

## Children

- [`.github/`](.github/INDEX.md) — CI, templates, CODEOWNERS
- [`blood/`](blood/INDEX.md) — Blood rewrite core, parity fixtures, research notes
- [`.compound-engineering/`](.compound-engineering/INDEX.md) — Compound Engineering per-checkout local configuration
- [`.devcontainer/`](.devcontainer/INDEX.md) — Local dev-container dogfood definitions (Debian + Ubuntu)
- [`assets/`](assets/INDEX.md) — Brand assets (owner-selected Tono Ring)
- [`design-lab/`](design-lab/INDEX.md) — UI batch-design scratch: committed prompts, gitignored generated variants
- [`docs/`](docs/INDEX.md) — Product + agent docs
- [`evals/`](evals/INDEX.md) — Retrieval eval golden set + labeling guide
- [`experiments/`](experiments/INDEX.md) — Side-by-side experiments outside the Rust product (Blood slice ports)
- [`launch/`](launch/INDEX.md) — Remotion launch film project ("One brain. Every agent." — 1080p + square + readme loop)
- [`plans/`](plans/INDEX.md) — Legacy root-level plans (prefer docs/plans/)
- [`plugin/`](plugin/INDEX.md) — Agent Zero plugin (tools, daemon proxy, embedded Brain UI)
- [`scripts/`](scripts/INDEX.md) — Install, UI build, closeout, index audit, local perf harness
- [`skills/`](skills/INDEX.md) — Repo-shipped agent skills
- [`src/`](src/INDEX.md) — Rust CLI + daemon (main product)
- [`tests/`](tests/INDEX.md) — Rust integration + acceptance tests
- [`ui/`](ui/INDEX.md) — Built assets rust-embed serves at GET /ui/
- [`web/`](web/INDEX.md) — Next.js + Clerk team app (optional)
- [`website/`](website/INDEX.md) — Brain UI source (Vite) — do not add a second dashboard

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`.coderabbit.yaml`](.coderabbit.yaml) | CodeRabbit: auto-review off | — | — | 2026-08-01 | 1 | 2026-08-16 indexed (v1 seed) |
| [`.dockerignore`](.dockerignore) | Docker build context excludes for the hub image | — | — | 2026-08-29 | 1 | 2026-08-29 HUB-3 hub image context |
| [`.env.example`](.env.example) | Example env vars (API keys, hub bind, eval/web, CLI banner) | — | — | 2026-12-29 | 4 | 2026-12-29 Tono Ring banner env policy · 2026-09-17 eval/web block (`PERPLEXITY_API_KEY`, `KURULTAI_FEATURE_WEB_SEARCH`) · 2026-08-29 hub env block (HUB-3) |
| [`.gitignore`](.gitignore) | Ignored build, env, agent workspace, eval report, design-lab output, worktree paths | — | — | 2026-10-19 | 8 | 2026-10-19 `.worktrees/` (salvaged from docs/tighten-agent-facing-docs) · 2026-09-26 `design-lab/out/` (batch variants are scratch) · 2026-09-18 root `node_modules/` (Argus tooling shim) · 2026-09-17 `evals/reports/` · 2026-09-01 unignore .devcontainer for dogfood · 2026-09-01 add .devcontainer ignore · 2026-08-16 ignore Python __pycache__ · 2026-08-16 indexed (v1 seed) |
| [`.nvmrc`](.nvmrc) | Node 22 pin for website/ui build | — | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`AGENTS.md`](AGENTS.md) | Agent start-here: preferences, daemon/UI facts, MCP wiring | `INDEX.md` · `docs/agent-index.md` | — | 2026-10-19 | 4 | 2026-10-19 ui rebuilds require node 22 (hash parity w/ CI) · 2026-09-05 hosted brain + ontology promote notes · 2026-08-16 point agents at INDEX.md · 2026-08-16 indexed (v1 seed) |
| [`CHANGELOG.md`](CHANGELOG.md) | Shipped crate versions and unreleased hub notes | — | 2026-12-29 | 15 | 2026-12-29 v0.8.0 release notes (#634, #637-#641) · 14 | 2026-12-28 Blood extract filter note · 2026-12-28 reconcile locking note (#607) · 2026-12-28 reconcile performance entry (#607) |
| [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md) | Contributor covenant | — | — | 2026-07-22 | 1 | 2026-08-16 indexed (v1 seed) |
| [`CONCEPTS.md`](CONCEPTS.md) | Shared domain vocabulary (atoms, hub, FTS-first, ontology, golden set, judge, web augmentation) | — | — | 2026-12-29 | 4 | 2026-12-29 Tono Ring vocabulary and banner policy · 2026-09-17 golden set / judge / web augmentation terms · 2026-08-29 Hub paragraph points at railway-hub.md |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | Dev setup, tests, PR and architecture guidelines | `INDEX.md` · `docs/agent-index.md` | — | 2026-09-15 | 4 | 2026-09-15 FEATURE_MATRIX sync-contract note (#329) |
| [`Cargo.lock`](Cargo.lock) | Locked Rust dependency graph for reproducible CI | — | 2026-12-29 | 2 | 2026-12-29 bump kurultai package to 0.8.0 · 1 | 2026-08-16 indexed (v1 seed) |
| [`Cargo.toml`](Cargo.toml) | Rust crate manifest (v0.7.0) and optional features | — | 2026-12-29 | 9 | 2026-12-29 bump to v0.8.0 · 8 | 2026-12-29 release codegen-units = 1 for binary size · 2026-12-25 drop duplicate `tempfile` dev-dependency · 2026-10-06 bump to v0.7.0 (#415) |
| [`Dockerfile`](Dockerfile) | Multi-stage hub image (`--features postgres`) | `docs/deploy/railway-hub.md` | `docker-compose.hub.yml` | 2026-08-29 | 1 | 2026-08-29 HUB-3 Railway/compose image |
| [`FEATURE_MATRIX.md`](FEATURE_MATRIX.md) | Kurultai Feature Matrix (KHAN-251) | — | — | 2026-09-15 | 2 | 2026-09-15 ported from kurultai-private + sync-contract note (#329) |
| [`INSTALL_GUIDE.md`](INSTALL_GUIDE.md) | Kurultai Install Guide (macOS) | — | 2026-12-29 | 3 | 2026-12-29 version refs v0.8.0 · 2 | 2026-10-19 version refs v0.4.1 → v0.7.0 (stale 2 releases) · 2026-08-16 indexed (v1 seed) |
| [`LICENSE`](LICENSE) | AGPL-3.0-only license | — | — | 2026-10-15 | 2 | 2026-10-15 MIT → AGPL-3.0-only (#443) · 2026-08-16 indexed (v1 seed) |
| [`DESIGN.md`](DESIGN.md) | Design direction proposal "Council Ring": tokens, glyphs, motion, surfaces | docs/design/bases/linear.DESIGN.md | website/src/next tokens | 2026-10-10 | 1 | 2026-10-10 created (repo program) |
| [`README.md`](README.md) | Recruiter-clean product README: what/why/run/architecture/status | — | 2026-12-29 | 8 | 2026-12-29 v0.8.0 release refs and status row · 7 | 2026-12-29 document Tono Ring, banner env override, width fallback · 2026-09-12 link ROADMAP.md in Status · 2026-09-11 v0.6.0 release stack facts |
| [`ROADMAP.md`](ROADMAP.md) | Living audience roadmap: solo → team → company stages, exit criteria, non-goals | `docs/plans/2026-10-05-001-docs-program-roadmap-plan.md` · `docs/plans/2026-10-10-001-docs-program-overlay-plan.md` · `docs/plans/2026-12-16-001-feat-foundry-inspired-governance-provenance-plan.md` · `docs/plans/2026-11-07-001-feat-brain-v2-explorable-wireframe-plan.md` · `docs/plans/YEAR-1-MILESTONES.md` | `README.md` | 2026-12-29 | 3 | 2026-12-29 refresh live issue state after v0.8.0; 25 open issues, 0 open PRs · 2026-10-05 lists program roadmap plan first · 2026-09-12 created — issue #122 |
| [`SECURITY.md`](SECURITY.md) | Vulnerability reporting | — | — | 2026-07-22 | 1 | 2026-08-16 indexed (v1 seed) |
| [`argus-reviewer.config.ts`](argus-reviewer.config.ts) | Argus reviewer config — code-review-only (`run: 'false'`), OpenRouter BYOK, Jev secrets adjudication on | `.github/workflows/argus-reviewer.yml` · `package.json` | — | 2026-09-18 | 1 | 2026-09-18 Argus PR review wiring |
| [`config.example.toml`](config.example.toml) | Example config.toml for sources and apps | — | — | 2026-12-29 | 7 | 2026-12-29 KURULTAI_BANNER override comment · 2026-12-27 source `reconcile` key (#607) · 2026-12-25 `[ontology]` |
| [`docker-compose.yml`](docker-compose.yml) | Self-host quick start: `docker compose up -d`, zero keys | `ghcr.io/duketopceo/kurultai` | `docs/self-host.md` | 2026-11-07 | 1 | 2026-11-07 added |
| [`docker-compose.local-embed.yml`](docker-compose.local-embed.yml) | Override: build with on-device ONNX embeddings | `deploy/server-001/Dockerfile.solo` | — | 2026-11-07 | 1 | 2026-11-07 added |
| [`docker-compose.hub.yml`](docker-compose.hub.yml) | Local pgvector + hub daemon proof of Railway recipe | `Dockerfile` · `docs/deploy/railway-hub.md` | — | 2026-08-29 | 1 | 2026-08-29 HUB-3 compose proof |
| [`package.json`](package.json) | npm shim — anchors `argus-reviewer-e2e@0.2.0` (npm release) so the Argus action's `npm ci`/`npx` resolve; not a JS app | `.github/workflows/argus-reviewer.yml` | `package-lock.json` · `.gitignore` | 2026-09-21 | 2 | 2026-09-21 re-pinned git SHA → npm 0.2.0 (Jev-bearing release) · 2026-09-18 Argus PR review wiring |
| [`package-lock.json`](package-lock.json) | Lockfile for the Argus tooling shim — resolves `argus-reviewer-e2e@0.2.0` from npm | `package.json` | — | 2026-09-21 | 2 | 2026-09-21 re-pinned git SHA → npm 0.2.0 · 2026-09-18 Argus PR review wiring |
| [`rust-toolchain.toml`](rust-toolchain.toml) | Rust toolchain pin | — | — | 2026-07-18 | 1 | 2026-08-16 indexed (v1 seed) |

## Recent

- 2026-12-30 — `src/store/postgres.rs`: postgres feature clippy for default batch ontology test
- 2026-12-30 — `src/ontology/`, `src/pipeline/`, `src/store/`, `tests/`: batched ontology upkeep, one atomic extracted graph write per source run, and rollback/retry coverage
- 2026-12-30 — structured source contract (#133): optional atoms plus typed objects/edges, JSON catalog adapter, validation, docs and tests
- 2026-12-29 — Postgres `sweep` skips ontology maintenance when the store has no ontology tables (#630)
- 2026-12-29 — `ROADMAP.md` refreshed after v0.8.0: closed items marked landed, live 25 issues grouped by stage, stale issue links removed
- 2026-12-29 — v0.8.0 release prep: crate/website versions → 0.8.0; CHANGELOG, README, install docs, active indexes; Brain UI rebuilt
- 2026-12-29 — sync `origin/main` into `feat/blood-core-rewrite`; Blood runtime dispatch preserves main retrieval degradation, scoping, and temporal filters
- 2026-12-28 — Blood FTS sanitizer runtime wiring, Unicode whitespace fix, and read-test/index coverage.
- 2026-12-29 — perf recovery U7 review fixes: KURULTAI_BANNER env override disables plugin art, unknown TTY width falls back to compact, MCP help guard skips global value flags, docs/indexes updated
- 2026-12-29 — perf recovery U7: owner-selected Tono Ring CLI banner (compact/wide, Unicode/ASCII), width/TTY policy, docs and CLI smoke tests
- 2026-12-29 — perf recovery U8 review: `--size` stops cargo-bloat process tree on timeout before restore; Windows uses `kurultai.exe`
- 2026-12-29 — perf recovery U8 simplify: `--size` follows `CARGO_TARGET_DIR`, rejects non-workspace `--binary`, restores stripped release binary atomically; shared result helpers
- 2026-12-29 — perf recovery U8: locked clippy/Blood checks, one coverage test pass, local `--size` report; release `codegen-units = 1` cuts binary to 18,512,480 bytes (17.65 MiB)
- 2026-12-29 — perf recovery U6: batched markdown neighbor expansion with one post-expansion hub lane filter; required batch method and Postgres team-scope test
- 2026-12-28 — perf recovery U5: persisted incremental scan cursors and processor scope; no-op index returns before gate, changed-only writes and maintenance
- 2026-12-28 — perf recovery U4: read/status commands build no index runtime or connectors; daemon serves health before lazy ingest init
- 2026-12-28 — perf recovery U3: default SQLite store opens zero readers; HTTP serve uses a lazy capped reader pool
- 2026-12-28 — `scripts/bench/`: reproducible local perf harness with temp fixture, limit checks, RSS, and JSON summary
- 2026-12-28 — Kurultai search: noisy sources excluded before limits; SQLite KNN widens to exhaustion
- 2026-12-28 — stale code removed from `website/`, `ui/` rebuilt, stale doc references fixed
- 2026-12-28 — `experiments/blood/`: Blood `extract` skips code-like `@` tokens as Rust does; new oracle cases
- 2026-12-27 — `docs/plans/2026-12-27-001`: hot cache and search/recall hard abstain plan
- 2026-12-28 — review fixes for batched reconcile steps: lock strength, no idle write lock, stale input hash (#607 U4)
- 2026-12-28 — batched duplicate and pending steps, unchanged atoms unwritten on full index (#607 U4)
- 2026-12-28 — reconcile follow-ups: kept paths, restored rows, config merge (#607 U5)
- 2026-12-27 — reconcile surface: per-source mode, dry run, archive commands, status (#607 U5)
- 2026-12-27 — deleted-file reconcile, off by default (#607)
- 2026-12-27 — duplicate handling for pending and superseded rows (#607 U2)
- 2026-12-27 — `src/`, `tests/`, `docs/`: folder scan manifest (#607)
- 2026-12-25 — `src/`, `tests/`, `docs/`: hub scoping review follow-up (#606)
- 2026-12-25 — `src/`, `tests/`, `docs/`: hub team read scoping (#606)
- 2026-12-25 — serialised hub schema setup, lock-timeout retries (#624)
- 2026-12-25 — `src/`: no schema DDL on connect when already applied (#624)
- 2026-12-25 — full index swaps a source atomically (#622)
- 2026-12-25 — query bounds: 4096-char clip, 32-term FTS cap, `/api/atoms` page cap (#614)
- 2026-12-25 — dead code removed (Rust, website, deploy template); stale index links fixed
- 2026-12-25 — `src/`, `tests/`: pid in temp store dir names (#615)
- 2026-12-25 — `postgres.rs`: hub project filters skip rows with unparseable metadata (#612)
- 2026-12-25 — design system: self-hosted fonts, one token set, shared components
- 2026-12-25 — with `provenance_scope` on, by-id reads and writes, neighbor text, ontology listings, collection rows and activity follow the seat scope
- 2026-12-25 — with `provenance_scope` off, seat writes keep the header device and stored codename
- 2026-12-25 — settings review fixes (PR2)
- 2026-12-25 — ontology bulk decide hardening across `src/` and `website/src/` (#540)
- 2026-12-25 — settings page, settings API, agent access controls (PR2)
- 2026-12-25 — #115 review: hub keys refused on activity and note writes, blank teams rejected, `/mcp` 401 on a Postgres hub
- 2026-12-25 — hub keys are refused on collections routes (#115)
- 2026-12-25 — #115 hub RBAC review fixes: team-scoped single-row lookups, `viewer` column default, accurate role docs
- 2026-12-25 — admin-only device approval (`src/http`), Postgres unknown-bearer 401 (`src/store`), docs
- 2026-12-25 — `docs/deploy.md`: who may `POST /api/remember`
- 2026-12-25 — `tests/`: `/api/remember` write-route cases
- 2026-12-25 — `src/http/`: `/api/remember` guarded under SharedClosed: admin or agent key (quarantined), `agent_id` bound to the key, unknown bearer 401
- 2026-12-25 — `kurultai connect` names a Cloudflare Access login redirect instead of failing to parse HTML (#362)
- 2026-12-25 — ontology board renders in `/ui/?brain=v1` (#604)
- 2026-12-25 — `src/`: search degraded arms reported
- 2026-12-25 — `/api/open`: custom header required, HEAD refused, not mounted with OAuth or admin token
- 2026-12-25 — `.github/workflows/argus-reviewer.yml`: check out PR head for reliable review binding
- 2026-12-25 — Blood `dump`, `extract` and `gaps` match Rust trim, bracket, quote and lowercase rules; `extract` scans in one pass
- 2026-12-25 — PR1 review fixes: admin-token compare, `can_post`, team-scoped atom list, Access JWT claims, repo sync guards
- 2026-12-25 — `experiments/blood/oracle/Cargo.lock` refreshed after rebase onto main dep bumps
- 2026-12-25 — `experiments/blood/`: side-by-side Blood ports of six pure slices (RRF ids, metrics, extract parse, dump markdown parse, tier classify, gaps); Rust stays the oracle
- 2026-12-22 — MCP OAuth server (`feat/mcp-oauth`): per-approver seats, stable grace refresh, DCR cap eviction, Cursor callback
- 2026-12-22 — typed collections U1: `src/collections.rs` + HTTP routes + MCP tools (`collection_list`, `collection_query`, `row_upsert`) + SQLite schema v20 `collections` table + tests
- 2026-12-17 — Ontology UI class counts + proposal queue defaults (#564); store/http class-count queries
- 2026-12-03 — O3 ontology proposal bulk approve/reject: `POST /api/ontology/proposals/decide-bulk`, review queue multi-select (see `src/http/proposals.rs`, `website/`)
- 2026-11-09 — Brain ribbon-field background + lane default themes (see website/)
- 2026-11-09 — Connect an agent panel + live OpenRouter key reload (see src/, website/)
- 2026-11-07 — repo cleanup: ACCEPTANCE_REPORT/INSTALL_REPORT/hey.md moved to `docs/archive/`; root AGENT_SETUP_PROMPT.md removed (use `docs/AGENT_SETUP_PROMPT.md`); plan statuses stamped; FEATURE_MATRIX de-privatized
- 2026-10-19 — repo cleanup: 10 dependabot PRs merged (cargo×5, web×4, website vite pending); issues #116/#117/#122/#132 closed as shipped, #137/#140 status-updated to current brain doctrine; 14 dead remote branches + 6 local deleted (mesh-schema kept — unique unmerged work); version refs reconciled to v0.7.0 (version.ts, INSTALL_GUIDE, AGENT_SETUP, mac-dev, skill readme), CHANGELOG gains missing 0.7.0 section, `.gitignore` `.worktrees/`, INSTALL_REPORT historical banner, LICENSE row → AGPL
- 2026-10-07 — `docs/plans/2026-10-07-001`: multi-vector late-interaction embed plan (pplx-embed-v2-late rerank lane, `MultiVectorEmbedder` + `atoms_multivec` sidecar, fastembed/http backends, dense v1 primary untouched); tracking issue #424
- 2026-10-06 — explainer film: `launch/src/videos/kurultai/explainer/` — "how does an agent remember between sessions?" (~80s, diagram-first, VO-timed draft); Diagram.tsx primitives
- 2026-10-05 — launch film v3 3D-brain cut: `launch/src/videos/kurultai/v3/` (7 beats, ~28s) + `launch/src/core/Brain3D.tsx` R3F primitive (cortex hull, emissive neurons, edge pending/supersede states); `@remotion/three`+`three`+r3f deps
- 2026-10-05 — `docs/plans/2026-10-05-001` program roadmap plan added; `ROADMAP.md` links it first
- 2026-10-05 — `launch/` Remotion film project added (PR #411)
- 2026-10-04 — competitive sweep phase closed: `docs/plans/phase-7-competitive-sweep-complete.md` wrap-up; plan 2026-10-01-001 marked complete
- 2026-10-04 — U5 nightly consolidation sweep (competitive-sweep finale): `kurultai sweep` folds content-hash dupes into canonical atoms via supersede, prunes stale ontology links/entities, reports tier+quarantine census to Hey `kurultai-sweep` thread; daemon runs it after each nightly full sync
- 2026-10-03 — `remote_ingest` feature flag: secret-authenticated non-loopback `POST /ingest` (`src/http/ingest.rs` gate + peer audit log, `src/features.rs` catalog, `build_ingest_app` env parity); personal compose enables `KURULTAI_FEATURE_REMOTE_INGEST` for dayflow sync
- 2026-10-03 — U4 supersede/bi-temporal-lite (sweep): `supersedes:` frontmatter marks atoms at index time; excluded from default search/ask; `--as-of`/`--include-superseded` flags on both; schema v17
- 2026-10-02 — zero-LLM edge extraction (sweep U3): `src/ontology/extract.rs` turns `[[wiki-links]]`/`@mentions`/frontmatter `related:` into `references` edges + entity stubs at index time; new `OntologyLinkType::References`
- 2026-10-02 — gap-aware ask (sweep U2): `Answer.gaps` + `src/query/gaps.rs` deterministic analyzer (zero/thin/quarantine-only coverage, unmatched salient terms); wired into both ask paths + CLI
- 2026-10-02 — `embed.backend = "perplexity"`: new PerplexityEmbedder (src/embed/perplexity.rs) decodes the API's int8-base64 vectors; verified live on the 208-atom demo corpus at dim 1024
- 2026-10-01 — demo seed data (`feat/demo-seed`): +9 Meridian fixture atoms, `demo/seed.sh` + `entrypoint.sh` (boot-time Hey thread, ontology entities/links, pending `promote_atom` proposal); `demo/Dockerfile` gains curl + seed entrypoint
- 2026-10-01 — competitive feature sweep plan (`docs/plans/2026-10-01-001`): pplx-embed backend, gap-aware ask, zero-LLM edge extraction, supersede chains, nightly sweep
- 2026-09-30 — `daemon --demo` (U4, portfolio-hub #43): isolated fixture-corpus mode — `demo/` (config + 6 tagged atoms + tunnel/Access runbook), `docker-compose.demo.yml`, `demo_config_path()` in `main.rs`; loopback-forced, `--bind` ignored
- 2026-09-30 — device broker U1–U3 (plan `docs/plans/2026-09-28-001`): `src/broker/` loopback daemon holds the upstream seat session and mints per-chat `sess_*` keys; `POST /mcp` relays upstream with `X-Kurultai-{agent,chat,session,device}` stamps; upstream `/mcp` now accepts registered seat tokens (full surface) alongside shared-secret read-only; `mcp --broker` is the agent stdio lane; `[broker]` config + `security::read_agent_key` added
- 2026-09-26 — UI rebuild units U1–U3 scaffold: `docs/design/` (teardown definitions — 3-palette clash + fake-data findings; research bases) + `design-lab/` (4 surface prompts) + `scripts/ui-batch.mjs` OpenRouter runner; batch generation + stitching remain
- 2026-09-25 — UI/UX teardown + rebuild plan (`docs/plans/2026-09-25-001`): teardown inventory → definitions doc → ThreeUI/VoltOps/bolt.new research → batch Kimi/GPT design gen → stitched `ui-next` → local preview gate → tagged ~v0.6.5 cutover; Brain concept kept, frontend-only
- 2026-09-23 — `/api/graph` prepared payload (#324): publish-on-mutation via `Store::atom_epoch`, param-keyed `graph_cache` serves nodes byte-for-byte; hub stores (epoch `u64::MAX`) stay live
- 2026-09-21 — Argus action re-pin `@v0.2.0` → full SHA `75492b8a` on `fix/argus-sha-pin` (mutable tag held `OPENROUTER_API_KEY` + write scopes; flagged by live dogfood review)
- 2026-09-21 — Argus shim re-pin on `feat/argus-pr-review`: `package.json`/`package-lock.json` git SHA → npm `argus-reviewer-e2e@0.2.0`, action `uses:` → `duketopceo/Argus/action@v0.2.0`; picks up the Jev stack (triage/secrets adjudication) the config already enables
- 2026-09-20 — Wave H kickoff (`docs/plans/2026-09-20-001`): client perf telemetry (#102 — `POST /api/metrics/client` + `website/src/perf.ts` reporter: nav/tier-load/fps/long-tasks/heap per tier) + `WATCH_MIN_INTERVAL` 30s floor on watch-triggered index cycles (sustained inotify streams hot-looped at ~824% CPU)
- 2026-09-19 — mobile overflow fix (`styles.css`): dead `.nav-links` selector → `.topbar-nav`; wrap rules moved after base rules (cascade order bug, found by E2E scrollWidth probe at 390px)
- 2026-09-19 — Hey board repair round 2: active-thread hop fixed in `HeyPanel` (id-vs-name resolution — UUID-named threads stole selection); `Chatboard` gains whole-thread `kb-expanded` overlay via `createPortal` + 8-char UUID labels; `hey.rs` `resolve_thread_id` prefers `get_thread(id)` over name; `ui/` rebuilt
- 2026-09-18 — Hey rail spacing repair (`website/src/styles.css` + rebuilt `ui/`): `.panel-head` rule added (Hey/Proposals headers unstyled), kanban stacks vertically in rail, threads chip row, ellipsis fix
- 2026-09-18 — Jev first-class: `[judge]` config (enabled/model), `/api/ask` + MCP `ask` `web` flag → `ask_with_web`, `status` judge line, `judge_from_config` in `brain_from_app`.
- 2026-09-18 — Argus reviewer PR wiring on `feat/argus-pr-review`: `.github/workflows/argus-reviewer.yml` (pinned action, `run: 'false'` review-only), root `package.json`/`package-lock.json` npm shim (git-pinned `argus-reviewer-e2e`), `argus-reviewer.config.ts`, `.gitignore` root `node_modules/`; `OPENROUTER_API_KEY` repo secret added 2026-09-21
- 2026-09-17 — retrieval evals + `ask --web` shipped on `feat/retrieval-evals`: `evals/` golden set, `src/eval/` (runner+metrics+Jev judge), `src/web/` (Perplexity), `kurultai eval` + `ask --web`, `web_search` feature flag.
- 2026-09-17 — `docs/plans/2026-09-17-001` retrieval evals + `ask --web` plan: frozen golden set, `kurultai eval` HTTP runner (Recall@k/P@k/MRR/nDCG, noise exclusion), Jev judge via OpenRouter decisions API (env-gated, pinned `typesafe/jev-1.13`), opt-in ephemeral `ask --web` Perplexity REST augmentation.
- 2026-09-17 — UI polish + E2E pass: Brain density attenuation (sprite/edge/corona/soma scale with `sizeScale` — dense tiers no longer fuse white), thin dark scrollbars, floating inspector clears command rail, Hey solo write path (`require_writer` → `luke`/local when zero auth configured); `ui/` rebuilt.
- 2026-09-16 — `feat/connect-device-flow`: `kurultai connect <url>` RFC 8628 device auth — `POST /api/device/code|token`, `/connect` approval page (CF Access → hub key → loopback), schema v16 `agent_seats` (codename+instance_id keys, no `codename-2`), omaseal/0600-key storage, `wire_agent` reuse, `agent revoke`, 401 `run kurultai connect` hint.
- 2026-09-15 — zero-friction solo path (#329): `init --key/--key-file/--no-key` + key file fallback (0600), `kurultai webui` (spawn/poll/open/--print-url), `daemon --bind` incl. `tailscale` 100.x resolution + non-loopback warning, `FEATURE_MATRIX.md` ported from private.
- 2026-09-15 — Wave H serve-path hardening milestone: issues #323-#326 (versioning, prepared payload, tier policy, reindex outbox) + `docs/plans/phase-6-next-work-orders.md` update.
- 2026-09-15 — `feat/tier-policy-rules` (#325): `[tiers]`/`[[tiers.rule]]` config → `TierPolicy.rules` + `classify_atom`; BrainService wired via `brain_from_app`.
- 2026-09-15 — ontology board v2 (#320): store deletes + `DELETE /api/ontology/entity|link/{id}` (human lane, DELETE added to write guard); board edge menu + delete-entity confirm + Escape; `ui/` rebuilt
- 2026-09-14 — Flowsint-style ontology board shipped (#316): `website/` `@xyflow/react` board replaces 3D ontology layout; `src/http/ontology_write.rs` human-lane entity/link writes (agents refused); `src/ontology` create_entity/create_link; `ui/` rebuilt
- 2026-09-14 — `docs/plans/2026-09-14-001` Flowsint-style ontology board plan (#316): ontology toggle → 2D `@xyflow/react` board; needs human entity/link write lane
- 2026-09-13 — v2 Brain dashboard chrome: top-pill search + tier/horizon controls, right Command rail (Hey/Repos/Logs/Settings), bottom Mission Control (Pulse/Focus/Synthesize/Ask), floating inspector, Settings + Logs tabs; `ui/` rebuilt
- 2026-09-12 — neuron motif implemented (plan 2026-09-12-001): `dendrite.ts` faceted soma + procedural corona, `spikes.ts` traveling activity-encoded spikes, hover stimulation; `ui/` rebuilt; 48 website tests green
- 2026-09-12 — `docs/plans/2026-09-12-001` Brain neuron-motif visual language plan (soma + dendrite corona + traveling spikes; first-principles derivation; visual-only scope)
- 2026-09-12 — Brain cortex doctrine rebalance (`website/src/brain/BrainView.ts` + `ui/` rebuild): pale-white nodes over deep black, tighter halos, per-synapse shimmer/zap
- 2026-09-12 — `ROADMAP.md` created (issue #122): living solo → team → company audience roadmap; README Status links it
- 2026-09-11 — O3 ontology proposal/approval queue (#118): schema v15 `ontology_proposals`, `submit_proposal`/`decide_proposal`, `/api/ontology/proposals*` REST (agents propose, humans decide), MCP `ontology_propose`/`ontology_proposals`, Brain UI review queue panel
- 2026-09-11 — v0.6.0 release prep: crate/website versions → 0.6.0, CHANGELOG, README, ci.yml runs all website tests
- 2026-09-11 — `kurultai init --config` fix merged (#310); public→private sync
- 2026-09-06 — `src/http/cf_access.rs` new: verified Cloudflare Access JWT satisfies hub auth for human browser login (Google/OTP via Access, no API-key paste); `KURULTAI_CF_ACCESS_TEAM` + `KURULTAI_CF_ACCESS_AUDS`; `HubGate.cf_access` + `authorize_bearer` split in `auth.rs`
- 2026-09-06 — docs/plans: added 002 Brain 0→100 showcase + A2A chatboard plan (ce-plan)
- 2026-09-05 — AGENTS.md: hosted brain + ontology promote notes; index row bump
- 2026-09-05 — website/ui: tiered graph fetch (api.ts GraphQuery + load-tier limits) and rebuild
- 2026-09-03 — `docs/plans/2026-09-03-001-feat-agent-message-board-plan.md` added
- 2026-09-01 — add `.devcontainer/` dogfood setup: Dockerfile + docker-compose + INDEX, unignore for sharing
- 2026-09-01 — track `.compound-engineering/config.local.yaml`, add `.devcontainer/` to `.gitignore`
- 2026-09-01 — v0.5.0 Team released: GitHub tag + release created; queue + Year-1 milestones marked shipped
- 2026-09-01 — v0.5.0 release prep: crate/Cargo.toml → 0.5.0, CHANGELOG, README, index
- 2026-09-01 — HUB-5 ✅ (#250) · HUB-6 ✅; final stretch to v0.5.0 plan + queue cleanup
- 2026-09-01 — HUB-5: source-level `default_visibility_scope` tagged at ingest (`src/types.rs` · `src/pipeline/mod.rs` · `config.example.toml`)
- 2026-08-31 — `Cargo.toml`: release profile with thin LTO + strip symbols (18M → 15M)
- 2026-08-31 — `main.rs`: `init --doctor` reuses `doctor` diagnostic spine
- 2026-09-01 — live queue: HUB-4 ✅ (#247); **next LFG = HUB-5** (#180)
- 2026-08-31 — added `tests/stress_http.rs` — 1000 request mixed-load HTTP stress test
- 2026-08-31 — review fixes: auth DB 500s, reason length, team atom validation, shared hub DDL
- 2026-08-31 — `.github/CODEOWNERS`: require @duketopceo approval for all repo changes
- 2026-08-31 — HUB-4: ensure hub_activity table migrates alongside hub_api_keys
- 2026-08-29 — CLI smoke unsets ambient hub flag so Postgres CI job stays solo
