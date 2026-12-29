---
title: UI design system (fonts, tokens, components) - Plan
type: feat
date: 2026-12-25
artifact_contract: ce-unified-plan/v1
artifact_readiness: implementation-ready
product_contract_source: ce-plan-bootstrap
execution: code
---

# UI design system - Plan

PR4 of the 4-PR sequence in `docs/plans/2026-12-24-2358-fix-ui-pages-work-plan.md`.

## Product Contract

- R1. No page load requests a third-party font host; chosen families ship in the bundle with their licence.
- R2. One token set (`website/src/next/tokens.css`) drives colour, type, spacing, radius, elevation, focus and motion on every surface.
- R3. Dark and light both come from tokens. No CSS filter inversion.
- R4. The keyboard focus ring reaches 3:1 contrast on every surface in both themes.
- R5. Shared primitives (button, field, toggle, card, badge, tabs, toast, dialog, state, CopyBlock, TokenReveal, confirm button) back the call sites.
- R6. Legacy bundle review findings are fixed: claim field guards, `since` cutoff, safe storage writes, no invented "connected" agent list, repo lists from `/api/repos`, saved layout and load tier read back.
- R7. The system is documented in `docs/design/design-system.md`.

Out of scope: brain rendering and layout algorithms; backend behaviour; the ontology worksurface section beyond what a shared primitive needs (open PR #611 edits it).

## Planning Contract

- KTD1. IBM Plex Sans for UI, headings and prose; IBM Plex Mono for data, code and HUD labels. One OFL family drawn for technical tools, with distinct 0/O and 1/l/I. Orbitron is retired: wide, hard to read below 20px. Pixelify Sans stays for 32-bit mode.
- KTD2. Keep the light theme, as token overrides under `:root[data-theme="light"]`.
- KTD3. Per-surface local palettes are removed, not re-aliased, so a surface cannot drift.
- KTD4. Unimported design-lab copies under `website/src/next/gen/` are deleted; they carry competing palettes and stale notes.
- KTD5. Primitives live in `website/src/ui/`. Arm-and-confirm logic is a pure module so it is unit tested; an armed button expires after a few seconds.

## Implementation Units

- U1. Fonts: `website/src/assets/fonts/`, `website/src/next/fonts.css`; drop `@import` of Google Fonts.
- U2. Tokens: `tokens.css` light block, focus ring; migrate every sheet; delete dead gen dirs.
- U3. Components: `website/src/ui/`; refactor call sites.
- U4. Legacy fixes: `website/src/App.tsx`, `components/`, `state.ts`, new `storage.ts`, tests.
- U5. Docs and INDEX rows; rebuild `ui/` last.

## Verification Contract

`cd website && npm test && npx tsc --noEmit`; `scripts/build-ui.sh` twice under node 22 with no diff; headless browser pass over every surface in both themes against a local daemon with demo data, checking console errors, font requests and focus-ring contrast.

## Definition of Done

R1-R7 hold, gates pass, PR open and unmerged.
