# Multi-user & multi-device Kurultai

How people and machines relate to **one** Kurultai deployment — without making cloud the default for solo use.

Related: GitHub login [#81](https://github.com/duketopceo/kurultai/issues/81) · Anthropic login [#79](https://github.com/duketopceo/kurultai/issues/79) · Cloud sync [#80](https://github.com/duketopceo/kurultai/issues/80) · Audience [#25](https://github.com/duketopceo/kurultai/issues/25)

## What ships today vs roadmap

| Capability | Status |
|------------|--------|
| Personal kernel (`cargo install`, local `store.db`) | **Shipped** |
| Atom **visibility scope** (`personal` \| `team` \| `company`, default `personal`) | **Shipped** (HUB-1 / [#178](https://github.com/duketopceo/kurultai/issues/178)) — solo search unchanged; hub enforcement later |
| `web/` Clerk + GitHub sign-in shell | **Shipped** |
| One team deploy + one Clerk Organization | **Design + partial UI** — auth only; shared store/API enforcement not in this PR |
| Promote-to-shared-index, device sync (#80) | **Partial** — offline `.kurultai` export/import shipped; encrypted/live sync still roadmap |
| Hosted hub (Tailscale or public + device API keys) | **HUB-3** — bind policy + Postgres hub daemon; recipe [`docs/deploy/railway-hub.md`](deploy/railway-hub.md). Flag still default **off**. |
| Hub RBAC on search/ask — roles (viewer/contributor/admin) + lane scoping on every read path | **Shipped (slice 1 of [#115](https://github.com/duketopceo/kurultai/issues/115))** — see [Hub RBAC](#hub-rbac-115). Personal→shared promote API still open |
| Multi-tenant / VPC, many Orgs, retention | **Roadmap / design only** — not shipped |

## Visibility scopes (HUB-1)

Every `KnowledgeAtom` carries a visibility field:

| Scope | Meaning |
|-------|---------|
| `personal` | Default. Stays on the originating device; never written to a shared hub in later slices |
| `team` | Shared with a team tier when a hub exists (optional — deployments may omit `company`) |
| `company` | Org-wide when both shared tiers exist |

**Solo / no hub:** search and ask return all local atoms regardless of scope tags (no filter yet). Connectors may set scope at ingest; Kurultai does **not** infer it from path or source kind.

## Shared hub store (HUB-2)

`PostgresStore` is a second `Store` implementation for **shared** atoms only.

| Rule | Detail |
|------|--------|
| Isolation | **One Postgres database per organization.** Not many orgs on one Kurultai-operated platform. `team_id` is reserved (nullable) and unused in this slice. |
| Write gate (AE4) | `personal` atoms error on upsert; they are never inserted. |
| Allowed visibility | `team` and `company` only (CHECK constraint). |
| Solo kernel | `open_store` / CLI / daemon still open SQLite. Construct the hub with `open_hub_store` after `cargo build --features postgres` and `KURULTAI_FEATURE_HUB=1`. |
| SQLite → hub | **Copy** of `team`/`company` atoms into Postgres. Never personal. Never convert `store.db` in place. `.kurultai` export/import stays SQLite-only. |
| Dual-store ask/search | Out (HUB-3 / R8). This slice does not merge local + hub results. |
| Product flag | `hub` is v0.5.0, default **off**. |

Tests against Postgres skip unless `KURULTAI_TEST_DATABASE_URL` is set (CI job **Postgres store** provides it).

Next: hub transport — see [phase-6-next-work-orders.md](plans/phase-6-next-work-orders.md).

## Hub RBAC (#115)

Applies only to callers that present an **issued hub key** (`kurultai hub key issue`, Postgres hub). Solo/loopback callers, static `KURULTAI_HUB_API_KEYS`, agent keys and Cloudflare Access carry no role and see no ACL — the solo path is unchanged.

```bash
kurultai hub key issue --agent alice --team eng --role contributor   # viewer | contributor | admin
kurultai hub key list                                                 # shows role per key
```

| Role | Can |
|------|-----|
| `viewer` | search, ask, who_knows, recall, cite, list atoms |
| `contributor` | viewer + durable writes such as touch |
| `admin` | contributor + `/api/openrouter/*` (instance model key), `POST /api/promote`, `POST /api/ontology/promote`, `GET /api/hub/activity` |

A role never turns a hub key into an agent key or a human. Hub keys cannot remember yet: `POST /api/remember` and `POST /api/onboarding/note` return `403` for every role. `--team` must not be blank; a stored key with a blank team is rejected (`401`). Message-board posts and ontology proposal submit need a registered agent key (`401`). Ontology `entity`/`link` writes and proposal decide are human-only (`403`, even for `admin`): agents propose, humans decide. With `shared_write` on, promote, touch, ontology promote and the model key also need the admin token or a Cloudflare Access admin sign-in, so hub keys are refused there.

Keys issued before roles existed keep their old all-access behavior (migrated as `admin`); new keys default to `contributor`. Unknown stored roles resolve to `viewer`. Any new mutating route defaults to `contributor`.

**Lane scoping.** A key's reads are limited to `company` atoms plus `team` atoms whose `team_id` matches the key's team; `personal` atoms are never returned. This is enforced in SQL (Postgres, and SQLite full-text search) **and** re-checked in Rust on every hit, including ask's multi-hop second pass, list, recall, cite and who_knows. By-id mutations (`touch`, `promote`, `ontology/promote`) treat out-of-lane ids as `404`. `/api/hub/activity` shows only the caller's team. The SQLite vector arm cannot filter inside the nearest-neighbour query: it over-fetches, filters afterwards and doubles the window until the result is full (at most 2000 neighbours), so a very crowded index can return fewer hits, never another team's.

**Read routes are closed by default.** An issued key, whatever its role, may `GET` only `/api/atoms`, `/api/atoms/{id}`, `/api/search`, `/api/ask`, `/api/status`, `/api/ontology`, `/api/ontology/class/{id}/instances`, `/api/ontology/proposals` and `/api/hub/activity` (plus the unprefixed aliases, `/` and `/health`). Every other `GET` returns `403`, including activity, graph, db, repos, collections, ontology relations and the message board. A new route stays closed until it is team-scoped and listed in `hub_key_may_read`.

**Ontology and status.** Ontology rows carry no team. A key sees an instance, link or proposal only through atoms in its lane, plus class names (without attributes). Proposals that name no atom or entity are hidden, and `class_counts` counts visible links. A list scans at most 10,000 rows, so rows beyond that behind other teams' rows are not returned. `/api/status` returns only an allowlist of team-safe fields.

**MCP.** MCP tools are not team-scoped, so `/mcp` returns `403` to every credential while any issued key is active (`KURULTAI_HUB_AUTH=api_key`). Issued hub keys themselves get `401` there.

**Operator access.** Callers without an issued key (static keys before any key is issued, Cloudflare Access, the operator paths) are not team-scoped. `admin` is a role within one team and does not cross teams.

**Not yet (tracked on #115):** remember for hub keys, personal→shared promote API with actor audit, company-tier org boundaries, team-scoped `/mcp`, and team-aware graph/db/repo/collections/activity/message-board views.

## Three layers

```text
Personal kernel              Team instance (shipped auth)   Company (roadmap — not shipped)
(local Mac / store.db)       (one shared deploy)            (multi-tenant / VPC)
─────────────────────        ───────────────────            ────────────────────
cargo install                web/ + Clerk GitHub login      same + compliance (future)
no website login required    one Clerk Org (design)         many Orgs / RBAC (future)
full personal fidelity       promote atoms (future)         policy + audit (future)
```

## Users in a single Kurultai

**One team Kurultai** (target model) = one deployment (web app + API/daemon + one shared `store.db` or managed DB) + **one Clerk Organization**.

**Today:** `web/` authenticates users via Clerk and can display organization context. It does **not** yet enforce org-scoped access to a shared store or API.

| Concept | Meaning |
|---------|---------|
| **User** | Clerk identity (Sign in with GitHub) |
| **Member** | User invited into the Org |
| **Shared index** | Atoms everyone in the Org can search (after promote / shared connectors) — **future** |
| **Personal kernel** | Still local on each laptop until they promote |

Do **not** share one SQLite file via Dropbox/iCloud. That corrupts WAL and races writers.

## Multiple devices (same person)

**Shipped (thin slice):** offline `.kurultai` pack via CLI:

```bash
# Device A
kurultai export -o brain.kurultai

# copy brain.kurultai to Device B over a trusted channel (AirDrop / scp / USB)
# — not Dropbox live sync of store.db, and not untrusted cloud uploads

# Device B — new empty Kurultai
kurultai import brain.kurultai          # or: kurultai import brain.kurultai --write-config
# Device B — already has a brain
kurultai import brain.kurultai --combine

# Then remap [sources.*.root_path], set API keys in env, re-wire agents:
kurultai init --agent all
kurultai status
```

Pack contents: `manifest.json` + `config.toml` (API key lines redacted) + `store.db` (SQLite backup).
**Confidentiality:** the pack is **not encrypted**. Indexed atom text and metadata are readable by anyone with the file. Transfer only over trusted channels, do not commit packs to git or upload them to untrusted services, and delete the pack after a successful import.

Replace refuses a non-empty destination store unless `--force`. Combine upserts atoms (vectors when embed dims match).

Until full [#80](https://github.com/duketopceo/kurultai/issues/80) encrypted sync:

1. **Same Clerk user** on the website from any browser/device  
2. **Local kernels** per machine — use `export` / `import` (above) or re-index sources  
3. **Promote** important atoms to the team instance (future: distillation gate + API)

Later (#80): opt-in encrypted sync personal ↔ team / device ↔ device.

## Sync options (roadmap)

| Option | When | Notes |
|--------|------|-------|
| **`.kurultai` pack** | **Shipped** | Offline export/import / combine |
| Promote-only | Team (future) | Push selected atoms to shared index |
| Backup blob upload | #80 | Encrypted pack to hosted storage |
| Incremental sync | #80 later | Atom-level push/pull + conflict policy |
| Managed bind | Company (future) | Local daemon mirrors hosted Kurultai |

## Auth

- Website / team: **Clerk + GitHub** (`web/`) — fast path for all tiers (user → Org → enterprise SSO later)
- Optional later: Anthropic ([#79](https://github.com/duketopceo/kurultai/issues/79))
- CLI local: env keys only; no Clerk required

Authentication (signed-in user) is **not** the same as tenant authorization (org-scoped store/API access). The latter is future work once shared storage lands.

## Operator checklist (IT team on cloud)

Design reference for a future team deployment — not a fully executable workflow until shared store/API enforcement ships.

1. Stand up one Kurultai host (daemon + store)  
2. Deploy `web/` with Clerk; enable GitHub; create Org “your-team”  
3. Invite engineers as Org members  
4. Each person keeps a personal kernel; promote into the shared index under policy (future)  
5. **Future:** company tier = more Orgs + audit/retention when you need them  
