# Blood slice ports

Side-by-side Blood rewrites of six Kurultai pure functions. Rust stays the oracle. Nothing here is linked into the daemon, CLI, or Brain UI.

Blood is early pre-alpha. The compiler is installed only on a worker (`~/.local/blood`), not as a Kurultai dependency.

## Slices

| Package | Rust oracle | Scope |
| --- | --- | --- |
| [`rrf/`](rrf/) | `src/query/rrf.rs` | `candidate_limit`, `fuse_rrf_ids` |
| [`metrics/`](metrics/) | `src/eval/metrics.rs` | recall, precision, MRR, nDCG, mean |
| [`extract/`](extract/) | `src/ontology/extract.rs` | parse half only |
| [`dump/`](dump/) | `src/ingest/dump.rs` | markdown parse; no atom ids |
| [`tier/`](tier/) | `src/memory/tier.rs` | `classify` / `classify_atom` with `now` passed in |
| [`gaps/`](gaps/) | `src/query/gaps.rs` | `analyze_gaps` on a slim hit |

## Run

```sh
# Blood 0.0.22 on this worker only
export PATH="$HOME/.local/blood:$PATH"
cd experiments/blood
blood test
./compare.sh
```

`compare.sh` runs the existing Rust unit tests, `blood test`, then diffs printer output. Float lines match within `1e-12`. Dump comparison skips atom ids.
