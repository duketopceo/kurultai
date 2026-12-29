# Changelog

## [0.8.0] — 2026-12-29

**Blood hybrid retrieval sidecar ([#637](https://github.com/duketopceo/kurultai/pull/637)):**

- Hybrid RRF fusion and post-RRF ranking can route through the Blood sidecar behind the default-off `blood-core` feature and runtime flag.
- Responses are strictly validated; config, binary, process, timeout, JSON, or schema failures fall back to Rust.
- Runtime sidecar tests plus CLI, HTTP, and MCP read logging assertions cover the dispatch path.

**Agent connect and remote MCP ([#638](https://github.com/duketopceo/kurultai/pull/638)):**

- `kurultai connect` wires Cursor, Claude, Codex, and Hermes to the connected instance using the built-in `kurultai mcp --remote` stdio relay.
- The relay resolves the saved key at spawn and sends bearer and chat headers to `/mcp`. Configs store only URL, key name, and chat id; the secret stays in OmaSeal or the 0600 agent-key file.

**Performance and Tono Ring CLI art ([#641](https://github.com/duketopceo/kurultai/pull/641)):**

- Search limits remain exact under the noisy-source policy; the reproducible local benchmark harness is in `scripts/bench/`.
- SQLite reader pools are lazy and opt-in; read/status commands skip index runtime setup, incremental indexing skips unchanged work, and markdown neighbor expansion is batched.
- Added compact/wide Tono Ring CLI banners with Unicode and ASCII fallbacks, gated for TTY, width, machine output, `NO_COLOR`, and `KURULTAI_BANNER=off`.
- Connector config validation now verifies configured filesystem roots.

**Keep Receipts tombstone sync ([#634](https://github.com/duketopceo/kurultai/pull/634)):**

- Added `POST /api/collections/context_tombstone/receipts/import`, the `context_tombstone` collection schema, idempotent receipt ingest, and privacy guards that reject verbatim fields and secret spans.

**Maintenance and CI:**

- Deduplicated shared helpers across request auth, device auth, ingest, GitHub chunking, and ontology extraction ([#639](https://github.com/duketopceo/kurultai/pull/639)).
- Refreshed the pinned Argus reviewer action for OpenRouter attribution ([#640](https://github.com/duketopceo/kurultai/pull/640)).

**Stale code removal:**

- Removed an unread state value in the dashboard and an unread field in the 3D view; `ui/` is rebuilt. No behaviour change.
- Agent connection prompt: the who-knows route is `/who_knows`, request body field names and the `login` command match the code, and the reference to a CLI command that does not exist is gone.

**Blood experiments:**

- The Blood `extract` port no longer reports code-like `@` tokens as people, matching the Rust filter. The oracle and compare printer now cover it. No product code changes.

**Deleted-file reconcile performance ([#607](https://github.com/duketopceo/kurultai/issues/607)):**

- Quarantining and restoring duplicate copies, clearing pending marks and counting what a dry run would purge now work in batches.
- Apply mode reads a source's rows once per full index.
- A full index of a source that keeps history (inbox, pond) no longer rewrites unchanged atoms, as full indexes of folder sources already did not.
- Duplicate demotion and restore take the database write lock only when a row has to change. On Postgres they run in one transaction, retried if it is picked to end a deadlock.

**Deleted-file reconcile settings and commands ([#607](https://github.com/duketopceo/kurultai/issues/607), fourth step):**

- New source key `reconcile = off|report|apply`. `markdown`, `json` and `github` sources on the local store now default to `report`: rows are removed as before, and what apply mode would do is recorded. Postgres hubs default to `off`. An unknown value is a config error.
- `index --full --dry-run` previews without writing atoms, marks or reports. `--allow-mass-delete <source>` lifts the caps for one run.
- `kurultai reconcile reset-root|clear|archive list|archive restore|drop-restored`.
- `status`, and `/api/status` for callers who may write, show each source's mode, pending, kept and archived counts and the last report. Team hub keys do not get it.
- A kept path is released when its file is seen again, by a full or an incremental index.
- `drop-restored` trusts a duplicate the dropped row was holding back. `clear` and `reset-root` reject unknown source names.
- `deploy/server-001/sync-and-reindex-repos.sh` keeps an existing `reconcile` line in `[sources.repos]`.
- Rows apply mode kept are no longer deleted when the mode is changed to `off` or `report`; `reconcile clear` releases them.
- Fixed: deleting both a file and the file it supersedes no longer makes the replaced text searchable again before the purge.

**Deleted-file reconcile, off by default ([#607](https://github.com/duketopceo/kurultai/issues/607), third step):**

- Nothing changes until a source is switched on; no setting does that yet.
- In apply mode a file that is gone is marked, then moved to an archive after two full scans and 24 hours. Archived atoms can be restored for 30 days.
- A source missing more than 10% of its documents (floor 20), or half of them, is left untouched.
- SQLite schema version 28 adds `atom_archive`; Postgres hubs gain it on the next connect.
- On Postgres, a superseded mark can no longer be made against an atom that is being marked for removal at the same moment.

**Duplicate handling ahead of deleted-file cleanup ([#607](https://github.com/duketopceo/kurultai/issues/607), second step):**

- A superseded atom no longer counts as the trusted copy of its content, so another copy of the same text can be trusted at its next index and appear in search.
- Every run picks the same trusted copy: the earliest indexed one, or the lowest id among new ones. Superseded rows are gated last, and within one index or ingest batch a quarantined copy no longer blocks the next one.
- The near-duplicate pass leaves superseded atoms alone.
- New table `atom_pending_removal` (SQLite schema version 27; Postgres hubs gain it on the next connect). Nothing writes to it yet and nothing new is removed.

**Folder scans report what they saw ([#607](https://github.com/duketopceo/kurultai/issues/607), first step):**

- A full index of a `markdown`, `json` or `github` source records which files were read or skipped, and the root's path and device. Indexing and removal behave as before.
- Postgres hubs gain a `store_meta` table on the next connect.

**Hub team scoping ([#606](https://github.com/duketopceo/kurultai/issues/606)):**

- Issued hub keys can `GET` only team-scoped routes. Other reads, including the message board and `/api/metrics`, return `403`. A scraper that uses an issued key for `/api/metrics` stops working.
- Ontology views and proposals follow the key's team. `/api/status` returns only team-safe fields for keys.
- `/mcp` is closed (`403`) while issued keys are active.
- SQLite search applies the team lane before the result limit (the vector arm over-fetches, then filters). Ontology lists filter before their limit too.

**Hub schema setup no longer stalls traffic (#624):**

- Connecting to a Postgres hub whose schema is current runs no DDL, so it does not queue a table lock behind open transactions.
- A schema change that does have to run waits at most 5 seconds for its lock and is tried 3 times, then the connect fails with a message saying so. Retry once the long transaction ends.
- Schema setup by the hub store, key store and activity log is serialised by one advisory lock.
- The hub activity index is no longer dropped and rebuilt on every connect.
- Opening a SQLite store whose vector table is already set up writes nothing for it.

**`index --full` no longer empties a source while it runs (#622):**

- New atoms are gated and embedded first, then swapped in with one transaction. The old rows stay searchable until then, and a failed run changes nothing.
- Rows that did not change are not rewritten, so the write lock is short on a normal run. A full index embeds only atoms whose embedded text changed or whose vector came from another model.
- **Upgrade note:** vectors written before this release do not record what made them, so the first full index embeds everything once. Schema version 26.
- A write that changes a title or content without a new vector now removes the old one, so the next run embeds it again.
- Rows another process indexed after the scan started are kept.
- Recording an access time never waits for a writer, so search does not stall behind an index run.
- **Behaviour change:** a full sync that returns no atoms for a source that has some is now an error. If a source really is empty now, its stored atoms stay until it has a document again.
- **Behaviour change:** `inbox`, `pond` and `dayflow` are never replaced wholesale. A full index adds and updates them, so rows removed upstream stay stored. An edited record whose id derives from its content is stored again under the new id, and the old version is kept.
- Atoms that keep their id keep their first-indexed time, provenance and last-access time.

**Bounds on expensive requests:**

- **Behaviour change:** `GET /api/atoms` returns at most 1,000 rows per request (was 20,000). A larger `limit` is clamped; use `/api/graph` for large loads.
- Search, ask and recall read the first 4,096 characters of a query. Full-text matching uses at most 32 terms and 64 words; past 32 terms, repeats are dropped first.

**Hub project filters:**

- A project-scoped search on the Postgres hub no longer fails when one row's metadata contains a NUL escape. Such a row counts as having no project, so project filters leave it out.

**UI design system:**

- Fonts are IBM Plex Sans and IBM Plex Mono, served by the daemon. No page requests Google Fonts.
- One token set drives both web shells. The light theme has real colours instead of an inverted copy of the dark one, and the keyboard focus ring is visible in both.
- Destructive buttons ask for a second press and disarm after a few seconds.
- Legacy shell: saved layout and load tier are restored, and the invented "connected" agent list is gone.

**Ontology auto-classification:**

- Indexing now queues class proposals (proposer `auto-classify`) for documents. A human approves or rejects them; no class link is written directly. Configure under `[ontology]`; the model picker is off by default. Activity sources (`dayflow`, `pond`) and quarantined documents are skipped.
- Code files no longer produce `@mention` or `[[link]]` entities, so annotations and decorators stop appearing as people. Re-indexing removes the stubs earlier versions created.
- One instance per document, named from front-matter title, first heading, or file name instead of chunk paths.
- The Ontology view shows an instance's relations (`GET /api/ontology/relations`).
- Extractor links are marked `extract:<source>` and never overwrite an existing link. Cleanup removes only those, plus classified instances whose document was deleted or renamed; pending proposals for such documents are rejected.
- `auto-classify` is a reserved codename.
- Schema v25 adds `ontology_classified`, marks earlier extractor links and allows one pending classification per document.

**Settings page and agent access controls:**

- A full Settings page in the Brain UI, backed by admin-only `GET`/`PATCH /api/settings`. Synthesizer, reranker and judge models, the `web_search` switch and each GitHub source's repo list apply without a restart. Stored values override the environment, which overrides `config.toml`; a feature switched off with `KURULTAI_FEATURE_<ID>=false` stays off. Secrets are only ever reported as set or not set.
- Connect an agent by URL; revoke or re-grant single seats; remove OAuth clients; disconnect or replace the OpenRouter key.
- **Behaviour change:** `POST /api/openrouter/key` and `/connect` admit only the admin token, a `KURULTAI_ADMIN_EMAILS` Access sign-in, or zero-auth direct loopback. Hub-key users no longer have the browser Connect button.
- `kurultai agent add` re-keys a revoked codename instead of failing on a unique constraint (#426). Revoked token families stay revoked.
- `KURULTAI_API_URL` sets the agent-facing URL the UI shows (defaults to the OAuth issuer, then `KURULTAI_PUBLIC_URL`).
- Store shows totals and last index time per source. Schema version 24.

**Hub RBAC (#115, slice 1):**

- Roles for issued hub keys — `viewer < contributor < admin`, `kurultai hub key issue --role`; per-route role guard (promote, ontology promote, activity log and the model key are admin-only; ontology entity/link writes and proposal decide stay human-only, so no hub key can use them). Keys minted by older binaries after the upgrade default to `viewer`. Existing keys migrate as `admin`; new keys default to `contributor`.
- **Security:** ask's multi-hop second pass searched with an unscoped filter, so a team-scoped caller could receive other teams' atoms in an answer. Hop queries now carry the caller's lane, and every hit is re-checked in Rust (`SearchFilter::admits`).
- Lane scoping on list, recall, cite, touch, promote and ontology promote; `/api/graph`, `/api/db/*` and `/api/repos*` return 403 for issued keys; hub keys are refused on collections routes, `/api/activity`, `/api/remember` and `/api/onboarding/note` (remember for hub keys is not available yet); `/api/openrouter/*` is admin-only; `/api/hub/activity` is per-team. Single-row cite and neighbor lookups apply the team condition in the store query, so teams sharing a `source_id` or `rel_path` each get their own row.
- `kurultai hub key issue` rejects a blank `--team`, and an existing blank-team key is unauthorized. `/mcp` answers `401` (previously `500`) for a bearer that a store without an agent registry does not know. Concurrent first boots tolerate a duplicate table or index.

## [0.7.0] — 2026-10-06

Shared agent memory — embeds, honesty, lifecycle. Competitive feature sweep (U1–U5) shipped.

**Retrieval + embeddings:**

- Perplexity embed backend — `embed.backend = "perplexity"` (`pplx-embed-v1-0.6b` @1024 / `v1-4b` @2560, int8-base64 decode) (#400); wired into demo + hosted instances (#409–#412).
- Multi-vector late-interaction lane — `MultiVectorEmbedder` + `atoms_multivec` sidecar (fastembed/http backends) for `pplx-embed-v2-late` rerank; dense v1 primary untouched (#424).
- Gap-aware ask — `Answer.gaps` deterministic analyzer reports what the brain lacks (zero/thin/quarantine-only coverage, unmatched salient terms) instead of confabulating (#401, sweep U2).

**Knowledge lifecycle:**

- Supersede chains + time travel — `supersedes:` frontmatter at index time; `--as-of`/`--include-superseded` on `search`/`ask`; schema v17 (#405, sweep U4).
- Zero-LLM ontology edge extraction — `[[wiki-links]]`/`@mentions`/frontmatter `related:` become `references` edges + entity stubs at index time (#403, sweep U3).
- Nightly consolidation sweep — `kurultai sweep` folds content-hash dupes into canonical atoms via supersede, prunes stale ontology links/entities, reports tier+quarantine census to the Hey board; daemon runs it after nightly full sync (#407, sweep U5).

**Agents + access:**

- Per-device broker + seat-token MCP auth — loopback daemon holds the upstream seat, mints per-chat `sess_*` keys; `POST /mcp` relays upstream with `X-Kurultai-{agent,chat,session,device}` stamps; upstream `/mcp` accepts registered seat tokens (full surface) + shared-secret read-only; `mcp --broker` agent stdio lane; `[broker]` config + `security::read_agent_key` (#381).
- `remote_ingest` feature flag — secret-authenticated non-loopback `POST /ingest` with peer audit log (#406).
- Demo mode — isolated fixture-corpus daemon (`daemon --demo`), solo Dockerfile, container bind opt-in, CF Access satisfies bind gate (#379, #388); Meridian seed corpus, 202+ fixture atoms + boot-time Hey/ontology seeding (#390, #391).
- `ui-next` served as the default `/ui/` surface (#387).

**Repo + docs:**

- Launch film project under `launch/` (Remotion, "One brain. Every agent.") (#411); explainer cut added 2026-10-06.
- `LICENSE` → AGPL-3.0-only (#443).
- Canonical OpenRouter app attribution on all call sites (#404); cloudflared svc dropped from deploy compose, secrets required at compose time (#386).
- Docs: CBM code-graph index note for agents (#385); competitive sweep wrap-up (#408).

## [0.6.0] — 2026-09-11

Brain wave-1 + hosted access + agent board. All version strings reconciled (`Cargo.toml`, `website/src/version.ts`, `website/package.json` = `0.6.0`).

**Brain UI (cortex-first, wave-1 of the first-principles plan):**

- Explicit nodes + synapses: lit 3D node spheres with smaller radius, synapses follow shared tags and stay inside the cortex hull (hard SDF containment + cheaper edges), morph pulse + live HUD readout, `metrics()` scene snapshot for tests (#286–#291).
- Label LOD (zoom-aware labels) + ontology group tints (#292).
- Tiered graph fetch by load tier (hot/warm/cold) and `source=repos` kept off the cortex graph (#271, #279).
- Read-only store browser at `/ui/#/db` with lane/tier filter chips and humanized copy (#293–#295).
- A2A chatboard: Hey threads/messages/reactions/presence/unread in the dashboard (#292).

**Access + identity:**

- Device-code login flow for hosted agent tokens; human UI hostname required for device approval.
- Verified Cloudflare Access JWT satisfies hub auth for hosted Brain UI human login — no API-key paste.
- 1Password-friendly human login + key-source copy; favicon + de-local hosted copy (#269, #270, #284, #288).
- Hey agent board slice: agent identity (codename = product family, `instance_id` = concurrent seat), message board storage, repo + `instance_id` WIP claims on the Repos strip (#267, #268, #274).

**Retrieval quality + harness:**

- Pond/session/transcript atoms sequestered out of the hot retrieval tier (#268).
- `recall-harness`: randomized recall/search load + correctness suite; MCP transport + corpus bootstrap via `tools/call` (#296, #297).
- Local dev-container dogfood for Debian 12 and Ubuntu 24.04 (#256).

**Fixes + repo hygiene:**

- `kurultai init --config PATH` now writes/uses the explicit config instead of the default path (#310).
- CI now runs all website unit tests (`labels`, `chatboard-mapping`, `repoLattice`, layout) — previously only `src/brain/layout/*.test.ts` ran.

## [0.5.0] — 2026-09-01

Shared hub track (product flag `hub`, default **off**). v0.5.0 Team release.

- Crew (Track A): `SqliteVecStore::open` now configures the connection for multi-process access — `journal_mode = WAL` (read back and verified), `busy_timeout` (5s, override with `KURULTAI_SQLITE_BUSY_TIMEOUT_MS`), `synchronous = NORMAL`. N `kurultai mcp` processes sharing one `store.db` no longer block each other's reads during an index run. `import --replace` now deletes stale `-wal` / `-shm` sidecars so an old WAL is not replayed onto the imported database. New `docs/crew-instance-node3.md` runbook: no daemon, nothing binds a port.
- HUB-2: optional `--features postgres` `PostgresStore` (pgvector) for `team`/`company` atoms. `open_store` remains SQLite. Personal upserts are rejected (AE4). One Postgres database per organization; copy shared-tier atoms only — never personal, never in-place convert of `store.db`.
- HUB-3: hub daemon bind policy (`hub_listen_decision`) — non-loopback + `auth=none` is a start-fail except Tailscale; public `*.up.railway.app` needs `ALLOW_PUBLIC_HUB=1`. `KURULTAI_FEATURE_HUB=1` opens Postgres only (`DATABASE_URL`). Dockerfile + [`docs/deploy/railway-hub.md`](docs/deploy/railway-hub.md). Keys stay env `KURULTAI_HUB_API_KEYS`.
- HUB-4: issued hub device keys in Postgres (`kurultai hub key issue|revoke|list`), env CSV bootstrap when the keys table is empty, AE5 `team_id` filter on hub search/ask, durable write log at `GET /api/hub/activity` and `kurultai hub log`. Network principal stamps `agent_id` on hub writes (overrides self-asserted `KURULTAI_AGENT_ID`).

## [0.4.1] — 2026-08-13

Production GitHub Release for the solo kernel (tag `v0.4.1`).

- CLI help grouped: Setup · Knowledge · Serve · Packs · Maintenance; `who_knows` alias; status lists versioned feature flags (`KURULTAI_FEATURE_<ID>`).
- Solo on-device docs: `kurultai init --docs` provisions a tagged markdown folder (`Documents/kurultai` or `~/kurultai`).
- Brain UI: `scripts/build-ui.sh` + CI job so `website/` source matches embedded `ui/` (daemon `GET /ui/`).
- Boot: graph load is no longer aborted by status polling; HTML and `/api/*` `Cache-Control: no-store`; `index` / `status` / Brain bar show UI and backend versions.

Already on `main` since v0.4.0 (included in this crate bump): MCP HTTP/SSE, thin metrics, HUB-1 visibility scopes, config-not-code adapters (inbox / ingest / folder parity). HUB-2 Postgres store is in tree behind `--features postgres` + `KURULTAI_FEATURE_HUB=1` (default off).

## [0.4.0] — 2026-07-30

Brain UI: solar · pulse · purple · max. See [GitHub Release](https://github.com/duketopceo/kurultai/releases/tag/v0.4.0).

## [0.3.0] — 2026-07-26

Unification: ingestion jobs, hardening, UI. See [GitHub Release](https://github.com/duketopceo/kurultai/releases/tag/v0.3.0).
