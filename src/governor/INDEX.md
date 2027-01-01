---
index: kurultai/v1
folder: src/governor
parent: src/INDEX.md
updated: 2027-01-01
version: 1
---

# `src/governor`

**Does:** MemOrch-style pre-injection memory partition (recall + ask)
**Up:** [`src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../docs/agent-index.md)

## Children

- (none)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`mod.rs`](mod.rs) | `MemoryGovernor` trait, `NullGovernor`, hit partitioning | `plan` · `types` | `mcp/brain` · `metrics` | 2027-01-01 | 1 | 2027-01-01 WO-1 core |
| [`plan.rs`](plan.rs) | `RawMemoryPlan::reconcile` (memorch precedence) | — | `mod` | 2027-01-01 | 1 | 2027-01-01 WO-1 core |
| [`openrouter.rs`](openrouter.rs) | OpenRouter fast-mode judge | `prompts` · `security` | `mod` · `app/context` | 2027-01-01 | 1 | 2027-01-01 WO-2 judge |
| [`prompts.rs`](prompts.rs) | 4-axis partition prompt rubric | — | `openrouter` | 2027-01-01 | 1 | 2027-01-01 WO-2 judge |
| [`metrics.rs`](metrics.rs) | `kurultai_governor_*` Prometheus counters | — | `metrics` | 2027-01-01 | 1 | 2027-01-01 WO-5 metrics |

## Recent

- 2027-01-01 — MemOrch governor WO-1 … WO-5 (default-off `memory_governor`)