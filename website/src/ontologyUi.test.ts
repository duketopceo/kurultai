import { test } from 'node:test';
import assert from 'node:assert/strict';
import { buildClassTree, entitiesToClassInstances, relationRows } from './ontologyUi.ts';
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

test('relations are worded from the focused instance and name the other end', () => {
  const rows = relationRows([
    {
      id: 'l1',
      rel: 'instance_of',
      outgoing: true,
      entity: { id: 'class:note', kind: 'class', name: 'Note' },
    },
    {
      id: 'l2',
      rel: 'references',
      outgoing: false,
      entity: { id: 'ent:doc-1', kind: 'instance', name: 'Cutover Plan', atom_id: 'a1' },
    },
  ]);
  assert.deepEqual(rows, [
    { key: 'l1', label: 'instance of', target: { id: 'class:note', label: 'Note', atomId: null } },
    { key: 'l2', label: 'referenced by', target: { id: 'ent:doc-1', label: 'Cutover Plan', atomId: 'a1' } },
  ]);
});
