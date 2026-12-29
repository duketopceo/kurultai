---
index: kurultai/v1
folder: website/src/repos
parent: website/src/INDEX.md
updated: 2026-12-25
version: 3
---

# `website/src/repos`

**Does:** Repos view (folder browser over the indexed repos); separate from the brain
**Up:** [`website/src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`RepoBrowser.tsx`](RepoBrowser.tsx) | Repo picker, breadcrumb folder list, file chunks that open in Inspect | `website/src/api.ts` · `website/src/repoTree.ts` | `website/src/next/App.tsx` | 2026-12-25 | 2 | 2026-12-25 design system pass · 2026-12-25 replaces the floorplan |
| [`browse.test.ts`](browse.test.ts) | node:test: default repo, folder listing, wide folders, unsupported-hub text | `website/src/repoTree.ts` · `website/src/api.ts` | — | 2026-12-25 | 1 | 2026-12-25 added |

## Recent

- 2026-12-25 — design system pass
- 2026-12-25 — floorplan replaced by a folder browser (R14-R16)
- 2026-11-07 — repos floorplan view behind the v2 palette (U3)
