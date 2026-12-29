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

Parity fixtures cover every CLI op above plus BloodQL success/error cases, Unicode normalization, BOM handling, emoji-free tag/hashtag parsing, 400-word chunk splitting, quality-score rounding, duplicate/rerank edge cases, overflow candidate limit, and malformed JSON exit behavior.

## How parity is established

`tools/reference.py` is an independent Python transcription of the Rust behavior, written from reads of the Rust source at `82d77bc` (see `RESEARCH.md` for file list). Golden fixtures in `fixtures/` are generated from that reference and committed. `tools/parity.py` runs the compiled Blood binary on each fixture and compares JSON semantically (floats within `1e-12`); for expected errors it compares error codes only.

This establishes Blood-vs-Python-reference agreement on the fixture set. It does **not** execute the upstream Rust crate as a differential oracle. Rust-host differential tests and direct upstream unit-test replay are not run in this worktree.

## Unverified or out of scope for this branch

- Live Rust host integration and real store round-trips (SQLite FTS5, `sqlite-vec`, Postgres/pgvector).
- JSON/NDJSON record atomization and ingestion adapters.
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
- Gate/merge/ranking interfaces take JSON value objects matching the host's fields; they are not yet connected to real store records.
- The `ping` op is a small CLI sanity check, not a product API.
