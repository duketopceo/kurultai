# Parity status and claim boundary

Branch: `feat/blood-core-rewrite` (worktree `/Users/lukekimball/dev/kurultai-blood`)
Base: `82d77bc664ac7a02e2064d2bd480ba39e99c069c` (`main`, read-only checkout)
Blood toolchain: `0.0.23`

## Verified in this worktree

| Check | Command | Result |
|-------|---------|--------|
| Blood type/compile check | `blood check` | `ok: check` |
| Blood inline tests | `blood test` | 20 passed, 0 failed |
| Release build | `blood build --release -o kurultai-core` | built 570K binary |
| Reference sanity checks | `python3 tools/selftest_reference.py` | `reference selftest: ok` |
| Blood vs Python parity | `python3 tools/parity.py` | 92/92 fixtures pass |
| Rust baseline (feature off) | `cargo test --locked --lib` | 242 passed, 0 failed |
| Rust differential oracle + BloodQL typing | `cargo test --locked --features blood-core --lib blood_core` | 7 passed, 0 failed (68 Rust-vs-Blood fixtures + 23 typed BloodQL checks) |
| Rust sidecar integration | `cargo test --locked --features blood-core --test blood_sidecar` | 4 passed, 0 failed |
| Rust runtime gate hook | `cargo test --locked --features blood-core --test blood_hook` | 1 passed, 0 failed |

Parity fixtures cover every CLI op above plus BloodQL success/error cases, Unicode normalization, BOM handling, emoji-free tag/hashtag parsing, 400-word chunk splitting, quality-score rounding, duplicate/rerank edge cases, overflow candidate limit, and malformed JSON exit behavior.

## How parity is established

`tools/reference.py` is an independent Python transcription of the Rust behavior, written from reads of the Rust source at `82d77bc` (see `RESEARCH.md` for file list). Golden fixtures in `fixtures/` are generated from that reference and committed. `tools/parity.py` runs the compiled Blood binary on each fixture and compares JSON semantically (floats within `1e-12`); for expected errors it compares error codes only.

This establishes Blood-vs-Python-reference agreement on the fixture set. In addition, `src/blood_core_tests.rs` now runs the compiled Blood binary against the actual Rust functions for all 68 non-BloodQL fixtures, including the quality gate against a real temporary `SqliteVecStore`, and validates all 23 BloodQL fixtures through both the raw sidecar result and the typed `BloodCore::plan` boundary. `tests/blood_sidecar.rs` verifies a real SQLite store gate round-trip, proves sidecar evaluation leaves store row count unchanged, checks missing-binary errors, and checks the feature default is off. `tests/blood_hook.rs` flips the runtime flag with a fake sidecar to prove `quality::gate::evaluate` dispatches to Blood when enabled, then falls back to the Rust gate when the flag is off or the sidecar binary is missing.

## Unverified or out of scope for this branch

- Host retrieval execution of BloodQL plans (typed plan boundary only; no store call compiler yet). SQLite FTS5, `sqlite-vec`, Postgres/pgvector, and local embeddings remain Rust-only and are not replaced.
- Full daemon/HTTP/MCP end-to-end integration behind the gate hook (the hook is tested at `quality::gate::evaluate` with a fake sidecar process). JSON/NDJSON record atomization and ingestion adapters are not wired to Blood.
- HTTP/MCP transports, auth, daemon watch/poll, embeddings, LLM synthesis/rerank, export/import, admin keys.
- Deployability, performance, or production security review.
- Exact Unicode lowercase expansion for characters whose lowercase is multi-character (for example `İ`); Blood core lowers per character, while Rust `char::to_lowercase` can expand. Fixtures cover common accented lowercase only.

## Known Blood/toolchain limits that shape scope

- `std.crypto` is early pre-alpha and unaudited; SHA-256 is used only for content addressing, not security.
- Upstream Blood `pkg/bsqlite` refuses writes to non-FTS5 virtual tables such as `sqlite-vec` `vec0`, so the current storage layer cannot be replaced by a pure-Blood SQLite writer without a schema/storage redesign.
- Upstream Blood TLS is early pre-alpha and unaudited, blocking a safe pure-Blood HTTPS client for OpenRouter until hardened.
- Local ONNX embeddings (`fastembed`), Postgres pgvector, OS file notifications (`notify`), and Rust-embedded UI assets remain native/host concerns in the current design.

## Known deviations / limits in this branch

- `frontmatter` implements the Rust simple YAML subset (flat key/value lines, quote stripping, comments), not full YAML.
- BloodQL is plan-only; no host execution path is wired.
- The gate path now connects to a real Rust SQLite store through `evaluate_gate_via_store` and is covered by integration tests. Merge/ranking/atomization interfaces still take JSON value objects matching host fields and are not wired into pipeline/store paths.
- The `ping` op is a small CLI sanity check, not a product API.
