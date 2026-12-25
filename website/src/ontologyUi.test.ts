import { test } from 'node:test';
import assert from 'node:assert/strict';
import { buildClassTree, entitiesToClassInstances } from './ontologyUi.ts';
import type { OntologyResponse } from './types.ts';

test('buildClassTree uses class_counts and lists every API class by id', () => {
  const onto: OntologyResponse = {
    ok: true,
    entities: [],
    links: [],
    classes: [
      { id: 'class:code', kind: 'class', name: 'Code' },
      { id: 'class:person', kind: 'class', name: 'Person' },
    ],
    class_counts: { 'class:code': 2653, 'class:person': 8 },
  };
  const tree = buildClassTree(onto);
  assert.equal(tree.length, 2);
  assert.equal(tree[0].id, 'class:code');
  assert.equal(tree[0].instanceCount, 2653);
  assert.equal(tree[1].instanceCount, 8);
  assert.equal(tree[0].instances.status, 'loading');
});

test('instances keep their backing atom; entities without one have none', () => {
  assert.deepEqual(
    entitiesToClassInstances([
      { id: 'ent:a1', kind: 'instance', name: 'Deploy notes', atom_id: 'a1' },
      { id: 'ent:jane-doe', kind: 'instance', name: 'Jane Doe', atom_id: null },
      { id: 'ent:x', kind: 'instance', name: '' },
    ]),
    [
      { id: 'ent:a1', label: 'Deploy notes', atomId: 'a1' },
      { id: 'ent:jane-doe', label: 'Jane Doe', atomId: null },
      { id: 'ent:x', label: 'ent:x', atomId: null },
    ],
  );
});
