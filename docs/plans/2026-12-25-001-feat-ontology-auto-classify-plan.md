---
title: Ontology auto-classification at index time - Plan
type: feat
date: 2026-12-25
artifact_contract: ce-unified-plan/v1
artifact_readiness: implementation-ready
product_contract_source: ce-plan-bootstrap
execution: code
---

# Ontology auto-classification at index time - Plan

## Goal Capsule

- **Objective:** an owner sees indexed documents suggested for the class tree under readable names, approves them from the queue, and can follow an instance's relations to its source.
- **Means:** a heuristic classifier in the index pipeline that submits agent-lane proposals (KTD1, KTD2).
- **Authority:** Requirements win on behavior. KTDs win on mechanism.
- **Execution profile:** one PR, PR3 of the 4-PR UI sequence. Rust plus `website/`, embedded `ui/` rebuilt.
- **Stop conditions:** stop if classification needs a human-lane write of a class link, or weakens agent containment.
- **Tail ownership:** the orchestrator merges. #609 (schema v24) merges first.

## Product Contract

### Summary

Indexing classifies documents and queues proposals. Code files stop producing Person entities. Instances are one per document with readable names. The Ontology view shows an instance's relations.

### Problem Frame

The class tree is filled only by manual proposals. The edge extractor scans code for `@name`, so decorators and annotations become Person instances. It also names instances after chunk titles such as `x.md#c2`.

### Requirements

- R1. Indexing submits class proposals for documents without an LLM. No class link is written without a human decision.
- R2. Re-indexing creates no second proposal for a document, including after rejection or a content change.
- R3. Proposals per index run are capped, and the pending classifier backlog is capped. Both are configurable.
- R4. The proposal blocklist and `class_id` rules apply. Quarantined documents are not classified.
- R5. An LLM picker is used only when configured on. It is off by default. A failed or unknown answer falls back to the heuristic. Private-tier documents are never sent.
- R6. Code files produce no `@mention` or `[[wiki]]` entity, and are never classified `class:person`. Re-indexing removes Person stubs that earlier extraction created from code.
- R7. Each document has one instance, named from front-matter title, then H1, then filename.
- R8. The Ontology view shows an instance's relations, lets the user open a related instance, and opens its source in Inspect.
- R9. Classification does not noticeably slow indexing of about 17,000 atoms. The overhead is measured.

### Scope Boundaries

