# Structured source contract

Connectors can return **atoms plus typed objects and edges**. This keeps schema and
catalog sources structured instead of flattening every table into prose atoms.

## Contract

`Connector` exposes one structured entry point alongside the existing methods:

- `structured_sync(full, cursor)` → `StructuredSync { batch, manifest, cursor }`

`full = true` is a full scan; `full = false` is an incremental poll driven by
`cursor`. The result carries the optional manifest and next cursor. Defaults
delegate to the existing scan/poll methods, so existing connectors return
atoms-only batches and keep their current manifest and cursor behavior.

`StructuredBatch` contains:

| Field | Type | Meaning |
|-------|------|---------|
| `atoms` | `Vec<KnowledgeAtom>` | Optional prose documents. Empty for a structured-only source. |
| `objects` | `Vec<StructuredObject>` | Typed things with stable identity: `id`, `kind`, `name`, `attributes`. |
| `edges` | `Vec<StructuredEdge>` | Typed relationships: `from_id`, `to_id`, `rel`, `confidence` (default `1.0`). |

The default `structured_sync` wraps `scan` for full syncs and
`poll_with_cursor` for incremental polls. Existing `markdown`, `json`, `github`,
`inbox`, `pond`, and `dayflow` connectors therefore keep returning atoms only,
with no behavior change.

## When to emit atoms vs objects

| Emit | Use for | Examples |
|------|---------|----------|
| **Atom** | Prose that should be chunked, quality-gated, embedded, and returned as a search hit | Notes, docs, messages, issue descriptions, table comments |
| **Object** | A thing with stable identity and structured fields | Table, column, dataset, service, dashboard, issue, pull request |
| **Edge** | A typed relationship between objects | `orders references users`; `service triggers job`; `column is_a` |

Use both when a structured thing also has a human-readable description worth
searching. Do not emit one prose atom per table row just to make a schema searchable.
Keep identifiers in `id`, classification in `kind`, display text in `name`, and
structured fields in `attributes` (a JSON object).

## Validation and storage

The pipeline validates structured data before writing anything from the batch:

- Object `id`, `kind`, and `name` are non-empty; `attributes` is a JSON object.
- Object IDs are unique within the batch.
- Edge endpoints and `rel` are non-empty; confidence is finite and between `0` and `1`.
- `rel` is a known ontology link type: `is_a`, `instance_of`, `associates_with`,
  `triggered_by`, `contradicts`, or `references`.
- Duplicate `(from_id, to_id, rel)` edges are rejected.
- Edge endpoints must be in the batch or already stored for the same source namespace.

Objects are stored as ontology entities with id `object:{source}:{object.id}`. Edges
become approved ontology links with id `link:{from_id}:{rel}:{to_id}` and actor
`source:{source}`. Indexing uses upserts, so repeated structured polls are idempotent.
The current contract does not prune objects or edges omitted from a later scan; the
catalog adapter reports `Listing::Partial`.

Structured objects and edges require an ontology-capable store. SQLite supports them;
the Postgres hub store currently rejects structured batches with an explicit error
rather than dropping the data.

## Reference adapter: JSON catalog

The catalog adapter reads one JSON file. Configure it with `kind = "catalog"` (or the
alias `kind = "structured"`) and either `path` or `root_path`:

```toml
[sources.warehouse]
kind = "catalog"
enabled = true
path = "/path/to/catalog.json"
```

```json
{
  "objects": [
    {
      "id": "public.users",
      "kind": "table",
      "name": "users",
      "attributes": {"schema": "public", "columns": ["id", "email"]}
    },
    {
      "id": "public.orders",
      "kind": "table",
      "name": "orders",
      "attributes": {"schema": "public"}
    }
  ],
  "edges": [
    {"from_id": "public.orders", "to_id": "public.users", "rel": "references", "confidence": 0.9}
  ]
}
```

Each catalog read is capped at 16 MiB. `objects` and `edges` default to empty arrays.
A catalog can be structured-only (`atoms` is omitted from the JSON and stays empty), or
a custom connector can return atoms and structured fields together.

## Tests

`tests/structured_source.rs` covers registry wiring, structured-only indexing, updates
on incremental polls, atoms plus objects in one batch, validation failures before
writes, and default atoms-only behavior for existing connectors.
