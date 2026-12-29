---
index: kurultai/v1
folder: website
parent: INDEX.md
updated: 2026-12-29
version: 16
---

# `website`

**Does:** Brain UI source (Vite) — do not add a second dashboard
**Up:** [`INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../docs/agent-index.md)

## Children

- [`src/`](src/INDEX.md) — Dashboard React/TS source

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`README.md`](README.md) | How to run Vite preview + build-ui.sh | — | — | 2026-10-19 | 3 | 2026-10-19 node-22 note on build-ui.sh · 2026-09-04 clarify source is website/src and scripts/build-ui.sh prunes stale assets · 2026-08-16 indexed (v1 seed) |
| [`brain.html`](brain.html) | Brain page HTML entry + favicon/theme meta | — | `src/http/mod.rs` · `src/mcp/brain.rs` · `src/query/context.rs` · `src/query/hybrid.rs` | 2026-09-06 | 2 | 2026-09-06 favicon link, theme-color, hosted-neutral description, ui-version sync · 2026-08-16 indexed (v1 seed) |
| [`ui-next.html`](ui-next.html) | ui-next page HTML entry (plan U4 parallel surface) | — | `src/next/main.tsx` | 2026-09-27 | 1 | 2026-09-27 added |
| [`package-lock.json`](package-lock.json) | npm lockfile | — | 2026-12-29 | 3 | 2026-12-29 bump to 0.8.0 · 2 | 2026-11-07 lock `@openrouter/sdk` · 2026-08-16 indexed (v1 seed) |
| [`package.json`](package.json) | Brain UI npm package (Vite) | — | 2026-12-29 | 5 | 2026-12-29 version → 0.8.0 · 4 | 2026-11-07 add `@openrouter/sdk` 1.5.65 · 2026-09-14 add `@xyflow/react` for the ontology board (#316) · 2026-09-11 version → 0.6.0 + test script covers all src/**/*.test.ts 2026-09-11 version → 0.6.0 + test script covers all src/**/*.test.ts · 2026-08-16 indexed (v1 seed) |
| [`public/favicon.svg`](public/favicon.svg) | Brain tab icon — copied to `ui/favicon.svg` on build | `brain.html` | `ui/favicon.svg` | 2026-09-13 | 2 | 2026-09-13 re-added for v2 chrome build · 2026-09-06 added |
| [`tsconfig.json`](tsconfig.json) | TS config | — | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`vite.config.ts`](vite.config.ts) | Vite config; multi-entry build (brain + ui-next) into ui/ | — | — | 2026-09-27 | 2 | 2026-09-27 multi-entry input for ui-next · 2026-08-16 indexed (v1 seed) |

## Recent

- 2026-12-29 — package version → 0.8.0; UI rebuilt for release
- 2026-12-28 — stale code removed: unread `loadMsg` state and `theme` field
- 2026-12-25 — dead code: unused prop, import and type alias removed
- 2026-12-25 — design system: self-hosted fonts, one token set, shared components
- 2026-12-25 — settings review fixes (PR2)
- 2026-12-25 — settings page, settings API, agent access controls (PR2)
- 2026-12-25 — ontology board renders in `/ui/?brain=v1`; `ui/` rebuilt (#604)
- 2026-12-25 — `/api/open`: custom header required, HEAD refused, not mounted with OAuth or admin token
- 2026-11-09 — Brain background: monochrome ribbon field (ThreeUI credit in `public/credits.txt`); lane default themes
- 2026-11-09 — Connect an agent menu panel (MCP endpoint + snippets); no more restart copy after key save
- 2026-10-19 — README: build-ui.sh runs under node 22 (script now fails closed on other majors)
- 2026-09-27 — ui-next parallel surface: `ui-next.html` entry + `src/next/` app (design-lab stitch, plan U4)

- 2026-09-15 — board v2 delete UX; `ui/` rebuilt (#320)
- 2026-09-14 — ontology board: `@xyflow/react` dep; `src/components/OntologyBoard.tsx`; `src/brain/layout/ontoBoard.ts`; `ui/` rebuilt (#316)
- 2026-09-13 — v2 chrome layout: `src/App.tsx` + `src/styles.css` grid; new components `CommandRail.tsx`, `MissionControl.tsx`, `LogsPanel.tsx`, `SettingsPanel.tsx`; `ui/` rebuilt
- 2026-09-12 — `src/brain/` neuron motif (plan 2026-09-12-001): dendrite.ts + spikes.ts; soma facets, corona sprites, traveling spikes; `ui/` rebuilt
- 2026-09-12 — `src/brain/BrainView.ts` cortex-doctrine rebalance: pale-white nodes, tighter halos, synapse shimmer/zap tick; `ui/` rebuilt
- 2026-09-11 — O3 review queue: ProposalsPanel + proposals.ts + api fns (#118)
- 2026-09-11 — package.json: version 2.0.0 → 0.6.0 (aligned with crate); test:layout → test over all website test files
- 2026-09-08 — `#/db` route + `DbView` store browser; styles: `.db-*` table chrome
- 2026-09-06 — housekeeping: `brain.html` favicon + meta fix; `public/favicon.svg`; de-local copy in TopBar/AskPanel/App footer/ActivityPanel/HumanAccess
- 2026-09-05 — tiered graph fetch: api.ts GraphQuery + App.tsx/RepoBrain limit wiring
- 2026-09-04 — token gate auth flow; README updated for build-ui.sh
- 2026-08-16 — indexed this folder (v1 seed)
