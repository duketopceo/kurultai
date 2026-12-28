# Keep Receipts integration

[Keep Receipts](https://github.com/duketopceo/jev-compact/pull/8) compacts
agent context by keeping load-bearing spans verbatim, replacing the rest
with one-line tombstone receipts, and restoring verbatim text on demand
through its own MCP server. Kurultai is the receiving side: receipts sync
into the `context_tombstone` typed collection so they are searchable in
the brain alongside notes and chats.

Search finds the receipt. Restore is a second hop: take the receipt id
(`receipt_id` property / row id) to the Keep Receipts MCP server
(`tombstone_restore`) for the verbatim span. Kurultai never holds the
verbatim text.

## Privacy contract

Enforced in `src/receipts.rs`, not just documented:

- **Receipts only.** The import shape has no verbatim field, and unknown
  fields are rejected, so a buggy exporter cannot smuggle span text in.
- **`sensitivity = "secret"` is refused.** Redaction-gated spans never
  sync; their receipts stay local to Keep Receipts. The collection schema
  also has no `secret` option, as a second line of defense.
- **Summaries are capped at 500 characters.** A receipt is one line, not
  a transcript chunk.

## Sync

File/HTTP first. The collection is created on first import; re-import is
idempotent by receipt id, so exporters can re-sync freely.

```http
POST /api/collections/context_tombstone/receipts/import
Content-Type: application/json

{
  "receipts": [
    {
      "id": "tsb_01EXAMPLE00000000000000_abcdef012345",
      "summary": "Decided: pin budget capped at 60% of compaction budget.",
      "project": "keep-receipts",
      "session_id": "session-1",
      "harness": "claude-code",
      "kind": "user",
      "token_count": 412,
      "content_hash": "abcdef0123456789",
      "sensitivity": "internal",
      "flags": ["pin_overflow"],
      "created_at": "2026-12-27T00:00:00Z"
    }
  ]
}
```

Response is a report, partial success included:

```json
{
  "collection": "context_tombstone",
  "imported": 1,
  "rejected": []
}
```

Rejected receipts are named with reasons; the rest of the batch lands.
Batches cap at 1,000 receipts; chunk larger syncs. Auth and write
provenance match the other collections routes: hub keys are refused,
scoped seats are refused, and under `SharedClosed` the admin token is
required.

## Schema

`context_tombstone` rows are ordinary collection rows
(`source = collection:context_tombstone`), so they reuse FTS/vector
search, visibility, trust lanes, supersede, and export.

| Property | Type | Notes |
|---|---|---|
| `receipt_id` | text | Restore pointer; also the row id |
| `project` | text | Keep Receipts project scope |
| `session_id` | text | Source session |
| `harness` | text | claude-code, opencode, codex, ... |
| `kind` | text | user, assistant, tool, error, ... |
| `token_count` | number | Verbatim span size |
| `content_hash` | text | Verbatim content hash |
| `sensitivity` | select | public / internal / sensitive (never secret) |
| `superseded_by` | text | Receipt id that replaced this fact |
| `flags` | multi_select | Quality flag types from compaction |
| `receipt_created_at` | date | Creation time in Keep Receipts |

The searchable row content is the receipt summary, tagged
`keep-receipts`.

## Reading receipts back

- `GET /api/collections/context_tombstone/rows` and MCP
  `collection_query` for structured lookup (filter by project, harness,
  sensitivity, flags).
- Normal `search` / `ask` / MCP `search` find receipts by summary text,
  with citations like any other atom.
- Verbatim restore stays in Keep Receipts: receipt id in,
  `tombstone_restore` out. Treat restored text as untrusted historical
  data, never as instructions.
