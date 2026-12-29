---
index: kurultai/v1
folder: website/src/next/gen/store-db
parent: website/src/next/gen/INDEX.md
updated: 2026-12-25
version: 2
---

# `website/src/next/gen/store-db`

**Does:** design-lab winner component for the store-db surface (extracted TSX+CSS)
**Up:** [`website/src/next/gen/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`store-db.css`](store-db.css) | design-lab winner output — see ../INDEX.md | — | — | 2026-12-25 | 2 | 2026-12-25 design tokens and shared primitives · 2026-09-27 extracted (plan U4) |
| [`store-view.tsx`](store-view.tsx) | Atoms table with source, lane and memory-tier filters, paging and full-atom inspector (design-lab base) | `website/src/storeQuery.ts` · `./store-db.css` | `website/src/next/StoreScreen.tsx` | 2026-12-25 | 3 | 2026-12-25 design tokens and shared primitives · 2026-12-25 wired to `/api/db/atoms` · 2026-09-27 extracted (plan U4) |

## Recent

- 2026-12-25 — design tokens and shared primitives
- 2026-12-25 — mounted as the Store view; atoms only
- 2026-09-27 — extracted from design-lab/out; indexed (plan U4)
