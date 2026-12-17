# Provenance scope dry-run audit

Read-only check before enabling `KURULTAI_FEATURE_PROVENANCE_SCOPE=1` on production.

## Prerequisites

- A **copy** of the live store (never run against the sole production file while the daemon is writing).
- Same config layout as the source instance (`KURULTAI_ENV`, `config.toml` pointing at the copied `store.db`).

## Command

```bash
KURULTAI_ENV=prod \
KURULTAI_CONFIG=/path/to/copy/config.toml \
kurultai provenance scope-audit \
  --agent-id cursor \
  --device-id laptop-a \
  --max-atoms 500000 \
  --max-examples 50
```

Omit `--agent-id` / `--device-id` to fall back to `KURULTAI_AGENT_ID` and `KURULTAI_DEVICE_ID` in the environment.

## Output

JSON with:

- `total_atoms` — scanned rows (capped by `--max-atoms`)
- `visible_flag_off` — always equals `total_atoms` (no filtering)
- `visible_flag_on` — count that would remain visible for the simulated caller scope
- `hidden_when_flag_on` — atoms that would drop out of search/recall
- `safe_to_enable` — `false` when `visible_flag_on == 0` (do not flip the flag)
- `warnings` — human-readable blockers (empty scope rejected before scan; zero visibility; truncated scan)
- `scan_truncated` — `true` when `total_atoms` hit `--max-atoms`
- `examples_hidden` — sample rows (id, source, provenance fields)

The command opens the SQLite store **read-only** (no migrations, no writes). Exit status is **1** when `safe_to_enable` is false. Use a **copy** of production `store.db` with schema v18+ (provenance_json).