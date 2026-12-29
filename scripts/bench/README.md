# Kurultai local performance harness

`perf-smoke.py` builds a deterministic temporary markdown store and measures the
surfaces that regressed in the 2026-12-28 benchmark rerun: cold/no-op/one-file
index, CLI status and search, MCP first search and RSS, HTTP startup, and HTTP
concurrency. It also checks exact search limits 1 through 12.

The script never reads a configured store. Every run creates
`kurultai-perf-smoke-*` under the system temp directory and deletes only that
directory unless `--keep-work` is passed.

## Requirements

- Python 3.11+ (standard library only).
- Release binaries to compare. Build the candidate with `cargo build --release --locked`.
- No API keys or network access. The child environment strips `KURULTAI_*` and
  common model keys, then sets its own config, home, plain, and log variables.

## Fixture

Default fixture: 800 notes documents, 10 paragraphs per note, 110 words per
paragraph, 30 pond noise documents, seed `20261228`, query `memory`. The notes
index to 2400 atoms and the pond documents to 30, for 2430 expected atoms.
Each note has 3 chunks; the pond fixture has one atom per document. The manifest
in output JSON includes the seed, counts, byte count, SHA-256, and expected atom
count.

Indexing normally quarantines the repeated-noise pond source through the quality
gate. The benchmark promotes only that generated source to trusted after indexing,
matching the existing-store shape that exposed the noisy-source limit bug. The
promotion is verified by atom and pond counts.

## Modes

```bash
# Full interleaved candidate/baseline run, JSON plus readable summary
python3 scripts/bench/perf-smoke.py \
  --binary target/release/kurultai \
  --baseline /path/to/kurultai-f3b3e80 \
  --json /tmp/kurultai-perf.json

# Correctness only: fixture atom count and limits 1-12
python3 scripts/bench/perf-smoke.py \
  --binary target/release/kurultai --correctness-only

# Limit sweep only, with per-limit median and range
python3 scripts/bench/perf-smoke.py \
  --binary target/release/kurultai --limit-sweep

# Small fixture while the host is busy
python3 scripts/bench/perf-smoke.py \
  --binary target/release/kurultai --files 20 --noisy-files 30 \
  --allow-high-load --cold-runs 1 --noop-runs 1 --incremental-runs 1 \
  --status-runs 1 --search-runs 1 --sweep-runs 1 --mcp-runs 1 \
  --http-startup-runs 1 --http-batches 1
```

Full mode reports run count, p50, p95, min, and max. Cold index, no-op index,
and one-file incremental index use `/usr/bin/time -l` where available for RSS.
HTTP load reports latency summaries and sampled child RSS.

## Host load and correctness

Timing phases are skipped when the 1-minute load average exceeds `--max-load`
(default: CPU count). The run then prepopulates once untimed, records
`timings_skipped`, and runs the limit sweep. `--allow-high-load` disables the
gate and records the load so noisy results are not mistaken for a clean run.

Correctness checks run on the candidate and optional baseline. Full mode checks:

- fixture atom count and status atom count
- limit sweep exact counts 1 through 12
- no-op index reports zero indexed atoms and leaves the atom count unchanged
- one-file incremental index reports one fetched file and indexes at least one atom
- CLI status and limit-10 search
- MCP first search returns 10 results
- HTTP startup first search returns 10 results
- HTTP c1 search returns 10 valid results per call
- pinned HTTP `source=pond&limit=3` returns three results

The exit code is 0 only when the candidate checks pass. Baseline failures are
recorded for comparison and do not determine the exit code. The script is a
local measurement and correctness tool. It is not a CI wall-clock gate.
