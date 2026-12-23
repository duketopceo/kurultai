---
index: kurultai/v1
folder: src/http/oauth
parent: src/http/INDEX.md
updated: 2026-12-22
version: 1
---

# `src/http/oauth`

**Does:** OAuth 2.1 authorization server for the MCP endpoint
**Up:** [`src/http/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../docs/agent-index.md)

## Children

_None._

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`mod.rs`](mod.rs) | OAuth config resolution (`KURULTAI_OAUTH_ISSUER` / `KURULTAI_PUBLIC_URL` / local mode), shared helpers, route assembly | `src/error` · `src/hashutil` | `src/http/mod.rs` · `src/http/mcp.rs` · `src/main.rs` | 2026-12-22 | 1 | 2026-12-22 indexed |
| [`authorize.rs`](authorize.rs) | `GET`/`POST /oauth/authorize` consent page; one agent seat per approver and client | `src/http/approver.rs` · `src/http/agents.rs` · `src/store/oauth.rs` | `src/http/oauth/mod.rs` | 2026-12-22 | 1 | 2026-12-22 indexed |
| [`cimd.rs`](cimd.rs) | Client resolution and guarded Client ID Metadata Document fetch | `src/http/oauth/clients.rs` · `src/store` | `src/http/oauth/authorize.rs` | 2026-12-22 | 1 | 2026-12-22 indexed |
| [`clients.rs`](clients.rs) | Redirect URI rules and `POST /oauth/register` (dynamic client registration, rate limit, cap eviction) | `src/store` | `src/http/oauth/cimd.rs` · `src/http/oauth/authorize.rs` | 2026-12-22 | 1 | 2026-12-22 indexed |
| [`metadata.rs`](metadata.rs) | RFC 9728 and RFC 8414 discovery documents | `src/http/oauth/mod.rs` | `src/http/oauth/mod.rs` | 2026-12-22 | 1 | 2026-12-22 indexed |
| [`token.rs`](token.rs) | `POST /oauth/token`: code exchange and rotating refresh with HMAC-derived successors | `src/hashutil` · `src/store/oauth.rs` | `src/http/oauth/mod.rs` | 2026-12-22 | 1 | 2026-12-22 indexed |

## Recent

- 2026-12-22 — indexed this folder: MCP OAuth server
