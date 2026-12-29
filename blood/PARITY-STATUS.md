# Parity status and claim boundary

Branch: `feat/blood-core-rewrite` (worktree `/Users/lukekimball/dev/kurultai-blood`)
Base: `82d77bc664ac7a02e2064d2bd480ba39e99c069c` (`main`, read-only checkout)
Blood toolchain: `0.0.23`

## Verified in this worktree

| Check | Command | Result |
|-------|---------|--------|
| Blood type/compile check | `blood check` | `ok: check` |
| Blood inline tests | `blood test` | 30 passed, 0 failed |
| Release build | `blood build --release -o kurultai-core` | built 651K binary |
| Reference sanity checks | `python3 tools/selftest_reference.py` | `reference selftest: ok` |
| Blood vs Python parity | `python3 tools/parity.py` | 166/166 fixtures pass |
| Rust baseline (feature off) | `cargo test --locked --lib -- --test-threads=1` | 242 passed, 0 failed |
| Rust differential oracle + BloodQL typing | `cargo test --locked --features blood-core --lib blood_core` | 12 passed, 0 failed (10 Blood core unit checks + 2 differential tests: 142 valid Rust-vs-Blood fixtures, 23 typed BloodQL checks, 7 malformed-dump rejection cases) |
| Full feature lib | `cargo test --locked --features blood-core --lib` | 254 passed, 0 failed |
| Rust sidecar integration | `cargo test --locked --features blood-core --test blood_sidecar` | 4 passed, 0 failed |
| Rust runtime gate hook | `cargo test --locked --features blood-core --test blood_hook` | 1 passed, 0 failed |
| MCP read integration | `cargo test --locked --features blood-core --test blood_reads_mcp` | 1 passed, 0 failed |
| CLI read integration | `cargo test --locked --features blood-core --test blood_reads_cli` | 1 passed, 0 failed |
| HTTP read integration | `cargo test --locked --features blood-core --test blood_reads_http` | 1 passed, 0 failed |
| Sidecar boundary hardening | `cargo test --locked --features blood-core --test blood_sidecar_hardening` | 6 passed, 0 failed |
| Sidecar runtime timeout config | `cargo test --locked --features blood-core --test blood_sidecar_config` | 1 passed, 0 failed |
| Full feature integration suite | `cargo test --locked --features blood-core --tests` | passed |

Parity fixtures cover every CLI op above plus BloodQL success/error cases, Unicode normalization, BOM handling, emoji-free tag/hashtag parsing, 400-word chunk splitting, quality-score rounding, duplicate/rerank edge cases, overflow candidate limit, JSON/NDJSON record atomization (single object, arrays, empty arrays, NDJSON comments/CRLF, title/content precedence, tags/metadata, duplicate keys, sorted canonical fallback content, number normalization), extractive synthesis/citation metadata (empty fields, excerpt offsets with Unicode truncation, URL/file/section precedence, GitHub title fallback, separator priority, hit/citation/line/confidence caps), graph-chain ordering/deduplication/exclusion, `who_knows` aggregation/empty input, markdown context coordinates with `u32` parsing edge cases, hit/neighbor excerpt caps and whitespace fallback, budgeted newline merging with empty/zero/Unicode caps, source diversification per-source caps, overflow ordering, case-sensitive/Unicode sources and empty/zero-limit edges, soft-label normalization trim/clamp/empty-name filtering/16-label pre-filter cap/alias preservation, agent atom view excerpt cap-zero, summary-over-cap/equal-cap, default-cap, and Unicode byte-length/character-slicing edges, deployment environment aliases/canonical names/storage paths/log filters/key requirements plus invalid ASCII-lowered error messages, secret redaction (first Bearer token with Rust Unicode whitespace, empty/immediate-whitespace tokens, non-ASCII tokens, `sk-`/`sk_live_`/`sk_test_` prefix order and threshold, only first prefix occurrence, Unicode before prefix), BloodDB vector cosine fixtures for orthogonal/identical/opposite/mixed vectors and a 17-component SIMD-plus-tail case, and malformed JSON exit behavior.

## How parity is established

`tools/reference.py` is an independent Python transcription of the Rust behavior, written from reads of the Rust source at `82d77bc` (see `RESEARCH.md` for file list). Golden fixtures in `fixtures/` are generated from that reference and committed. `tools/parity.py` runs the compiled Blood binary on each fixture and compares JSON semantically (floats within `1e-12`); for expected errors it compares error codes or exact error strings as appropriate.

