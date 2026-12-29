import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  bulkFailures,
  describeProposal,
  localDayBoundUtc,
  proposalApplyTier,
  selectionAfterBulk,
  type OntologyProposal,
} from './proposals.ts';

const base = {
  id: 'prop:1',
  status: 'pending',
  proposed_by: 'claude',
  created_at: '2026-09-06 00:00:00',
};

const prop = (
  kind: string,
  payload: Record<string, unknown>,
): OntologyProposal => ({ ...base, kind, payload });

test('proposalApplyTier maps proposal kinds to class, entity, and link', () => {
  assert.equal(proposalApplyTier(prop('promote_atom', {})), 'class');
  assert.equal(proposalApplyTier(prop('new_link', {})), 'link');
  assert.equal(proposalApplyTier(prop('new_entity', { entity_kind: 'class' })), 'class');
  assert.equal(proposalApplyTier(prop('new_entity', { entity_kind: 'instance' })), 'entity');
  assert.equal(proposalApplyTier(prop('propose_class', {})), 'class');
  assert.equal(proposalApplyTier(prop('propose_memory_link', {})), 'link');
});

test('describeProposal renders each kind as a one-line summary', () => {
  assert.equal(
    describeProposal(prop('promote_atom', { atom_id: 'abc', class_id: 'class:note' })),
    'abc → class:note',
  );
  assert.equal(
    describeProposal(
      prop('new_link', { from_id: 'ent:a', to_id: 'class:decision', rel: 'is_a' }),
    ),
    'ent:a —is_a→ class:decision',
  );
  assert.equal(
    describeProposal(prop('new_entity', { entity_kind: 'class', name: 'Vector DB' })),
    'class “Vector DB”',
  );
  assert.equal(
    describeProposal(
      prop('propose_memory_link', {
        from_atom_id: 'atom:a',
        to_atom_id: 'atom:b',
        rel: 'references',
      }),
    ),
    'atom:a —references→ atom:b',
  );
  assert.equal(
    describeProposal(prop('propose_class', { name: 'Skill', parent_class_id: 'class:memory' })),
    'class “Skill” ⊂ class:memory',
  );
});

test('describeProposal survives missing payload fields and unknown kinds', () => {
  assert.equal(describeProposal(prop('promote_atom', {})), '? → ?');
  const unknown = describeProposal(prop('merge_entities', { a: 1 }));
  assert.ok(unknown.length > 0 && unknown.length <= 80);
});

const results = [
  { id: 'prop:ok', outcome: 'approved', error: null },
  { id: 'prop:bad', outcome: 'failed', error: 'atom not found' },
];

test('selectionAfterBulk clears only the items that succeeded', () => {
  const next = selectionAfterBulk(new Set(['prop:ok', 'prop:bad', 'prop:unsent']), results);
  assert.deepEqual([...next], ['prop:bad', 'prop:unsent']);
});

test('bulkFailures returns each failed item with its error', () => {
  assert.deepEqual(bulkFailures(results), [{ id: 'prop:bad', error: 'atom not found' }]);
});

test('localDayBoundUtc converts a local day to UTC server timestamps', () => {
  const tz = process.env.TZ;
  process.env.TZ = 'America/Denver';
  try {
    assert.equal(localDayBoundUtc('2026-01-15', 'start'), '2026-01-15 07:00:00');
    assert.equal(localDayBoundUtc('2026-01-15', 'end'), '2026-01-16 06:59:59');
    assert.equal(localDayBoundUtc('', 'start'), undefined);
    assert.equal(localDayBoundUtc('nonsense', 'end'), undefined);
  } finally {
    if (tz === undefined) delete process.env.TZ;
    else process.env.TZ = tz;
  }
});
