---
index: kurultai/v1
folder: website/src/ui
parent: website/src/INDEX.md
updated: 2026-12-25
version: 1
---

# `website/src/ui`

**Does:** Shared UI primitives for both web shells
**Up:** [`website/src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`index.tsx`](index.tsx) | Button, fields, Card, Badge, Tabs, Toast, Dialog, state, CopyBlock, TokenReveal, ConfirmButton | `website/src/ui/confirm.ts` | `website/src/next` | 2026-12-25 | 1 | 2026-12-25 added |
| [`ui.css`](ui.css) | Styles for the primitives, tokens only | `website/src/next/tokens.css` | `website/src/ui/index.tsx` | 2026-12-25 | 1 | 2026-12-25 added |
| [`confirm.ts`](confirm.ts) | Arm-then-confirm state with expiry | — | `website/src/ui/index.tsx` | 2026-12-25 | 1 | 2026-12-25 added |
| [`confirm.test.ts`](confirm.test.ts) | Tests for arming and expiry | `website/src/ui/confirm.ts` | — | 2026-12-25 | 1 | 2026-12-25 added |

## Recent

- 2026-12-25 — added shared primitives and expiring confirm
