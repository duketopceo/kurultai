---
index: kurultai/v1
folder: website/src/components
parent: website/src/INDEX.md
updated: 2026-12-25
version: 15
---

# `website/src/components`

**Does:** Dashboard panels
**Up:** [`website/src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../docs/agent-index.md)

## Children

- [`chatboard/`](chatboard/INDEX.md) — A2A agent chatboard
- [`hey-kanban/`](hey-kanban/INDEX.md) — Hey kanban view (lane-token cards)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`ActivityPanel.tsx`](ActivityPanel.tsx) | Activity feed | `website/src/components/../api` · `website/src/components/../types` | — | 2026-08-01 | 1 | 2026-08-16 indexed (v1 seed) |
| [`HeyPanel.tsx`](HeyPanel.tsx) | Hey API boundary: polls `/api/hey/*`, maps VMs, mounts Chatboard | `../api` · `./chatboard/Chatboard` · `./chatboard/chatboard-mapping` | — | 2026-09-19 | 4 | 2026-09-19 active-thread resolution prefers id over name — stops hopping when a thread is named with another thread's UUID · 2026-09-11 real endpoints wired (unread map, presence map, reaction index, post/react) · 2026-09-06 thin wrapper → chatboard (U3) · dogfood slice |
| [`HumanAccess.tsx`](HumanAccess.tsx) | Human login gate + Access settings panel | `../auth` | — | 2026-12-25 | 2 | 2026-12-25 login name from page host · 2026-09-04 owner/hub key UX; agent keys separate |
| [`AskPanel.tsx`](AskPanel.tsx) | Ask UI | `website/src/components/../api` | — | 2026-08-01 | 1 | 2026-08-16 indexed (v1 seed) |
| [`BrainStage.tsx`](BrainStage.tsx) | 3D stage host + `__kurultaiBrain` metrics handle + BrainHud chip + intentional-link selection; ontology mode renders OntologyBoard overlay | `website/src/components/../brain/BrainView` · `website/src/components/../brain/linkSelect` · `website/src/components/../types` · `website/src/components/OntologyBoard` | — | 2026-09-14 | 4 | 2026-09-14 ontology mode → `OntologyBoard` overlay (#316) · 2026-09-12 buildLinks routes through selectIntentionalLinks 2026-09-12 buildLinks routes through selectIntentionalLinks (top-K nominations + low-degree survivors) · 2026-09-07 buildLinks strength = shared-tag count · 2026-09-06 BrainHud live FPS/neurons/synapses chip · 2026-09-06 expose `window.__kurultaiBrain` for `metrics()` · 2026-08-16 indexed (v1 seed) |
| [`OntologyBoard.tsx`](OntologyBoard.tsx) | Flowsint-style 2D ontology board: entity cards, typed edges, context menus, relate/add dialogs | `@xyflow/react` · `./ontology-board.css` · `website/src/api` · `website/src/brain/layout/ontoBoard` · `website/src/types` | — | 2026-12-25 | 2 | 2026-12-25 imports its own stylesheet so both shells size and style the board (#604) · 2026-09-14 added (#316) |
| [`ontology-board.css`](ontology-board.css) | Ontology board sizing, cards, edges, menus, dialogs (legacy CSS variables) | — | `website/src/components/OntologyBoard` | 2026-12-25 | 1 | 2026-12-25 moved out of `styles.css` (#604) |
| [`CommandRail.tsx`](CommandRail.tsx) | Right-side tabbed command rail: Hey / Repos / Logs / Settings | `../App` · `../styles.css` | — | 2026-09-13 | 1 | 2026-09-13 added (v2 chrome) |
| [`CommandStrip.tsx`](CommandStrip.tsx) | Compact top-pill: search, tier toggles, memory-horizon | `website/src/components/../types` · `website/src/components/../api` · `website/src/components/../repoLattice` | — | 2026-09-13 | 2 | 2026-09-13 packed into top pill for v2 chrome · 2026-08-16 indexed (v1 seed) |
| [`InspectorPanel.tsx`](InspectorPanel.tsx) | Atom inspector + ontology promote | `../api` · `../types` | — | 2026-12-25 | 3 | 2026-12-25 show open-file errors · 2026-09-05 suggest+promote · 2026-08-16 indexed (v1 seed) |
| [`LogsPanel.tsx`](LogsPanel.tsx) | Structured monospace log stream with agent/source tags and filtering | `../App` · `../types` · `./SettingsPanel` | — | 2026-09-13 | 1 | 2026-09-13 added (v2 chrome) |
| [`MissionControl.tsx`](MissionControl.tsx) | Collapsible bottom Mission Control strip: Pulse / Focus / Synthesize / Ask | `../App` · `../styles.css` | — | 2026-09-13 | 1 | 2026-09-13 added (v2 chrome) |
| [`RepoBrain.tsx`](RepoBrain.tsx) | Repo brain panel | `website/src/components/../brain/BrainView` · `website/src/components/../api` · `website/src/components/../repoLattice` · `website/src/components/../types` | — | 2026-09-05 | 2 | 2026-09-05 fetchGraph with limit for repo list/repo view · 2026-08-16 indexed (v1 seed) |
| [`SettingsPanel.tsx`](SettingsPanel.tsx) | Settings tab: theme, tiers, MCP lanes, data sources, logs viewer | `../App` · `../styles.css` · `../types` | — | 2026-09-13 | 1 | 2026-09-13 added (v2 chrome) |
| [`StatsPanel.tsx`](StatsPanel.tsx) | Stat cards | `website/src/components/../types` | — | 2026-08-12 | 1 | 2026-08-16 indexed (v1 seed) |
| [`DbView.tsx`](DbView.tsx) | Read-only store browser page (`#/db`) | `../api` · `TopBar` | — | 2026-09-08 | 1 | 2026-09-08 added |
| [`ProposalsPanel.tsx`](ProposalsPanel.tsx) | O3 ontology review queue: pending proposals, approve/reject (humans) | `../api` · `../types` | `website/src/App.tsx` | 2026-12-25 | 2 | 2026-12-25 per-item bulk errors, failed items stay selected, truncation notice, UTC date bounds (#540) · 2026-09-11 added (#118) |
| [`TopBar.tsx`](TopBar.tsx) | Top bar + Access settings + theme | `../version` · `../auth` · `HumanAccess` | — | 2026-09-04 | 3 | 2026-09-04 Access settings button · 2026-08-16 indexed (v1 seed) |

## Recent

- 2026-12-25 — `HumanAccess.tsx`: login name from page host
- 2026-12-25 — `ProposalsPanel.tsx`: bulk errors and truncation shown (#540)
- 2026-12-25 — ontology board styles moved to `ontology-board.css`; fixes the 0px board in `/ui/?brain=v1` (#604)
- 2026-12-25 — `/api/open`: custom header required, HEAD refused, not mounted with OAuth or admin token
- 2026-11-07 — `BrainStage` renders v2 by default (`?brain=v1` for legacy)
- 2026-11-08 — BrainStage `theme` / `effects` props
- 2026-11-08 — BrainStage `pixel` prop (32-bit mode)
- 2026-11-07 — `BrainStage`: `?brain=v2` lazily loads `brain/v2/BrainV2` (code-split); `buildLinks` moved to `brain/v2/links.ts`; shared `BrainLike` surface
- 2026-09-20 — `BrainStage` BrainHud feeds FPS samples to `perf.ts` reporter (#102 client telemetry)
- 2026-09-15 — `OntologyBoard`: edge context menu (Delete link), node Delete entity w/ inline confirm, Escape closes overlays (#320)
- 2026-09-14 — `OntologyBoard.tsx`: Flowsint-style 2D `@xyflow/react` board replaces the 3D ontology layout (context menus, relate dialog, add entity, persisted drag) (#316)
- 2026-09-13 — v2 chrome layout: `CommandRail.tsx`, `MissionControl.tsx`, `LogsPanel.tsx`, `SettingsPanel.tsx`; `CommandStrip.tsx` packed into top pill; `ui/` rebuilt
- 2026-09-12 — `BrainStage.buildLinks` routes through `selectIntentionalLinks` (`brain/linkSelect.ts`): clique-fill culled to nominated backbones + unconditional bridge/leaf edges
- 2026-09-11 — `ProposalsPanel.tsx`: O3 ontology review queue — pending proposals with approve/reject, refreshes ontology on approve (#118)
- 2026-09-11 — merged: chatboard child + HeyPanel wrapper (U3 of plan 2026-09-05-002) integrated alongside incoming BrainStage HUD/metrics + DbView store browser work
- 2026-09-08 — `DbView.tsx` read-only store browser at `#/db` (tabs, sort, filter, pager); TopBar nav link
- 2026-09-07 — `buildLinks`: pair strength = number of shared tags (drives synapse opacity + layout springs)
- 2026-09-06 — `BrainStage`: `BrainHud` top-right mono readout (FPS · NEURONS · SYNAPSES), hidden on mobile; `.brain-hud` style in styles.css
- 2026-09-06 — `BrainStage`: expose `window.__kurultaiBrain` (metrics console handle), removed on dispose
- 2026-09-05 — RepoBrain fetchGraph limit wiring for repo list/repo view
- 2026-09-05 — BrainStage forbidden zone: secondary chrome tokens/CSS only below cortex; do not restyle BrainView palette/camera
- 2026-09-04 — HumanAccess gate + Access settings in TopBar
- 2026-09-04 — add token reset button and fix /ui/ nav link
- 2026-08-16 — indexed this folder (v1 seed)

