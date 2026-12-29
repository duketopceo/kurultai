import { test } from 'node:test';
import assert from 'node:assert/strict';
import { claimsForRepo, formatClaim } from './claims.ts';
import { filterSince } from './since.ts';
import { safeGet, safeSet, savedLoadTier } from './storage.ts';

test('claims with missing fields are skipped or named without throwing', () => {
  const rows = [{}, { repo: null }, { repo: 'Owner/Kurultai' }];
  assert.deepEqual(claimsForRepo('owner/kurultai', rows), [rows[2]]);
  assert.equal(formatClaim({}), 'agent');
  assert.equal(formatClaim({ agent_id: 'abcdefghij', instance_id: 'a' }), 'abcdefgh@a');
});

test('the since filter keeps everything when no timestamp parses', () => {
  const atoms = [{ indexed_at: 'nope' }, {}];
  assert.equal(filterSince(atoms, 0.5), atoms);
});

test('the since filter keeps recent and undated atoms', () => {
  const day = 86_400_000;
  const at = (n: number) => ({ indexed_at: new Date(n * day).toISOString() });
  const atoms = [at(1), at(9), {}];
  assert.deepEqual(filterSince(atoms, 0.5, 11 * day), [atoms[1], atoms[2]]);
});

test('the since filter handles very large graphs', () => {
  const atoms = Array.from({ length: 300_000 }, () => ({ indexed_at: '2026-01-01T00:00:00Z' }));
  assert.equal(filterSince(atoms, 1).length, atoms.length);
});

test('storage errors never throw and a bad saved tier falls back', () => {
  const g = globalThis as { localStorage?: unknown };
  const before = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');
  const set = (value: unknown) => Object.defineProperty(globalThis, 'localStorage', { value, configurable: true });
  set({ getItem: () => { throw new Error('blocked'); }, setItem: () => { throw new Error('quota'); } });
  assert.equal(safeGet('k'), null);
  assert.equal(safeSet('k', 'v'), false);
  assert.equal(savedLoadTier(), 'low');
  set({ getItem: () => 'high', setItem: () => {} });
  assert.equal(savedLoadTier(), 'high');
  set({ getItem: () => 'toString', setItem: () => {} });
  assert.equal(savedLoadTier(), 'low');
  if (before) Object.defineProperty(globalThis, 'localStorage', before);
  else delete g.localStorage;
});