This establishes Blood-vs-Python-reference agreement on the fixture set. In addition, `src/blood_core_tests.rs` now runs the compiled Blood binary against the actual Rust functions for all 142 non-BloodQL fixtures, including the quality gate against a real temporary `SqliteVecStore`, the synthesis/citation/graph-chain/`who_knows` helpers against `synthesize`/`types` (with `Answer` serialized through serde), soft-label normalization against `types::normalize_soft_labels`, agent view excerpt derivation against `brain::AgentAtomView::from_atom`, deployment environment profiles against `environment::Environment`, secret redaction against `security::redact_secrets`, the markdown context helpers against `query::context`, source diversification against `mcp::brain::diversify_by_source`, and the adapted BloodDB cosine kernel against an independent scalar f64 Rust oracle, compares malformed JSON/NDJSON rejection behavior against `dump::atomize_bytes`, and validates all 23 BloodQL fixtures through both the raw sidecar result and the typed `BloodCore::plan` boundary. `tests/blood_sidecar.rs` verifies a real SQLite store gate round-trip, proves sidecar evaluation leaves store row count unchanged, checks missing-binary errors, and checks the feature default is off. `tests/blood_hook.rs` flips the runtime flag with a fake sidecar to prove `quality::gate::evaluate` dispatches to Blood when enabled, then falls back to the Rust gate when the flag is off, the sidecar binary is missing, or the timeout config is invalid. `tests/blood_reads_mcp.rs` covers MCP `search`, `recall`, `cite`, and `who_knows` end to end against a temporary SQLite store with a logging wrapper around the real Blood binary: feature-off fallback, read-only auth rejection before dispatch, exact plan requests, trust/project/source behavior, missing binary fallback, and fail-closed fallback for trust widening, raw-SQL response fields, and sidecar rejection. `tests/blood_reads_cli.rs` covers CLI `search` and `who-knows` with feature off/on, fixture output parity, and logged BloodQL requests. `tests/blood_reads_http.rs` covers HTTP search GET/POST, recall, cite, and who_knows through `build_app` against a temporary SQLite store with a logging wrapper around the real Blood binary: feature-off fallback, hub bearer auth rejection before dispatch, exact typed plans, trust/project/source/citation behavior, missing binary fallback, transport failure fallback, and fail-closed fallback for trust widening, raw-SQL response fields, and sidecar rejection with store row count and quarantine lane unchanged. `tests/blood_sidecar_hardening.rs` verifies the sidecar boundary: a hung sidecar times out and its shell and background descendant are both killed and reaped, invalid binary paths (relative, directory, non-executable, missing) are rejected, an inherited secret variable is absent from the child environment, oversized stdout/stderr are rejected at their caps, empty/invalid/non-object output is rejected, and small stderr on a failed invocation is truncated to 400 characters. `tests/blood_sidecar_config.rs` verifies `KURULTAI_BLOOD_CORE_TIMEOUT_MS` defaults when unset or empty, accepts values from 1 to 60000 ms, rejects zero, out-of-range, non-digit, whitespace-padded, signed, fractional, and overflowing values, and enforces a configured 250 ms timeout on a hung sidecar.

## Unverified or out of scope for this branch

- BloodQL SQL compilation or execution inside Blood. MCP/CLI/HTTP read paths validate typed plans then execute existing Rust SQL/store calls; SQLite FTS5, `sqlite-vec`, Postgres/pgvector, and local embeddings remain Rust-only and are not replaced.
- Live daemon over TCP sockets and full daemon lifecycle integration behind the gate hook (the hook is tested at `quality::gate::evaluate` with a fake sidecar process; MCP read paths are tested via `handle_message`, CLI paths via the CLI binary, and HTTP read paths via `build_app` Router oneshot requests). JSON/NDJSON record atomization is ported as a pure Blood operation, but ingestion adapters and pipeline wiring are not wired to Blood.
- MCP/HTTP transport implementations, HTTP routing and auth middleware, daemon watch/poll, embeddings, LLM synthesis/rerank, export/import, admin keys.
- Runtime secret redaction wiring: `redact_secrets` is ported as a pure Blood op with Python/fixture parity and a Rust differential oracle, but host logging and redaction remain Rust-owned and are not wired to Blood.
- Runtime synthesis wiring: deterministic extractive answer, citation metadata, graph-chain, and `who_knows` helpers are ported as pure Blood ops, but the synthesis service/OpenRouter calls are not wired to Blood and remain Rust-owned.
- Runtime markdown context wiring: chunk-coordinate parsing, hit/neighbor excerpt selection, and budgeted merges are ported as pure Blood ops, but neighbor store lookups and `expand_markdown_context` execution remain Rust-owned and are not wired to Blood.
- Runtime MCP source diversification wiring: `diversify_by_source` is ported as a pure Blood op, but MCP search orchestration and brain service wiring remain Rust-owned and are not wired to Blood.
- Runtime vector retrieval wiring: `vector_cosine` is a pure Blood op adapted from BloodDB, but `sqlite-vec`/`vec0` queries and embedding ranking remain Rust-owned and are not wired to Blood.
- Runtime soft-label persistence wiring: `normalize_soft_labels` is a pure Blood op, but store writes and Postgres ingestion remain Rust-owned.
- Runtime agent view wiring: excerpt derivation is a pure Blood op, but `AgentAtomView::from_atom` assembly and read-model population remain Rust-owned and are not wired to Blood.
- Runtime environment resolution: alias parsing and profile defaults are pure Blood ops, but `Environment::resolve` reads process environment variables and remains Rust-owned.
- Deployability, performance, or production security review.
- Exact Unicode lowercase expansion for characters whose lowercase is multi-character (for example `İ`); Blood core lowers per character, while Rust `char::to_lowercase` can expand. Fixtures cover common accented lowercase only.

