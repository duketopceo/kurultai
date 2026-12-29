---
index: kurultai/v1
folder: blood/fixtures
updated: 2026-12-29
version: 13
---

# `blood/fixtures/`

**Does:** Golden JSON fixtures for Blood-vs-Python-reference parity: 207 input/expected pairs plus one malformed-input case (208 parity fixtures total). Each `*.input.json` has a matching `*.expected.json`; `99-malformed.input.txt` expects a nonzero exit with empty stdout. The `28*` fixtures cover markdown atomization, including document metadata and title selection; the `29*` fixtures cover plain atomization; the `56*` fixtures cover JSON/NDJSON record atomization; the `57*` fixtures cover extractive synthesis, `Answer.synthesizer`, citation metadata including `Citation.atom_id`, graph chain, and `who_knows` helpers; the `58*`–`60*` fixtures cover markdown context coordinates, excerpts, and budgeted merging; the `61*` fixtures cover MCP source diversification; the `62*` fixtures cover the adapted BloodDB vector cosine kernel; the `63*` fixtures cover soft-label normalization; the `64*` fixtures cover agent atom view excerpt derivation; the `65*` fixtures cover deployment environment profile parsing and defaults; the `66*` fixtures cover secret redaction; the `67*` fixtures cover config validation; the `68*` fixtures cover MCP agent-target parsing and errors; the `69*` fixtures cover the init walkthrough renderer.

