<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/wordmark-dark.svg">
    <img src="assets/brand/wordmark.svg" alt="Kurultai" height="44">
  </picture>
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-AGPL--3.0-blue.svg" alt="License: AGPL-3.0"></a>
  <a href="https://www.rust-lang.org"><img src="https://img.shields.io/badge/rust-stable-orange.svg" alt="Rust"></a>
  <a href="https://github.com/duketopceo/kurultai/releases/latest"><img src="https://img.shields.io/github/v/release/duketopceo/kurultai" alt="Release"></a>
</p>

**Assemble what you know, from wherever it lives.**

Kurultai indexes your notes, chats, JSON dumps, Dayflow, Pond and local code checkouts into one local SQLite store, then gives agents and people cited search and answers over CLI, HTTP and MCP, with excerpts and sources instead of whole-vault dumps.

> Brand direction: Tono Ring, selected by the owner on 2026-12-29 (`assets/brand/`, `DESIGN.md`).
> TODO: add a Brain UI screenshot captured from `kurultai daemon` (`/ui/`).

| | |
|---|---|
| **Author** | [Luke Kimball](https://github.com/duketopceo) |
| **Repo** | Public — [github.com/duketopceo/kurultai](https://github.com/duketopceo/kurultai) |
| **Release** | [v0.8.0](https://github.com/duketopceo/kurultai/releases/tag/v0.8.0) (crate `0.8.0`) |

## Why

Knowledge lives in markdown folders, agent transcripts, JSON exports, and git trees. Kurultai pulls those sources into a local brain with hybrid search, quality gates, and agent wiring so Cursor, Claude, Codex, and Hermes can recall what you already wrote — with source citations.

FTS search works with **no API key**. Vector recall, reranking, and LLM `ask` use **OpenRouter** with one `OPENROUTER_API_KEY` (local ONNX embeddings are an opt-in alternative).

## Quick start

**Docker, zero keys:** `docker compose up -d`, then open <http://127.0.0.1:8421/ui/> (first-run onboarding; keyword search works with no API keys). Offline embeddings, TLS, backups and upgrades: [docs/self-host.md](docs/self-host.md).

**Native install:**

**Install** (macOS / Linux — release binary or `cargo install`):

```bash
curl -fsSL https://raw.githubusercontent.com/duketopceo/kurultai/main/scripts/install.sh | bash
```

From source ([Rust stable](https://rustup.rs)):

```bash
cargo install --git https://github.com/duketopceo/kurultai --tag v0.8.0 --locked
```

**OpenRouter** (full brain — one key for embeddings, rerank, and LLM `ask`):

```bash
export OPENROUTER_API_KEY=sk-or-...   # or KURULTAI_API_KEY
```

That single key routes embeddings (`openai/text-embedding-3-large`), optional rerank, and LLM `ask` (`openai/gpt-4o-mini`) through OpenRouter. FTS search still works without it; vectors + rerank + LLM `ask` need the key.

**Run** (solo markdown folder + config):

```bash
export KURULTAI_ENV=dev          # optional — store under ~/.local/share/kurultai/dev/

kurultai init --docs             # ~/Documents/kurultai (or ~/kurultai) + config
kurultai index --full
kurultai search "welcome" --limit 10
kurultai ask "what is in my notes?"   # extractive without an API key
kurultai status

kurultai mcp                     # stdio MCP for agents
kurultai daemon --port 8421      # HTTP API + Brain UI → http://127.0.0.1:8421/ui/
```

Windows: `irm …/scripts/install.ps1 | iex`. Longer setup notes: [`docs/mac-dev.md`](docs/mac-dev.md), [`INSTALL_GUIDE.md`](INSTALL_GUIDE.md).

**Tag gate:** markdown atoms need ≥1 tag (YAML `tags:` or a dedicated hashtag line like `#vpn #notes`). Untagged writes land in quarantine; promote after fixing: `kurultai promote <atom_id>`.

**Pack / restore:** `kurultai export -o brain.kurultai` · `kurultai import brain.kurultai [--combine]`

## CLI banner

`init` and `status` use the compact Tono Ring banner; human `--help` uses the wide one. Wide art needs 80 columns, compact needs 40, and narrower terminals show none. Default `[cli] banner = "auto"` prints art only on an interactive stdout TTY; pipes and non-TTY output stay art-free. `mcp` never prints art.

`NO_COLOR` keeps the monochrome Unicode art. `--plain` or `KURULTAI_PLAIN=1` selects the ASCII fallback. Set `[cli] banner = true` to opt into art on non-TTY output when width allows, or `false` to disable it. `KURULTAI_BANNER=off` overrides the config for machine consumers; unknown TTY width falls back to compact art.

## Architecture

```
Sources (markdown · json · inbox · dayflow · pond · github)
        ↓ connectors + quality gate
SQLite store (FTS5 + sqlite-vec) — hot / warm / cold tiers
        ↓ hybrid search (FTS ∥ vector → RRF → optional rerank)
CLI · axum daemon (/api/*) · MCP stdio · Brain UI (embedded)
```

| Layer | Implementation |
|-------|----------------|
| **Core** | Rust — CLI + library (`src/`) |
| **HTTP daemon** | [axum](https://github.com/tokio-rs/axum) — `/api/*`, optional `POST /ingest`, MCP HTTP/SSE |
| **Store (default)** | SQLite + FTS5 + [sqlite-vec](https://github.com/asg017/sqlite-vec) |
| **Search** | FTS ∥ vector → reciprocal rank fusion → soft-label boost → optional rerank |
| **OpenRouter** | One `OPENROUTER_API_KEY` (or `KURULTAI_API_KEY`) — embed `openai/text-embedding-3-large`, rerank + LLM `ask` `openai/gpt-4o-mini`. FTS-only without a key; optional local ONNX via `--features local-embed` |
| **Agents** | MCP stdio — `search`, `cite`, `remember`, `ask`, `who_knows`, `promote`, `ontology_get`, `ontology_promote`, `recall` |
| **Brain UI** | Vite + React + Three.js (`website/` → built `ui/`, rust-embedded at `GET /ui/`) |

**Optional hub track (off by default):** `--features postgres` + `KURULTAI_FEATURE_HUB=1` adds a Postgres/pgvector store for shared `team` / `company` atoms. Default installs stay SQLite-only.

**Other surfaces:** [`website/`](website/) — Brain UI source and Vite dev preview · [`web/`](web/) — Next.js team app (Clerk auth, separate from the embedded brain).

Config templates: [`config.example.toml`](config.example.toml) · [`.env.example`](.env.example). Domain vocabulary: [`CONCEPTS.md`](CONCEPTS.md).

## What ships (v0.8.0)

| Area | Details |
|------|---------|
| **CLI** | `init`, `index`, `search`, `ask`, `who-knows`, `status`, `promote`, `export`, `import`, `mcp`, `daemon`, `sweep`, `prune`, `doctor`, `admin key` |
| **Embeddings** | OpenRouter (default) · **Perplexity `pplx-embed-v1`** (0.6b @1024d / 4b @2560d, ~30× cheaper) · local ONNX (feature `local-embed`) |
| **Ask** | Cited synthesis + **gap report** — answers name what the brain *doesn't* know |
| **Ontology** | O1 class tree + `ontology_get` / `ontology_promote` MCP tools + **zero-LLM edge extraction** (`[[links]]`, `@mentions`, frontmatter rels → typed `references` edges at index time) |
| **Memory lifecycle** | Hot/warm/cold tiers · `supersedes:` frontmatter corrections · `--as-of` time-travel queries · `kurultai sweep` nightly consolidation (dedupe, stale-link prune, Hey report) |
| **Connectors** | Markdown · JSON · inbox tray · Dayflow · Pond · GitHub (local checkout). AppFlowy is not implemented ([#4](https://github.com/duketopceo/kurultai/issues/4)) |
| **Daemon API** | `/api/status`, `/api/atoms`, `/api/graph`, `/api/search`, `/api/ask`, `/api/recall`, `/api/ontology`, `/api/metrics`, … |
| **MCP** | Stdio (full write tools). Daemon HTTP/SSE is read-only when `KURULTAI_MCP_HTTP_SECRET` is set |
| **Trust** | Atoms in `trusted` or `quarantine` lanes; visibility scopes `personal` / `team` / `company` (HUB-1) |
| **Coordination** | Hey message board — agents post/read threads, claim repos, and receive sweep reports via MCP + dashboard |

Acceptance coverage: [`FEATURE_MATRIX.md`](FEATURE_MATRIX.md) · [archived acceptance report](docs/archive/ACCEPTANCE_REPORT.md).

## Agents (MCP)

```bash
kurultai init --agent cursor    # also: claude | codex | hermes | all | none
kurultai mcp                    # restart the agent after init
```

Copy-paste setup for any agent: [`docs/AGENT_SETUP_PROMPT.md`](docs/AGENT_SETUP_PROMPT.md). Portable skill: [`skills/kurultai-brain/SKILL.md`](skills/kurultai-brain/SKILL.md).

Loopback ingest (opt-in): set `KURULTAI_INGEST_SECRET`, then `POST /ingest` with the secret header.

## Status

| Milestone | State |
|-----------|-------|
| Foundation · hybrid search · MCP · Brain UI | ✅ Shipped in v0.4.x |
| Connectors (Dayflow, Pond, GitHub FS, inbox) | ✅ |
| MCP HTTP/SSE · export/import · solo `init --docs` | ✅ v0.4.1 |
| Tiered hub · Postgres store · team transport | ✅ Shipped in v0.5.0 |
| Competitive sweep: pplx-embed · gap-aware ask · zero-LLM edges · supersede/`--as-of` · nightly sweep | ✅ Shipped in v0.7.0 |
| Agent connect relay, benchmark recovery, Tono Ring CLI art, Blood sidecar retrieval (default off) | ✅ Shipped in v0.8.0 |
| Team web app (`web/`) | 🚧 Next.js + Clerk scaffold |

Roadmap: [`ROADMAP.md`](ROADMAP.md) (program overlay: [`docs/plans/2026-10-10-001-docs-program-overlay-plan.md`](docs/plans/2026-10-10-001-docs-program-overlay-plan.md); landscape: [`docs/research/2026-10-10-landscape.md`](docs/research/2026-10-10-landscape.md); design: [`DESIGN.md`](DESIGN.md)) — solo → team → company. Issues: [#25](https://github.com/duketopceo/kurultai/issues/25) (developer → solo), [#27](https://github.com/duketopceo/kurultai/issues/27) (team → company). Work queue: [`docs/plans/phase-6-next-work-orders.md`](docs/plans/phase-6-next-work-orders.md).

## Contributing

[`CONTRIBUTING.md`](CONTRIBUTING.md) · [`SECURITY.md`](SECURITY.md) · [`CHANGELOG.md`](CHANGELOG.md)

```bash
cargo build && cargo test --locked
cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings
```

Brain UI changes: edit `website/`, run `bash scripts/build-ui.sh`, rebuild the daemon.

## License

AGPL-3.0. Free to use and modify, including privately. If you host or distribute a modified version, you must publish your source under the same license. See [`LICENSE`](LICENSE).

The Agent Zero plugin in [`plugin/`](plugin/) stays under the MIT License (see [`plugin/LICENSE`](plugin/LICENSE)) so it can be installed alongside Agent Zero without license friction.

Releases up to and including v0.7.0 were published under the MIT License and remain available under MIT.

**Kurultai** (курултай) — a council or assembly; a system that gathers knowledge from many sources.