Out: Settings page (#609), fonts and design system, brain canvas. Postgres hub stores skip classification.

## Planning Contract

### Key Technical Decisions

- KTD1. **Only `submit_proposal` (agent lane) is used.** Proposer is `auto-classify`. A document with no instance yet gets `new_entity` with `class_id`. A document whose instance already exists from edge extraction gets `new_link` `instance_of`. The classifier checks the blocklist itself before `new_link`, because that kind does not. Governs R1, R4.
- KTD2. **Document identity is stable across edits.** Key is `(source, rel_path metadata or source_id without chunk suffix)`. Instance id is `ent:doc-<16 hex of sha256(source, key)>`, with `atom_id` pointing at the first chunk. Edge extraction uses the same id. Governs R2, R7.
- KTD3. **Marker table `ontology_classified` in migration v25.** v24 belongs to #609. A row with outcome `proposed` is final. A row with any other outcome is re-evaluated only when the document content hash changes. Rows survive `delete_source`. A document skipped by a cap gets no row. Store methods default to `Err`, so a store without them skips classification. Governs R2, R3.
- KTD4. **Two caps.** `[ontology] max_proposals_per_run` (default 50) covers one `index_all` or one direct `index_connector`. `max_pending` (default 200) stops submission while that many classifier proposals wait. Without the second cap, repeated runs would flood the queue. Governs R3.
- KTD5. **More informative classes go first.** Candidates are ordered person, decision, system, custom, note, code, so a capped run does not fill with code files. Governs R3.
- KTD6. **Code is decided by file extension**, not by the connector `code` tag, which the repo connector also puts on Markdown. In prose, fenced and inline code is removed before reference scanning. An `@name` followed by `/`, `(`, `.` plus a letter, or that is a known annotation or doc tag, is not a person. Governs R6.
- KTD7. **Connectors record `doc_title` and `doc_type` metadata from the whole file**, because the repo connector's word chunking loses line breaks. Atom ids hash content, so they do not change. Governs R7.
- KTD8. **Upgrade cleanup happens at re-index.** A legacy `ent:<atom_id>` entity marked `auto: extract` and carrying only extractor links is deleted and recreated under the document id. For code files, orphaned extractor Person stubs are deleted. Entities with any human or approved link are kept. Governs R6, R7.
- KTD9. **Relations read API** `GET /api/ontology/relations?id=` filters through `ScopedView`, like the class instance list. Governs R8.

- KTD10. **Identity upkeep runs for every indexed document, outside the caps.** A full sync nulls `atom_id` through the foreign key, so each run repoints it. A scoped view hides a document instance that has no live atom. Markers hold the current atom id, so approving after an edit still resolves. The blocklist is also checked against the path, its parts, and `ent:<atom_id>`. Documents with any quarantined chunk are skipped. Candidates from all sources are classified in one pass. Governs R2, R4, R7.

### Assumptions

- A JSON record is identified by its `id` field. Records without one are not classified, because a position is not an identity.
- The relations endpoint returns at most 200 links and refuses team-scoped hub keys.

- `dayflow` and `pond` records are activity logs, not documents, and are not classified.
- Auto-classification defaults on for the heuristic, because the owner asked for it at index time.
- Class rules: code extension to `class:code`; front-matter `type` or `class` matching an existing class wins; `people/` or `contacts/` paths to person; `decisions/`, `adr/`, or ADR titles to decision; `runbooks/`, `architecture/`, `systems/`, `services/` to system; other prose to note.
- Incremental polls only carry changed files. Documents skipped by a cap are picked up by the nightly full sync.
- An approved instance keeps its approved name. Only a dangling `atom_id` is repointed on re-index.
- Proposal reason carries the readable title, so `new_link` proposals are readable in the queue.

## Implementation Units

### U1. Person-on-code fix, document identity, and titles
- **Goal:** R6, R7 (KTD2, KTD6, KTD7, KTD8).
- **Files:** `src/ontology/document.rs` (new), `src/ontology/extract.rs`, `src/ontology/mod.rs`, `src/ingest/dump.rs`, `src/connectors/github.rs`.
- **Approach:** one module for document key, instance id, code detection, and title. Extraction uses it.
- **Test scenarios:** Java `@Override`, Python `@pytest.fixture`, TS `@Component(` and `@types/node`, CSS `@media`, and a shell `[[ -f x ]]` in code files create nothing; `@alice` in prose still creates a Person; fenced code in Markdown creates nothing; multi-chunk file yields one instance with a readable title; legacy code Person stub is removed on re-index; a human-linked entity is kept.
- **Verification:** unit and pipeline tests pass.

### U2. Marker store and config
- **Goal:** R2, R3 persistence (KTD3, KTD4).
- **Files:** `src/store/migrations.rs`, `src/store/mod.rs`, `src/config/file.rs`, `src/config/loader.rs`, `src/types.rs`, `config.example.toml`.
- **Test scenarios:** v25 applies on a fresh and an existing store; defaults load without the section; values override.
- **Verification:** migration and config tests pass.

### U3. Classifier and pipeline wiring
- **Goal:** R1-R5, R9 (KTD1, KTD4, KTD5).
- **Files:** `src/ontology/classify.rs` (new), `src/pipeline/mod.rs`, `src/app/context.rs`, `tests/ontology_auto_classify.rs` (new), `examples` or an ignored test for the overhead measurement.
- **Test scenarios:** pending proposals only and no class link before approval; second run adds none; rejected stays rejected after a content change; cap and backlog cap hold; blocklisted title or id is skipped on both kinds; quarantined atoms skipped; approval yields a classed instance with a readable name; fake LLM picker used when on, ignored for invalid class and private tier; agent bearer cannot decide a classifier proposal.
- **Verification:** tests pass; overhead measured on a 17k-atom synthetic corpus.

### U4. Relations API and UI
- **Goal:** R8 (KTD9).
- **Files:** `src/http/mod.rs`, `website/src/api.ts`, `website/src/types.ts`, `website/src/ontologyUi.ts` and test, `website/src/next/App.tsx`, `website/src/next/gen/worksurface/worksurface.tsx` and CSS.
- **Test scenarios:** endpoint returns both directions with the other entity; unknown id is empty or 404; hidden atoms are filtered; client helper groups relations.
- **Verification:** `npm test` and `tsc`.

### U5. Bundle and indexes
- **Files:** `ui/`, touched `INDEX.md` files, `CHANGELOG.md`.
- **Verification:** `python3 scripts/audit-agent-index.py`; second UI build has no diff.

## Verification Contract

`cargo fmt --check`; `cargo clippy --all-targets -- -D warnings` with default and `--features postgres`; `cargo test`; `python3 scripts/audit-agent-index.py`; `cd website && npm test` and `tsc`; `mise x node@22 -- bash scripts/build-ui.sh`.

## Definition of Done

R1-R9 met with tests, gates green, overhead reported, no dead-end code, PR open and unmerged.
