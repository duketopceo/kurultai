---
index: kurultai/v1
folder: src/provenance
parent: src/INDEX.md
updated: 2026-12-17
version: 1
---

# `src/provenance`

**Does:** Provenance visibility audit helper (dry-run before enabling scope flag)
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`audit.rs`](audit.rs) | Read-only scope visibility report; rejects empty caller scope; simulates flag-on without env mutation | `src/provenance.rs` · `src/store` | `src/main.rs` · `docs/provenance-scope-audit.md` | 2026-12-17 | 1 | 2026-12-17 scope-audit hardening for Foundry provenance ship |

## Recent

- 2026-12-17 — `audit.rs`: dry-run visibility audit CLI support