# governor/

MemOrch-style pre-injection memory partition (recall + ask).

| File | Does | Needs | Touches | Stamp | Ver |
|------|------|-------|---------|-------|-----|
| [`mod.rs`](mod.rs) | `MemoryGovernor` trait, `NullGovernor`, hit partitioning | `plan` · `types` | `mcp/brain` · `metrics` | 2027-01-01 | 1 |
| [`plan.rs`](plan.rs) | `RawMemoryPlan::reconcile` (memorch precedence) | — | `mod` | 2027-01-01 | 1 |

**Recent**

- 2027-01-01 — WO-1: core contract, feature flag, `[governor]` config