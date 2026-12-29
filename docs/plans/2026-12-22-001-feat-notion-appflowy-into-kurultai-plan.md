---
title: "feat: Notion/AppFlowy features into kurultai, deprecate both silos"
date: 2026-12-22
type: feat
status: draft
origin: workspace/notion-exit/inventory.md + kurultai-feature-audit.md
---

# feat: Notion/AppFlowy features into kurultai

## Problem frame

Luke's knowledge lives in three places: Notion (263 items found, declared deprecated mirror 2026-07-11), AppFlowy on cluster1:8088 (sole write target for Session Log / Decisions / Projects / Rules since cutover), and kurultai (agent brain, atoms + hybrid search + MCP, no typed databases). Goal: kurultai becomes the one brain with the Notion/AppFlowy features his actual content needs. Notion and AppFlowy both deprecated after verified import. No new silo.

## Requirements trace

- R1 Travel places list (Trip Tracker, 13 rows) lives in kurultai as a typed, queryable collection.
- R2 All live Notion/AppFlowy structured data imported without resurrecting stale mirror rows. AppFlowy is source of truth where it overlaps Notion.
- R3 Notes/knowledge (98 items) import as atoms with tags, searchable with citations.
- R4 Sensitive sets (Private Context, People, Command Context, Financial Snapshot) import to private visibility scope only.
- R5 Agents read/write collections over MCP and HTTP with per-agent attribution.
- R6 Human browsing: table, board, calendar views in Brain UI.
- R7 Full export archive in git before any deletion. Deletion is Luke's explicit step, last.

## Key technical decisions

- KTD1 Rows are atoms. A collection is a schema (typed properties) plus atoms carrying schema-validated properties in metadata. Reuses FTS/vector search, trust lanes, visibility, supersede. No parallel row store.
- KTD2 Property types v1: text, number, select, multi_select, date, url, checkbox, relation. No formulas/rollups v1 (only consumer was To-Do, superseded).
- KTD3 Relation fields backed by ontology typed links, not a new join table.
- KTD4 Views generalize existing Brain UI: DbView becomes editable table, hey-kanban becomes board grouped by select/status, calendar is new on a date property. Gallery/timeline deferred.
- KTD5 Importer is one-shot and idempotent by source_id (notion page id / appflowy id), Markdown+CSV export in, atoms out, quarantine on tag/schema failure per existing tag gate.
- KTD6 Skip block editor, slash commands, templates, forms, synced blocks, comments-on-pages until a real list demands them. Markdown atoms + Brain UI inspector cover editing v1.
- KTD7 AppFlowy import path decided after diffing AppFlowy vs Notion mirrors (U2). Whichever is fresher per database wins; conflicts listed, never silently merged.

## Implementation units

### U1 Typed collections core (kurultai repo)
Schema definition + validation, collection CRUD, row CRUD as atoms, HTTP routes, MCP tools (collection_list, collection_query, row_upsert). Tests: schema validation, property type coercion, visibility scope enforcement, idempotent upsert by source_id.
Dependencies: none. This unblocks everything.

### U2 Source-of-truth diff (no code)
Export Notion workspace (Markdown & CSV, include subpages, attachments). Export AppFlowy workspace from cluster1. Diff overlapping databases (Session Log 90, Decisions 41, Projects ~28, Rules) row by row; produce winner list per database. Census check: export count vs 263 discovered.
Dependencies: Luke export click in Notion settings; cluster1 AppFlowy access.

### U3 Notion/AppFlowy importer
Parse export, map databases to collection schemas from inventory, pages to atoms with tags, attachments to atom files, sensitive sets to private scope. Dry-run report first: counts per class (128 structured / 98 notes / 16 archive / 21 superseded-skip), conflicts, quarantines. Import only after Luke approves dry run.
Dependencies: U1, U2.

### U4 Brain UI views
Editable table (from DbView), board grouped by status (from hey-kanban), calendar on date field. Collection picker. Trip Tracker as acceptance demo: board by Status, calendar by Arrival, table sorted by Flight Cost.
Dependencies: U1. Can parallel U3.

### U5 Relation fields + People/Projects linking
Relation property type on ontology links. Backfill People/Projects/Decisions relations where export carries them.
Dependencies: U1, U3.

### U6 Cutover and deprecate
Verify counts and spot-check search citations. Archive exports in git. Luke deletes Notion workspace and stops AppFlowy writes; AppFlowy container parked, then removed after a quiet period. Update AI Brain contributing rules to point at kurultai.
Dependencies: U3, U4, Luke explicit go.

## Risks

- Stale mirror resurrection (mitigated U2 winner list).
- Census is a floor; export is the census (U2 gate before deletion).
- Row page bodies missing from API queries; export carries them (U3 uses export, not API).
- Sensitive data scope leak; private scope default for flagged sets, test in U1/U3.
- Auth: Patrick's kurultai agent key currently 401s. Mint via kurultai login --base-url https://api-knowledge.shippedit.dev --codename patrick. Import can run locally without it; agent writes need it.

## Out of scope

Block editor, templates, forms, formulas, rollups, gallery/timeline views, public page sharing, real-time collaboration. Revisit only on demand from a real list.

## Open questions for Luke

1. AppFlowy: Luke leaned deprecate Dec 22 ("doubt i would use it"). Plan assumes deprecate after U2 export diff; confirm at U6.
2. Tasks (My Tasks, To-Do): drop as superseded, or import as a collection anyway?
3. Warsaw row: mark Completed or drop? Trip happened Jun 2026.
