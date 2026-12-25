---
index: kurultai/v1
folder: website/src/next
parent: website/src/INDEX.md
updated: 2026-12-25
version: 10
---

# `website/src/next`

**Does:** ui-next app — design-lab winner components stitched onto `api.ts` (plan 2026-09-25-001 U4); parallel surface, does not replace `src/App.tsx` yet
**Up:** [`website/src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../docs/agent-index.md)

## Children

- [`gen/`](gen/) — extracted winning variants (one dir per surface: tokens, chrome, brain-hero, inspector, worksurface, chatboard, ontology-board, settings-access, store-db). Self-scoped CSS per surface; App owns the only cross-surface sheet.

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`AgentConnectModal.tsx`](AgentConnectModal.tsx) | Two-tab modal for minting/revoking seat tokens in-UI (with OmaSeal/Claude Code/JSON snippets) and running Device OAuth (`/connect`) | `../api` | `website/src/next/V2Shell.tsx` | 2026-12-25 | 2 | 2026-12-25 connect by URL, seats, history-safe snippets · 2026-12-13 added — in-UI token minting + Device OAuth hub |
| [`App.tsx`](App.tsx) | ui-next shell: TopBar+CommandStrip+BrainHero(BrainStage)+WorkSurface+Inspector+SettingsPanel, all wired to `../api` | `../api` · `../types` · `../perf` · `../components/BrainStage` · `../components/hey-kanban/kanbanMapping` · `../version` | — | 2026-12-25 | 7 | 2026-12-25 loads instance relations · 2026-11-09 fetches MCP flag; key-save copy no longer asks to restart · 2026-12-25 settings view, uptime · 2026-12-25 toast on open-file failure, also in the v1 branch · 2026-12-13 wires `/api/status` `auth.mode`/`cf_access`/`instance` and `presenceSeats` into SettingsPanel + V2Shell |
| [`V2Shell.tsx`](V2Shell.tsx) | ONE shell for Brain v2: top bar (search, Brain/Repos/Ontology switch, panel, status, grouped menu), canvas views, one resizable right panel, Ctrl+K palette | `website/src/brain/v2/palette.ts` · `website/src/brain/v2/why.ts` · `website/src/types` · `./AgentConnectModal` | `website/src/next/App.tsx` | 2026-12-25 | 7 | 2026-11-07 menu: Connect OpenRouter item · 2026-11-08 unified shell · 2026-12-25 Settings menu entry · 2026-12-13 grouped menu (Connect / Daemon / Display) + AgentConnectModal wiring · 2026-11-09 "Connect an agent" menu item + MCP panel |
| [`v2shell.css`](v2shell.css) | V2Shell styles on tokens.css (ember only on the path chain) | `website/src/next/tokens.css` | `website/src/next/V2Shell.tsx` · `website/src/next/AgentConnectModal.tsx` | 2026-12-25 | 6 | 2026-11-08 segmented switch, slide-over panel, 32-bit pixel theme · 2026-11-07 added · 2026-12-25 settings layout · 2026-12-13 grouped menu sections + `.v2-agent-modal` token mint/roster styles · 2026-11-09 `.v2-palette pre` wrap |
| [`bridge.css`](bridge.css) | Font import, `--k-*`/`--kt-*` global var bridge onto `tokens.css`, app-shell layout | `./tokens.css` | `gen/chrome` · `gen/brain-hero` | 2026-12-25 | 2 | 2026-12-25 maps legacy variables for the v1 ontology board (#604) · 2026-09-27 added |
| [`main.tsx`](main.tsx) | ui-next Vite entry: auth probe + gen HumanAccess gate | `../auth` · `./App` · `gen/settings-access` | — | 2026-09-27 | 1 | 2026-09-27 added |
| [`tokens.css`](tokens.css) | Design tokens (design-lab tokens winner: opus-5.5 v2) — canvas/accent/text/surface scale | — | `bridge.css` · `gen/*` | 2026-09-27 | 1 | 2026-09-27 extracted from `design-lab/out/tokens/anthropic-claude-opus-5.5-2.md` |
| [`StoreScreen.tsx`](StoreScreen.tsx) | Store view: filters, paging and row detail bound to `gen/store-db/store-view` | `website/src/api.ts` · `website/src/storeQuery.ts` | `website/src/next/App.tsx` | 2026-12-25 | 2 | 2026-12-25 per-source totals · 2026-12-25 added |
| [`SettingsDialog.tsx`](SettingsDialog.tsx) | Modal frame for access settings (mount-only focus, close) | — | `website/src/next/App.tsx` | 2026-12-25 | 1 | 2026-12-25 added |
| [`AnswerView.tsx`](AnswerView.tsx) | One answer: text, synthesizer badge, no-LLM note, gaps, clickable citations | `website/src/answer` · `website/src/types` | `website/src/next/V2Shell.tsx` · `website/src/next/gen/worksurface/worksurface.tsx` | 2026-12-25 | 1 | 2026-12-25 added |
| [`answer-view.css`](answer-view.css) | AnswerView styles | — | `website/src/next/AnswerView.tsx` | 2026-12-25 | 1 | 2026-12-25 added |
| [`AgentRoster.tsx`](AgentRoster.tsx) | Agents and seats: revoke, re-grant | `api.ts` | `SettingsScreen.tsx` · `AgentConnectModal.tsx` | 2026-12-25 | 2 | 2026-12-25 re-grant never guesses a seat · 2026-12-25 added |
| [`SettingsScreen.tsx`](SettingsScreen.tsx) | Full Settings page | `api.ts` · `types.ts` | `App.tsx` | 2026-12-25 | 2 | 2026-12-25 env override notes · 2026-12-25 added |

## Recent

- 2026-12-25 — ontology auto-classification at index time (agent-lane proposals), no entities from code, one instance per document
- 2026-12-25 — `AgentConnectModal.tsx`: connect by URL, seats, history-safe snippets; `App.tsx`: settings view, uptime; `StoreScreen.tsx`: per-source totals; `V2Shell.tsx`: Settings menu entry; `v2shell.css`: settings layout; `AgentRoster.tsx` added; `SettingsScreen.tsx` added
- 2026-12-25 — `bridge.css`: variables for the v1 ontology board (#604)
- 2026-12-25 — `/api/open`: custom header required, HEAD refused, not mounted with OAuth or admin token
- 2026-12-25 — Settings signs in, menu toasts and closes on outside click, honest agent list and Ontology view (R20-R26)
- 2026-12-25 — Store is a fourth canvas view (R18, R19)
- 2026-12-25 — Repos view is `repos/RepoBrowser`; full-canvas views pad for the open side panel
- 2026-12-25 — Inspect loads the full atom, Ask shows citations, Pulse uses server counts, Hey threads/reactions/tasks/polling work; write controls follow `can_write`

- 2026-12-13 — `AgentConnectModal.tsx`, `V2Shell.tsx`, `App.tsx`: consolidated menu (Connect / Daemon / Display), in-UI seat token minting + Device OAuth tab, truthful Cloudflare Access status mode + live seat presence

- 2026-11-09 — `v2shell.css`: pre wrapping inside palette dialog
- 2026-11-09 — `V2Shell.tsx`: Connect an agent menu item and panel (endpoint + Claude Code/JSON snippets)
- 2026-11-09 — `App.tsx`: mcpInfo state + no-restart copy
- 2026-11-07 — `App.tsx`: v2 default, what's-new badge, tier mid then all (50k)
- 2026-11-07 — App mounts `repos/RepoFloorplan` from the v2 palette
- 2026-11-08 — panel re-centres the brain (inset); worksurface buttons keep their own colours; Light is the default theme
- 2026-11-08 — Light/Dark/System theme + reduce-effects in the menu; shell restyled monochrome
- 2026-11-07 — `V2Shell` minimal chrome behind `?brain=v2` (App.tsx early-returns it)