## Known Blood/toolchain limits that shape scope

- `std.crypto` is early pre-alpha and unaudited; SHA-256 is used only for content addressing, not security.
- Upstream Blood `pkg/bsqlite` refuses writes to non-FTS5 virtual tables such as `sqlite-vec` `vec0`, so the current storage layer cannot be replaced by a pure-Blood SQLite writer without a schema/storage redesign.
- Upstream Blood TLS is early pre-alpha and unaudited, blocking a safe pure-Blood HTTPS client for OpenRouter until hardened.
- Local ONNX embeddings (`fastembed`), Postgres pgvector, OS file notifications (`notify`), and Rust-embedded UI assets remain native/host concerns in the current design.

## Known deviations / limits in this branch

- JSON/NDJSON record atomization rejects malformed or non-object records with a generic sidecar `BadInput` error rather than reproducing serde_json error text. Fallback canonical JSON serialization (sorted/deduplicated keys, exponent formatting, escaping) is fixture-verified; exotic float boundaries outside the fixture set are not exhaustively tested.
- `frontmatter` implements the Rust simple YAML subset (flat key/value lines, quote stripping, comments), not full YAML.
- BloodQL validates typed read plans on MCP/CLI/HTTP read paths; no SQL is generated or executed inside Blood.
- Extractive synthesis/citation/graph-chain/`who_knows`, markdown context, source-diversification, soft-label normalization, agent view excerpt, deployment environment profile, and secret redaction pure helpers are fixture- and Rust-differential-verified; runtime read paths do not call these Blood ops yet.
- Source diversification exactly mirrors Rust, including `limit == 0` returning the first hit for non-empty input and overflow filling remaining slots after the per-source cap of 3.
- `normalize_soft_labels` fixtures use finite `f32` scores representable in JSON; non-finite scores are not representable in fixtures. Truncation applies before empty-name filtering, matching Rust.
- Agent view excerpt preserves Rust's summary byte-length comparison against the character cap, including Unicode summaries whose byte length reaches the cap before their character count does.
- Secret redaction matches Rust first-occurrence semantics: only the first `Bearer ` token and the first occurrence of each prefix are redacted; accepted token characters are ASCII alphanumeric, `_`, and `-`, with Unicode whitespace for Bearer token termination.
- Deployment environment parsing uses ASCII lowercase to match Rust `to_ascii_lowercase`; non-ASCII inputs are rejected with the lowered input in the error message.
- `vector_cosine` is adapted from BloodDB MIT code under `THIRD-PARTY-NOTICES.md`. Fixtures use small exact values to compare the SIMD/f32 kernel with scalar f64 Python and Rust oracles within tolerance; arbitrary large/overflowing float vectors are not exhaustively tested. Empty, mismatched, zero-norm, and non-finite inputs are rejected by the JSON op.
- The gate path now connects to a real Rust SQLite store through `evaluate_gate_via_store` and is covered by integration tests. Merge/ranking/atomization interfaces still take JSON value objects matching host fields and are not wired into pipeline/store paths.
- The `ping` op is a small CLI sanity check, not a product API.
- Sidecar boundary hardening bounds each invocation to a 5-second timeout by default, configurable from 1 to 60000 ms via `KURULTAI_BLOOD_CORE_TIMEOUT_MS` (unset or empty keeps the default; invalid values return an error so callers fall back to Rust), 1 MiB stdout, 64 KiB stderr, a cleared environment with fixed `PATH`, absolute-executable binary validation, and Unix process-group cleanup. It does not sandbox the sidecar's filesystem or network access; non-Unix targets only kill/reap the direct child and are untested on this branch.
