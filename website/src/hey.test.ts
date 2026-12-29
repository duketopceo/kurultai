import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { PRESENCE_STALE_MS, buildTranscript, presenceAge, sortByCreated, requestGate } from './hey.ts';

const msg = (id: string, created_at: string, extra: Record<string, unknown> = {}) => ({
  id, thread_id: 't', agent_id: `id-${extra.agent_codename ?? 'a'}`, agent_codename: 'a', kind: 'message', content: id, created_at, ...extra,
});

describe('sortByCreated', () => {
  it('sorts ascending by created time without mutating the input', () => {
    const input = [msg('c', '2026-01-03T00:00:00+00:00'), msg('a', '2026-01-01T00:00:00+00:00'), msg('b', '2026-01-01T00:00:00.500+00:00')];
    assert.deepEqual(sortByCreated(input).map((m) => m.id), ['a', 'b', 'c']);
    assert.equal(input[0].id, 'c');
  });
});

describe('buildTranscript', () => {
  const t = (n: number) => `2026-01-01T00:0${n}:00+00:00`;
  it('attaches reactions to their target, grouped by emoji', () => {
    const rows = buildTranscript([
      msg('r3', t(5), { kind: 'reaction', parent_id: 'm1', content: '✅', agent_codename: 'bot' }),
      msg('r2', t(4), { kind: 'reaction', parent_id: 'm1', content: '👍', agent_codename: 'luke' }),
      msg('r1', t(3), { kind: 'reaction', parent_id: 'm1', content: '👍', agent_codename: 'bot' }),
      msg('m2', t(2), { parent_id: 'm1' }),
      msg('m1', t(1)),
    ], 'luke');
    assert.deepEqual(rows.map((r) => r.message.id), ['m1', 'm2']);
    assert.deepEqual(rows[0].reactions, [
      { emoji: '👍', count: 2, reactedByMe: true },
      { emoji: '✅', count: 1, reactedByMe: false },
    ]);
    assert.deepEqual(rows[1].reactions, []);
  });
  it('counts one reaction per author and drops orphans', () => {
    const rows = buildTranscript([
      msg('m1', t(1)),
      msg('r1', t(2), { kind: 'reaction', parent_id: 'm1', content: '👍' }),
      msg('r2', t(3), { kind: 'reaction', parent_id: 'm1', content: '👍' }),
      msg('r3', t(4), { kind: 'reaction', parent_id: 'gone', content: '👍' }),
    ], null);
    assert.equal(rows.length, 1);
    assert.deepEqual(rows[0].reactions, [{ emoji: '👍', count: 1, reactedByMe: false }]);
  });
});

describe('presenceAge', () => {
  const now = Date.parse('2026-01-01T12:00:00Z');
  const at = (ms: number) => new Date(now - ms).toISOString();
  it('labels real age', () => {
    assert.deepEqual(presenceAge(at(10_000), now), { label: 'just now', stale: false });
    assert.deepEqual(presenceAge(at(5 * 60_000), now), { label: '5m ago', stale: false });
    assert.deepEqual(presenceAge(at(3 * 3_600_000), now), { label: '3h ago', stale: true });
    assert.deepEqual(presenceAge(at(50 * 3_600_000), now), { label: '2d ago', stale: true });
  });
  it('is stale only past 15 minutes', () => {
    assert.equal(presenceAge(at(PRESENCE_STALE_MS), now).stale, false);
    assert.equal(presenceAge(at(PRESENCE_STALE_MS + 1000), now).stale, true);
  });
  it('treats an unreadable time as stale', () => {
    assert.deepEqual(presenceAge('nope', now), { label: 'unknown age', stale: true });
  });
});

describe('requestGate', () => {
  it('an interval poll is skipped while a request for the same key is pending', () => {
    const gate = requestGate();
    const first = gate.enter('a', true);
    assert.ok(first);
    assert.equal(gate.enter('a', true), null);
    assert.ok(gate.enter('b', true), 'another key is not held back');
    first.done();
    assert.ok(gate.enter('a', true));
  });

  it('an explicit reload supersedes a pending request', () => {
    const gate = requestGate();
    const poll = gate.enter('a', true)!;
    const reload = gate.enter('a', false)!;
    assert.equal(poll.current(), false);
    assert.equal(reload.current(), true);
    poll.done();
    assert.equal(gate.enter('a', true), null, 'the late poll does not free the reload');
    reload.done();
    assert.ok(gate.enter('a', true));
  });
});
