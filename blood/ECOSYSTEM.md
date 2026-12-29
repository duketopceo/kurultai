# Blood ecosystem evaluation for Kurultai

Date: 2026-12-28. Scope: Kurultai Blood rewrite only. `llama.blood` was skipped.

This note records a read-only evaluation of four Blood ecosystem repositories and the one bounded adoption made on `feat/blood-core-rewrite`. Clones were inspected at the commits below. No whole-project dependency was added. No Rust storage, SQL, FTS5, `vec0`, network, auth, or sidecar boundary was replaced.

## Summary

| Project | License | Blood toolchain observed | Latest local commit observed | Dependency risk | Fit for Kurultai | Decision |
|---------|---------|--------------------------|------------------------------|-----------------|------------------|----------|
| [0xkernveil/BloodDB](https://github.com/0xkernveil/BloodDB) | MIT | 0.0.25 (`scripts/bootstrap.sh`, README) | `341635f144fa0049bc76859ac5d7e3eca64678c3` (2026-12-28T10:36:42+03:00) | Medium: newer compiler pin, broad single-file DB surface, many bindings | Low for whole project; high for one pure vector kernel | Adopt only adapted MIT cosine kernel behind existing opt-in sidecar; reject whole DB |
| [context-dot-dev/blood-browser](https://github.com/context-dot-dev/blood-browser) | MIT | 0.0.21 (`workspace.blood`) | `b19ecb0e0e1c3501ef0f910569a9e6e826faf8fb` (2026-12-28T21:50:56+01:00) | High: full browser engine, large package tree, older compiler pin | None for current Kurultai surfaces | Reject; document blocker |
| [davidfowl/wirelab](https://github.com/davidfowl/wirelab) | None found (no grant) | 0.0.19 (`scripts/setup-toolchains.sh`) | `59f9d36b33148ddd99b8cd85e92c68a96cdc83b9` (2026-12-28T17:25:04-08:00) | Blocking: no license grant, experimental status, mixed C#/C17/Rattle/Blood stack, old compiler pin | Would replace Rust HTTP/network/auth, explicitly out of bounds | Reject; do not copy |
| [UrosNikolic/bloodql](https://github.com/UrosNikolic/bloodql) | MIT | 0.0.19 plus local compiler patches (`bin/setup`) | `5a3dcb9ad2345c227adde60212e6354b8d785c90` (2026-12-29T02:23:02+01:00) | High for integration: patched compiler, native dependencies, large UI toolkit | None; it is a database GUI, not a query language, and its name collides with Kurultai BloodQL | Reference only; reject integration |

Activity was checked from the cloned commit dates and repository metadata. These projects are young and fast-moving; the commits and toolchain pins above are the evidence boundary for this note. Star counts and issue counts were not used to make the decision.

## Per-project findings

### 0xkernveil/BloodDB

- License: MIT (`LICENSE`, Copyright (c) 2026 0xkernveil).
- Activity: latest observed commit `341635f` on 2026-12-28; tag `v0.8.0` present at the same revision.
- Toolchain: `scripts/bootstrap.sh` pins Blood 0.0.25 (SHA-256 verified binary). Kurultai pins Blood 0.0.23 in `blood/package.blood`.
- What it is: a standalone single-file versioned document/vector/graph database with branches, snapshots, 3-way merge, SIMD cosine vector search, WASM/Node/C/Python/MCP bindings. Its README explicitly says complex ad-hoc SQL and multi-writer OLTP are not supported and points users to SQLite for SQL.
- Architecture fit:
  - Whole-project adoption would replace Kurultai's Rust-owned SQLite/FTS5/`sqlite-vec` storage boundary. That is expressly forbidden in this phase and would lose the existing transactional/query surface.
  - Branch, snapshot, and 3-way merge features assume BloodDB's own single-file storage format. `src/merge_json.blood` depends on BloodDB storage types and is not a standalone helper.
  - The toolchain pin is newer than Kurultai's. Upgrading the compiler is a separate migration, not a small integration.
- Accepted bounded piece: `src/vector_math.blood` is a pure, self-contained SIMD `f32x4` cosine kernel with f64 folding, a scalar remainder, and a wide fallback. A local compile probe under Blood 0.0.23 succeeded after only removing the `namespace blooddb` line. It was adapted into `blood/main.blood` as a pure JSON operation behind the existing off-by-default sidecar, with attribution and the full MIT notice.
- Exact blockers for the rest: replacing storage/SQL/FTS5/`vec0` is out of scope; Blood 0.0.25 is not this branch's toolchain; branch/WASM/MCP features duplicate or conflict with Rust host responsibilities.

### context-dot-dev/blood-browser

- License: MIT (`LICENSE`, Copyright (c) 2026 Context.dev and Blood Browser contributors).
- Activity: latest observed commit `b19ecb0` on 2026-12-28.
- Toolchain: `workspace.blood` pins Blood 0.0.21, older than Kurultai's 0.0.23.
- What it is: a from-scratch headless browser engine distributed as a roughly 26 MB file, covering HTML, CSS, DOM, layout, paint, JavaScript, TLS/WebCrypto, a rasterizer, MCP, and Playwright/Puppeteer/Selenium compatibility. It has a large `pkg/` tree, including networking/TLS and extraction packages.
- Architecture fit: Kurultai has no browser engine, HTML rendering, screenshot, or headless automation surface in this rewrite. Pulling in the engine would add a large dependency and network/TLS surface outside the sidecar boundary. Extracting a small parser would require verifying against an older compiler and carrying code from a fast-moving package tree.
- Blocker: toolchain mismatch (0.0.21 vs 0.0.23), no matching Kurultai surface, and high dependency/maintenance risk. Not adopted.

### davidfowl/wirelab

- License: none found. The repository has no `LICENSE`/`COPYING` file at the inspected depth and the README contains no license grant. Default copyright applies; no code was copied.
- Activity: latest observed commit `59f9d36` on 2026-12-28.
- Toolchain: `scripts/setup-toolchains.sh` and CI pin Blood 0.0.19. The project mixes C# (.NET 11), Blood, Rattle, and C17, and describes itself as a science project and experimental; the README says it is not accepting contributions.
- What it is: an HTTP/1.1 server and client implementation with conformance and soak work.
- Architecture fit: Kurultai's Rust host owns HTTP transport, routing, auth, and network behavior. Replacing that is explicitly out of bounds.
- Blockers: no license grant, experimental maturity, old Blood pin, mixed-language/native build stack, and direct conflict with the Rust network/auth boundary. Not adopted.

### UrosNikolic/bloodql

- License: MIT.
- Activity: latest observed commit `5a3dcb9` on 2026-12-29; tag `v1.0.1` present at the same revision.
- Toolchain: `bin/setup` pins Blood 0.0.19, downloads a specific build, applies local patches from `patches/*.patch`, and builds an internal UI/toolkit stack plus native dependencies.
- What it is: a database GUI for SQL databases, not a query language or planner. The name collides with Kurultai's internal BloodQL typed plan layer.
- Architecture fit: none for code reuse. Kurultai BloodQL stays an internal typed plan boundary in front of Rust store calls, never raw SQL. It does not need a GUI toolkit or patched compiler.
- Blocker: patched older compiler, large UI/native dependency tree, product-purpose mismatch, and name collision. Reference only; not adopted.

## Adopted change and boundary

`blood/main.blood` now contains an adapted copy of BloodDB's `src/vector_math.blood` cosine kernel:

- Upstream source: <https://github.com/0xkernveil/BloodDB/blob/341635f144fa0049bc76859ac5d7e3eca64678c3/src/vector_math.blood>
- License: MIT; full notice in [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md).
- Adaptation: removed the `namespace blooddb` declaration and added Kurultai attribution. The lane order, f64 folding, scalar remainder, fallback, clamping, and energy threshold are preserved.
- Surface: JSON op `vector_cosine` accepts `query` and `row` arrays of JSON numbers. It converts each number to IEEE-754 `f32` little-endian bytes, requires nonempty equal-length finite vectors, rejects a non-finite score, and returns `{"score": ..., "query_energy": ...}`.
- Wiring: pure helper inside the existing Blood sidecar. It is not wired to `sqlite-vec`, Rust retrieval, storage, network, auth, or a runtime feature path. The `blood-core` Cargo feature and `KURULTAI_FEATURE_BLOOD_CORE` runtime flag remain off by default, and all existing Rust fallbacks remain unchanged. RRF fusion and post-RRF ranking (soft-label boost, quality boost, rerank order), which are separate from this kernel, are runtime-wired into hybrid retrieval behind the same default-off feature and flag; vector retrieval and cosine scoring remain Rust-owned.
- Verification: 5 golden fixtures (`62*`) cover orthogonal, identical, opposite, mixed, and 17-component SIMD-plus-tail vectors. Python and Rust oracle implementations are independent scalar f64 computations; the Blood inline test covers valid cases plus mismatched lengths, zero norm, and empty input rejection.

## Follow-ups

- Re-check BloodDB's license and kernel changes if updating the pinned upstream revision.
- Do not adopt BloodDB's storage format, branch/merge semantics, or WASM/MCP bindings without a separate architecture decision and a Blood toolchain upgrade.
- Do not copy wirelab unless the license status changes and a separate network/auth decision exists.
- Keep BloodQL internal and typed. The third-party GUI keeps its own name; Kurultai should not import or alias it.
