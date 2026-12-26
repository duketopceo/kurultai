---
index: kurultai/v1
folder: website/src/brain
parent: website/src/INDEX.md
updated: 2026-12-25
version: 16
---

# `website/src/brain`

**Does:** 3D view
**Up:** [`website/src/INDEX.md`](../INDEX.md) · **Protocol:** [`docs/agent-index.md`](../../../docs/agent-index.md)

## Children

- [`layout/`](layout/INDEX.md) — brain FDG + ontology Sugiyama
- [`v2/`](v2/INDEX.md) — Brain v2 wireframe cortex (`?brain=v2`)

## Files

| File | Does | Needs | Touches | Stamp | Ver | Changelog |
|------|------|-------|---------|-------|-----|-----------|
| [`BrainView.ts`](BrainView.ts) | 3D synaptic canvas + layout tween + metrics() + uPulse morph ripple + label LOD + ontology group tints + neuron motif (corona + spikes) | `website/src/brain/../assets/brain.glb?url` · `website/src/brain/../types` · `website/src/brain/../state` · `website/src/brain/layout/createWorker` · `website/src/brain/layout/sdf` · `website/src/brain/labels` · `website/src/brain/layout/grouping` · `website/src/brain/dendrite` · `website/src/brain/spikes` | — | 2026-12-25 | 8 | 2026-12-25 design system pass · 2026-09-19 sprite cloud uses crisp dot texture + density shrink (max no longer fuses to a blob) · 2026-09-19 sprite cap raised to 20k (full cortex at `max`) + sprite size floor 0.18 — max tier renders every memory with smaller points |
| [`dendrite.ts`](dendrite.ts) | Neuron motif: coronaParams (degree→filaments/scale, pure), procedural starburst CanvasTexture, faceted somaGeometry | `three` | — | 2026-09-12 | 1 | 2026-09-12 plan 2026-09-12-001 U1 |
| [`dendrite.test.ts`](dendrite.test.ts) | node:test coverage for coronaParams monotonicity/clamps, DOM-less fallback, soma facet budget | `./dendrite` | — | 2026-09-12 | 1 | 2026-09-12 plan 2026-09-12-001 U1 |
| [`spikes.ts`](spikes.ts) | Axon spike pool (fixed THREE.Points) + pure emission: heatOf, emissionRate, nextEmission accumulator | `three` | — | 2026-09-12 | 1 | 2026-09-12 plan 2026-09-12-001 U2/U3 |
| [`spikes.test.ts`](spikes.test.ts) | node:test coverage for heat ordering, emission floors, deterministic firing, pool saturation/arrival | `./spikes` | — | 2026-09-12 | 1 | 2026-09-12 plan 2026-09-12-001 U2/U3 |
| [`linkSelect.ts`](linkSelect.ts) | Intentional-synapse sparsifier: union of per-node top-K strength nominations + unconditional low-degree (bridge/leaf) survivors, hard cap | — | `website/src/components/BrainStage` | 2026-09-12 | 1 | 2026-09-12 added — clique-fill edges made wiring unreadable at scale |
| [`linkSelect.test.ts`](linkSelect.test.ts) | node:test coverage for clique collapse, bridge survival under cap, determinism, chain keep | `./linkSelect` | — | 2026-09-12 | 1 | 2026-09-12 added |
| [`labels.ts`](labels.ts) | LOD label plan: top-24 always on, camera tiers, hover override, 200 draw cap | — | — | 2026-09-06 | 1 | 2026-09-06 Astra-generated (U1) |
| [`labels.test.ts`](labels.test.ts) | Node tests for label LOD math | `./labels` | — | 2026-09-06 | 1 | 2026-09-06 orchestrator-authored (Astra test truncated; substituted) |

## Recent

- 2026-12-25 — design system pass
- 2026-12-25 — settings page, settings API, agent access controls (PR2)
- 2026-11-09 — `v2/` background: monochrome ribbon field + lane default themes
- 2026-11-08 — `v2/` visual pass: real cortex wire, lobe regions, electric shaders, label collision
- 2026-11-07 — `v2/` child added: wireframe cortex, tag regions, single-draw atom cloud behind `?brain=v2`
- 2026-09-14 — `layout/ontoBoard.ts`: 2D ontology board layout helpers consumed by `components/OntologyBoard` (#316)
- 2026-09-12 — `linkSelect.ts` intentional-synapse sparsifier wired into BrainStage `buildLinks`: union top-K nominations + unconditional low-degree survivors (replaced arbitrary strength-sort cap)
- 2026-09-12 — neuron motif (plan 2026-09-12-001): `dendrite.ts` (soma icosahedron + procedural corona textures), `spikes.ts` (traveling axon spikes, heat-encoded emission, hover stimulation), shimmer demoted to membrane noise; +13 node tests
