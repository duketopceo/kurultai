import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { ACTIVITY_CAP, EMPTY_FEED, applyActivityPage, pulseStats } from './activity.ts';

const ev = (seq: number) => ({ seq, ts_unix: seq, tool: 'search', query: `q${seq}`, atom_ids: [] });

describe('applyActivityPage', () => {
  it('appends newest first and advances the cursor', () => {
    const a = applyActivityPage(EMPTY_FEED, { next_seq: 2, events: [ev(0), ev(1)] });
    const b = applyActivityPage(a.feed, { next_seq: 3, events: [ev(2)] });
    assert.equal(b.restarted, false);
    assert.equal(b.feed.cursor, 3);
    assert.deepEqual(b.feed.events.map((e) => e.seq), [2, 1, 0]);
  });
  it('resets when next_seq goes backwards (daemon restart)', () => {
    const feed = { cursor: 40, events: [ev(39)] };
    const out = applyActivityPage(feed, { next_seq: 1, events: [] });
    assert.equal(out.restarted, true);
    assert.deepEqual(out.feed, EMPTY_FEED);
  });
  it('does not duplicate an event delivered twice', () => {
    const a = applyActivityPage(EMPTY_FEED, { next_seq: 1, events: [ev(0)] });
    const b = applyActivityPage(a.feed, { next_seq: 1, events: [ev(0)] });
    assert.equal(b.feed.events.length, 1);
  });
  it('keeps a bounded history', () => {
    const events = Array.from({ length: ACTIVITY_CAP + 10 }, (_, i) => ev(i));
    const out = applyActivityPage(EMPTY_FEED, { next_seq: events.length, events });
    assert.equal(out.feed.events.length, ACTIVITY_CAP);
    assert.equal(out.feed.events[0].seq, events.length - 1);
  });
});

describe('pulseStats', () => {
  it('reads every count from server status', () => {
    const stats = pulseStats({ ok: true, atoms: 17000, brain: { trusted_count: 16000, quarantine_count: 1000 }, memory: { hot: 1, warm: 2, cold: 3 } });
    assert.deepEqual(stats, { total: 17000, trusted: 16000, quarantine: 1000, hot: 1, warm: 2, cold: 3 });
  });
  it('reports unknown counts as null, never zero', () => {
    assert.deepEqual(pulseStats({ ok: true, memory: null }), { total: null, trusted: null, quarantine: null, hot: null, warm: null, cold: null });
  });
});