**Up:** [`../INDEX.md`](../INDEX.md)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| `01-fts-sanitize.expected.json` | parity fixture | — | — | 2026-12-28 | 2 | cover Unicode whitespace separators |
| `01-fts-sanitize.input.json` | parity fixture | — | — | 2026-12-28 | 2 | cover Unicode whitespace separators |
| `02-gate-untagged.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `02-gate-untagged.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `03-gate-duplicate.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `03-gate-duplicate.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `04-gate-too-short.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `04-gate-too-short.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `05-gate-boilerplate.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `05-gate-boilerplate.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `06-gate-low-diversity.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `06-gate-low-diversity.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `07-gate-trusted.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `07-gate-trusted.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `08-normalize-body.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `08-normalize-body.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `09-jaccard.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `09-jaccard.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `10-jaccard-empty.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `10-jaccard-empty.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `11-merge-conflict-case.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `11-merge-conflict-case.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `12-merge-conflict-resolution.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `12-merge-conflict-resolution.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `13-bodies-similar-normalized.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `13-bodies-similar-normalized.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `14-bodies-similar-hash.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `14-bodies-similar-hash.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `15-survivor-trust.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `15-survivor-trust.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `15b-survivor-time.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `15b-survivor-time.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `15c-survivor-id.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `15c-survivor-id.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `16-merge-additive.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `16-merge-additive.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `17-candidate-limit.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `17-candidate-limit.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `17b-candidate-limit-min.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `17b-candidate-limit-min.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `17c-candidate-limit-max.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `17c-candidate-limit-max.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `17d-candidate-limit-overflow.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `17d-candidate-limit-overflow.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `18-rrf.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `18-rrf.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `18b-rrf-duplicate-tie.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `18b-rrf-duplicate-tie.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `20-soft-label-boost.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `20-soft-label-boost.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `21-quality-boost.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `21-quality-boost.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `22-rerank-order.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `22-rerank-order.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `23-quality-score.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `23-quality-score.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `23b-quality-score-empty.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `23b-quality-score-empty.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `23c-quality-score-punct.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `23c-quality-score-punct.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `23d-quality-score-long.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `23d-quality-score-long.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `24-frontmatter.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `24-frontmatter.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `24a-frontmatter-double-bom.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `24a-frontmatter-double-bom.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `24b-frontmatter-unclosed.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `24b-frontmatter-unclosed.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `24c-frontmatter-empty-body.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `24c-frontmatter-empty-body.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `25-parse-tags.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `25-parse-tags.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `25b-parse-tags-none.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `25b-parse-tags-none.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `26-hashtag-tags.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `26-hashtag-tags.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `27-chunk-markdown.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `27-chunk-markdown.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `27b-chunk-markdown-split.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `27b-chunk-markdown-split.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `28-atomize-markdown.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | document metadata and title selection |
| `28-atomize-markdown.input.json` | parity fixture | — | — | 2026-12-29 | 2 | document metadata and title selection |
| `28b-atomize-markdown-fallback.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | document metadata and title selection |
| `28b-atomize-markdown-fallback.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `28c-atomize-markdown-empty.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `28c-atomize-markdown-empty.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `28d-atomize-markdown-code-path.expected.json` | parity fixture | — | — | 2026-12-29 | 1 | document metadata and title selection |
| `28d-atomize-markdown-code-path.input.json` | parity fixture | — | — | 2026-12-29 | 1 | document metadata and title selection |
| `28e-atomize-markdown-h1-title.expected.json` | parity fixture | — | — | 2026-12-29 | 1 | document metadata and title selection |
| `28e-atomize-markdown-h1-title.input.json` | parity fixture | — | — | 2026-12-29 | 1 | document metadata and title selection |
| `29-atomize-plain.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | document metadata and title selection |
| `29-atomize-plain.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `29b-atomize-plain-empty.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `29b-atomize-plain-empty.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `30-project-normalize.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `30-project-normalize.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `30b-project-normalize-long.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `30b-project-normalize-long.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `31-resolve-project-explicit.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `31-resolve-project-explicit.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `31b-resolve-project-env.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `31b-resolve-project-env.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `31c-resolve-project-default.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `31c-resolve-project-default.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `32-write-policy-solo-cli.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `32-write-policy-solo-cli.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `32b-write-policy-shared-mcp.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `32b-write-policy-shared-mcp.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `32c-write-policy-shared-cli.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `32c-write-policy-shared-cli.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `32d-write-policy-shared-http.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `32d-write-policy-shared-http.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `33-actor-transport-0.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `33-actor-transport-0.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `33-actor-transport-1.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `33-actor-transport-1.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `33-actor-transport-2.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `33-actor-transport-2.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `33-actor-transport-3.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `33-actor-transport-3.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `33-actor-transport-4.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `33-actor-transport-4.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `33-actor-transport-5.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `33-actor-transport-5.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `33-actor-transport-6.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `33-actor-transport-6.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `34-tier-hot-access.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `34-tier-hot-access.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `34b-tier-hot-index.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `34b-tier-hot-index.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `34c-tier-hot-boundary.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `34c-tier-hot-boundary.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `34d-tier-warm.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `34d-tier-warm.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `34e-tier-cold.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `34e-tier-cold.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `34f-tier-warm-mixed.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `34f-tier-warm-mixed.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `35-bloodql-full.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `35-bloodql-full.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `35b-bloodql-defaults.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `35b-bloodql-defaults.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `35c-bloodql-cite.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `35c-bloodql-cite.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `35d-bloodql-who.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `35d-bloodql-who.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `35e-bloodql-tags-quoted.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `35e-bloodql-tags-quoted.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `35f-bloodql-escaped.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `35f-bloodql-escaped.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36a-bloodql-empty.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36a-bloodql-empty.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36b-bloodql-unknown-op.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36b-bloodql-unknown-op.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36c-bloodql-missing-query.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36c-bloodql-missing-query.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36d-bloodql-unterminated.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36d-bloodql-unterminated.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36e-bloodql-missing-space.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36e-bloodql-missing-space.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36f-bloodql-cite-limit.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36f-bloodql-cite-limit.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36g-bloodql-cite-tags.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36g-bloodql-cite-tags.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36h-bloodql-limit-zero.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36h-bloodql-limit-zero.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36i-bloodql-limit-high.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36i-bloodql-limit-high.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36j-bloodql-limit-invalid.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36j-bloodql-limit-invalid.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36k-bloodql-dup-project.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36k-bloodql-dup-project.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36l-bloodql-tags-empty.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36l-bloodql-tags-empty.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36m-bloodql-mode-conflict.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36m-bloodql-mode-conflict.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36n-bloodql-unknown-clause.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36n-bloodql-unknown-clause.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36o-bloodql-dangling-escape.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36o-bloodql-dangling-escape.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36p-bloodql-missing-project.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36p-bloodql-missing-project.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36q-bloodql-missing-limit.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `36q-bloodql-missing-limit.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `37-ping.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `37-ping.input.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `56-json-array-basic.expected.json` | parity fixture | — | — | 2026-12-28 | 2 | JSON/NDJSON atomization |
| `56-json-array-basic.input.json` | parity fixture | — | — | 2026-12-28 | 2 | JSON/NDJSON atomization |
| `56b-json-single-object-fallback.expected.json` | parity fixture | — | — | 2026-12-28 | 2 | JSON/NDJSON atomization |
| `56b-json-single-object-fallback.input.json` | parity fixture | — | — | 2026-12-28 | 2 | JSON/NDJSON atomization |
| `56c-json-array-title-precedence.expected.json` | parity fixture | — | — | 2026-12-28 | 2 | JSON/NDJSON atomization |
| `56c-json-array-title-precedence.input.json` | parity fixture | — | — | 2026-12-28 | 2 | JSON/NDJSON atomization |
| `56d-json-empty-array.expected.json` | parity fixture | — | — | 2026-12-28 | 2 | JSON/NDJSON atomization |
| `56d-json-empty-array.input.json` | parity fixture | — | — | 2026-12-28 | 2 | JSON/NDJSON atomization |
| `56e-ndjson-mixed.expected.json` | parity fixture | — | — | 2026-12-28 | 2 | JSON/NDJSON atomization |
| `56e-ndjson-mixed.input.json` | parity fixture | — | — | 2026-12-28 | 2 | JSON/NDJSON atomization |
| `56f-ndjson-empty.expected.json` | parity fixture | — | — | 2026-12-28 | 2 | JSON/NDJSON atomization |
| `56f-ndjson-empty.input.json` | parity fixture | — | — | 2026-12-28 | 2 | JSON/NDJSON atomization |
| `56g-json-duplicate-keys.expected.json` | parity fixture | — | — | 2026-12-28 | 2 | JSON/NDJSON atomization |
| `56g-json-duplicate-keys.input.json` | parity fixture | — | — | 2026-12-28 | 2 | JSON/NDJSON atomization |
| `57-synthesize-empty.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | add synthesizer and citation atom_id |
| `57-synthesize-empty.input.json` | parity fixture | — | — | 2026-12-28 | 1 | extractive synthesis and who_knows |
| `57b-synthesize-excerpts.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | add synthesizer and citation atom_id |
| `57b-synthesize-excerpts.input.json` | parity fixture | — | — | 2026-12-28 | 1 | extractive synthesis and who_knows |
| `57c-synthesize-caps.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | add synthesizer and citation atom_id |
| `57c-synthesize-caps.input.json` | parity fixture | — | — | 2026-12-28 | 1 | extractive synthesis and who_knows |
| `57d-who-knows.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | extractive synthesis and who_knows |
| `57d-who-knows.input.json` | parity fixture | — | — | 2026-12-28 | 1 | extractive synthesis and who_knows |
| `57e-who-knows-empty.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | extractive synthesis and who_knows |
| `57e-who-knows-empty.input.json` | parity fixture | — | — | 2026-12-28 | 1 | extractive synthesis and who_knows |
| `57f-graph-chain.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | extractive synthesis and who_knows |
| `57f-graph-chain.input.json` | parity fixture | — | — | 2026-12-28 | 1 | extractive synthesis and who_knows |
| `57g-synthesize-empty-fields.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | add synthesizer and citation atom_id |
| `57g-synthesize-empty-fields.input.json` | parity fixture | — | — | 2026-12-28 | 1 | extractive synthesis and who_knows |
| `58-context-coords.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `58-context-coords.input.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `58b-context-coords-bad-index.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `58b-context-coords-bad-index.input.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `58c-context-coords-missing-rel.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `58c-context-coords-missing-rel.input.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `59-context-excerpts-summary.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `59-context-excerpts-summary.input.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `59b-context-excerpts-fallback.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `59b-context-excerpts-fallback.input.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `59c-context-excerpts-empty.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `59c-context-excerpts-empty.input.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `60-context-merge-budget.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `60-context-merge-budget.input.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `60b-context-merge-newline-cap.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `60b-context-merge-newline-cap.input.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `60c-context-merge-empty-part.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `60c-context-merge-empty-part.input.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `60d-context-merge-zero-cap.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `60d-context-merge-zero-cap.input.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `60e-context-merge-one-char.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `60e-context-merge-one-char.input.json` | parity fixture | — | — | 2026-12-28 | 1 | markdown context helpers |
| `61-diversify-cap-source.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | source diversification |
| `61-diversify-cap-source.input.json` | parity fixture | — | — | 2026-12-28 | 1 | source diversification |
| `61b-diversify-all-same-source.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | source diversification |
| `61b-diversify-all-same-source.input.json` | parity fixture | — | — | 2026-12-28 | 1 | source diversification |
| `61c-diversify-limit-zero.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | source diversification |
| `61c-diversify-limit-zero.input.json` | parity fixture | — | — | 2026-12-28 | 1 | source diversification |
| `61d-diversify-empty.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | source diversification |
| `61d-diversify-empty.input.json` | parity fixture | — | — | 2026-12-28 | 1 | source diversification |
| `61e-diversify-limit-one.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | source diversification |
| `61e-diversify-limit-one.input.json` | parity fixture | — | — | 2026-12-28 | 1 | source diversification |
| `61f-diversify-overflow-order.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | source diversification |
| `61f-diversify-overflow-order.input.json` | parity fixture | — | — | 2026-12-28 | 1 | source diversification |
| `61g-diversify-case-unicode.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | source diversification |
| `61g-diversify-case-unicode.input.json` | parity fixture | — | — | 2026-12-28 | 1 | source diversification |
| `62-vector-cosine-orthogonal.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | BloodDB vector cosine |
| `62-vector-cosine-orthogonal.input.json` | parity fixture | — | — | 2026-12-28 | 1 | BloodDB vector cosine |
| `62b-vector-cosine-identical.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | BloodDB vector cosine |
| `62b-vector-cosine-identical.input.json` | parity fixture | — | — | 2026-12-28 | 1 | BloodDB vector cosine |
| `62c-vector-cosine-opposite.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | BloodDB vector cosine |
| `62c-vector-cosine-opposite.input.json` | parity fixture | — | — | 2026-12-28 | 1 | BloodDB vector cosine |
| `62d-vector-cosine-mixed.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | BloodDB vector cosine |
| `62d-vector-cosine-mixed.input.json` | parity fixture | — | — | 2026-12-28 | 1 | BloodDB vector cosine |
| `62e-vector-cosine-simd-tail.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | BloodDB vector cosine |
| `62e-vector-cosine-simd-tail.input.json` | parity fixture | — | — | 2026-12-28 | 1 | BloodDB vector cosine |
| `63-normalize-soft-labels.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | soft-label normalization |
| `63-normalize-soft-labels.input.json` | parity fixture | — | — | 2026-12-28 | 1 | soft-label normalization |
| `63b-normalize-soft-labels-empty-names.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | soft-label normalization |
| `63b-normalize-soft-labels-empty-names.input.json` | parity fixture | — | — | 2026-12-28 | 1 | soft-label normalization |
| `63c-normalize-soft-labels-cap-before-filter.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | soft-label normalization |
| `63c-normalize-soft-labels-cap-before-filter.input.json` | parity fixture | — | — | 2026-12-28 | 1 | soft-label normalization |
| `63d-normalize-soft-labels-boundaries.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | soft-label normalization |
| `63d-normalize-soft-labels-boundaries.input.json` | parity fixture | — | — | 2026-12-28 | 1 | soft-label normalization |
| `63e-normalize-soft-labels-empty.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | soft-label normalization |
| `63e-normalize-soft-labels-empty.input.json` | parity fixture | — | — | 2026-12-28 | 1 | soft-label normalization |
| `64-agent-view-excerpt-basic.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64-agent-view-excerpt-basic.input.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64b-agent-view-excerpt-summary-exceeds-cap.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64b-agent-view-excerpt-summary-exceeds-cap.input.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64c-agent-view-excerpt-summary-equal-cap.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64c-agent-view-excerpt-summary-equal-cap.input.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64d-agent-view-excerpt-cap-zero.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64d-agent-view-excerpt-cap-zero.input.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64e-agent-view-excerpt-unicode-summary-bytes.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64e-agent-view-excerpt-unicode-summary-bytes.input.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64f-agent-view-excerpt-unicode-summary-cap.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64f-agent-view-excerpt-unicode-summary-cap.input.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64g-agent-view-excerpt-content-unicode.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64g-agent-view-excerpt-content-unicode.input.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64h-agent-view-excerpt-default-cap.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64h-agent-view-excerpt-default-cap.input.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64i-agent-view-excerpt-empty.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `64i-agent-view-excerpt-empty.input.json` | parity fixture | — | — | 2026-12-28 | 1 | agent atom view excerpt |
| `65-environment-dev.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | drop requires_embed_api_key |
| `65-environment-dev.input.json` | parity fixture | — | — | 2026-12-28 | 1 | environment profile defaults |
| `65b-environment-development-alias.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | drop requires_embed_api_key |
| `65b-environment-development-alias.input.json` | parity fixture | — | — | 2026-12-28 | 1 | environment profile defaults |
| `65c-environment-local-mixed-case.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | drop requires_embed_api_key |
| `65c-environment-local-mixed-case.input.json` | parity fixture | — | — | 2026-12-28 | 1 | environment profile defaults |
| `65d-environment-staging-upper.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | drop requires_embed_api_key |
| `65d-environment-staging-upper.input.json` | parity fixture | — | — | 2026-12-28 | 1 | environment profile defaults |
| `65e-environment-stage-alias.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | drop requires_embed_api_key |
| `65e-environment-stage-alias.input.json` | parity fixture | — | — | 2026-12-28 | 1 | environment profile defaults |
| `65f-environment-stg-alias.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | drop requires_embed_api_key |
| `65f-environment-stg-alias.input.json` | parity fixture | — | — | 2026-12-28 | 1 | environment profile defaults |
| `65g-environment-prod.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | drop requires_embed_api_key |
| `65g-environment-prod.input.json` | parity fixture | — | — | 2026-12-28 | 1 | environment profile defaults |
| `65h-environment-production-alias.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | drop requires_embed_api_key |
| `65h-environment-production-alias.input.json` | parity fixture | — | — | 2026-12-28 | 1 | environment profile defaults |
| `65i-environment-invalid.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | environment profile defaults |
| `65i-environment-invalid.input.json` | parity fixture | — | — | 2026-12-28 | 1 | environment profile defaults |
| `65j-environment-invalid-empty.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | environment profile defaults |
| `65j-environment-invalid-empty.input.json` | parity fixture | — | — | 2026-12-28 | 1 | environment profile defaults |
| `65k-environment-invalid-non-ascii.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | environment profile defaults |
| `65k-environment-invalid-non-ascii.input.json` | parity fixture | — | — | 2026-12-28 | 1 | environment profile defaults |
| `66-redact-bearer-basic.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66-redact-bearer-basic.input.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66b-redact-bearer-empty-token.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66b-redact-bearer-empty-token.input.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66c-redact-bearer-immediate-space.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66c-redact-bearer-immediate-space.input.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66d-redact-bearer-unicode-whitespace.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66d-redact-bearer-unicode-whitespace.input.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66e-redact-bearer-unicode-token.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66e-redact-bearer-unicode-token.input.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66f-redact-bearer-only-first.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66f-redact-bearer-only-first.input.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66g-redact-sk-short.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66g-redact-sk-short.input.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66h-redact-sk-threshold.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66h-redact-sk-threshold.input.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66i-redact-sk-live.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66i-redact-sk-live.input.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66j-redact-sk-test.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66j-redact-sk-test.input.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66k-redact-prefix-order.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66k-redact-prefix-order.input.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66l-redact-unicode-before-sk.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `66l-redact-unicode-before-sk.input.json` | parity fixture | — | — | 2026-12-28 | 1 | secret redaction |
| `67-config-valid-empty-sources.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67-config-valid-empty-sources.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67b-config-valid-none-backend.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67b-config-valid-none-backend.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67c-config-valid-local-backend.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67c-config-valid-local-backend.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67d-config-valid-backend-padded-uppercase.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67d-config-valid-backend-padded-uppercase.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67e-config-valid-markdown-root.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67e-config-valid-markdown-root.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67f-config-valid-markdown-vault-fallback.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67f-config-valid-markdown-vault-fallback.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67g-config-valid-markdown-disabled-missing-root.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67g-config-valid-markdown-disabled-missing-root.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67h-config-valid-nonmarkdown-missing-root.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67h-config-valid-nonmarkdown-missing-root.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67i-config-valid-case-sensitive-names.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67i-config-valid-case-sensitive-names.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67j-config-invalid-storage-whitespace.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67j-config-invalid-storage-whitespace.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67k-config-invalid-embed-dim-zero.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67k-config-invalid-embed-dim-zero.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67l-config-invalid-embed-model-whitespace.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67l-config-invalid-embed-model-whitespace.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67m-config-invalid-backend.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | include perplexity backend in error |
| `67m-config-invalid-backend.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67n-config-invalid-backend-debug-escape.expected.json` | parity fixture | — | — | 2026-12-29 | 2 | include perplexity backend in error |
| `67n-config-invalid-backend-debug-escape.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67o-config-invalid-duplicate-source.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67o-config-invalid-duplicate-source.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67p-config-invalid-duplicate-before-root.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67p-config-invalid-duplicate-before-root.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67q-config-invalid-markdown-root-missing.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67q-config-invalid-markdown-root-missing.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67r-config-invalid-markdown-root-whitespace.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67r-config-invalid-markdown-root-whitespace.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67s-config-invalid-markdown-root-present-empty.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67s-config-invalid-markdown-root-present-empty.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67t-config-invalid-storage-precedence.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67t-config-invalid-storage-precedence.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67u-config-valid-backend-unicode-whitespace.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67u-config-valid-backend-unicode-whitespace.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67v-config-invalid-storage-unicode-whitespace.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67v-config-invalid-storage-unicode-whitespace.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67w-config-invalid-embed-model-unicode-whitespace.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67w-config-invalid-embed-model-unicode-whitespace.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67x-config-invalid-markdown-root-unicode-whitespace.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `67x-config-invalid-markdown-root-unicode-whitespace.input.json` | parity fixture | — | — | 2026-12-28 | 1 | configuration validation |
| `68-agent-target-cursor.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68-agent-target-cursor.input.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68b-agent-target-claude.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68b-agent-target-claude.input.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68c-agent-target-codex.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68c-agent-target-codex.input.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68d-agent-target-hermes.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68d-agent-target-hermes.input.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68e-agent-target-all.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68e-agent-target-all.input.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68f-agent-target-none.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68f-agent-target-none.input.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68g-agent-target-invalid.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68g-agent-target-invalid.input.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68h-agent-target-invalid-whitespace.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68h-agent-target-invalid-whitespace.input.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68i-agent-target-invalid-nonascii.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68i-agent-target-invalid-nonascii.input.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68j-agent-target-empty.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `68j-agent-target-empty.input.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `69-init-walkthrough-basic.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `69-init-walkthrough-basic.input.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `69b-init-walkthrough-docs-starter.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `69b-init-walkthrough-docs-starter.input.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `69c-init-walkthrough-docs-existing-multi.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `69c-init-walkthrough-docs-existing-multi.input.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `69d-init-walkthrough-docs-existing-skip.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `69d-init-walkthrough-docs-existing-skip.input.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `69e-init-walkthrough-invalid-agent.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `69e-init-walkthrough-invalid-agent.input.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `69f-init-walkthrough-unicode-paths.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `69f-init-walkthrough-unicode-paths.input.json` | parity fixture | — | — | 2026-12-28 | 1 | MCP init target and walkthrough |
| `99-malformed.expected.json` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |
| `99-malformed.input.txt` | parity fixture | — | — | 2026-12-28 | 1 | initial fixture set |

## Recent

- 2026-12-28 — expand FTS sanitize fixture with Unicode whitespace separators.
- 2026-12-28 — initial 92-case parity fixture set.
- 2026-12-28 — add 7 JSON/NDJSON atomization cases (99 parity fixtures total).
- 2026-12-28 — add 7 synthesis/citation/graph-chain/`who_knows` cases (106 parity fixtures total).
- 2026-12-28 — add 11 markdown context coordinate, excerpt, and budgeted-merge cases (117 parity fixtures total).
- 2026-12-28 — add 7 source diversification cap, overflow, limit-edge, and Unicode cases (124 parity fixtures total).
- 2026-12-28 — add 5 BloodDB vector cosine cases (129 parity fixtures total).
- 2026-12-28 — add 5 soft-label normalization cases (134 parity fixtures total).
- 2026-12-28 — add 9 agent atom view excerpt cases (143 parity fixtures total).
- 2026-12-28 — add 11 deployment environment profile cases (154 parity fixtures total).
- 2026-12-28 — add 12 secret redaction cases (166 parity fixtures total).
- 2026-12-28 — add 24 config validation cases (190 parity fixtures total).
- 2026-12-28 — add 16 MCP init agent-target and walkthrough cases (206 parity fixtures total).
- 2026-12-29 — add markdown code-path and H1 title fixtures; align fixtures with `origin/main` document metadata, synthesis/citation fields, environment profiles, and config error text (208 parity fixtures total).
