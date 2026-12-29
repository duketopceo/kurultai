import { test } from 'node:test';
import assert from 'node:assert/strict';
import { SORT_COLUMNS, STORE_PAGE, storeRequest, storeRow, type StoreFilters } from './storeQuery.ts';

const base: StoreFilters = {
  search: '', lane: 'all', tier: 'all', source: 'all',
  sortColumn: 'indexed_at', sortDirection: 'desc', page: 0,
};

test('unset filters are not sent and a page maps to limit and offset', () => {
  assert.deepEqual(storeRequest({ ...base, page: 3 }), {
    sort: 'indexed_at', dir: 'desc', q: undefined, lane: undefined, tier: undefined,
    source: undefined, limit: STORE_PAGE, offset: 3 * STORE_PAGE,
  });
});

test('filters are sent', () => {
  const req = storeRequest({ ...base, search: 'deploy', lane: 'quarantine', tier: 'hot', source: 'repos', sortColumn: 'title' });
  assert.equal(req.q, 'deploy');
  assert.equal(req.lane, 'quarantine');
  assert.equal(req.tier, 'hot');
  assert.equal(req.source, 'repos');
  assert.equal(req.sort, 'title');
  assert.equal(storeRequest({ ...base, sortColumn: 'lane' }).sort, 'trust_lane');
});

test('the memory tier column cannot be sorted on', () => {
  assert.deepEqual([...SORT_COLUMNS], ['title', 'corpus_tier', 'lane', 'source', 'indexed_at']);
});

test('a row keeps memory tier and corpus tier apart', () => {
  const row = storeRow({
    id: 'a', title: 'T', source: 'repos', memory_tier: 'cold', corpus_tier: 'public',
    trust_lane: 'quarantine', indexed_at: '2026-12-01T00:00:00Z', quarantine_reason: 'no tags',
  });
  assert.equal(row.tier, 'cold');
  assert.equal(row.corpus_tier, 'public');
  assert.equal(row.lane, 'quarantine');
  assert.equal(row.quarantine_reason, 'no tags');
  assert.equal(storeRow({ id: 'b' }).tier, 'unknown');
  assert.equal(storeRow({ id: 'b' }).title, null);
});
