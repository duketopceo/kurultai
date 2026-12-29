import { test, mock } from 'node:test';
import assert from 'node:assert/strict';
import { createConfirm, SETTLE_MS } from './confirm.ts';

test('first press arms, second press on the same id fires once', () => {
  mock.timers.enable({ apis: ['setTimeout', 'Date'] });
  const c = createConfirm(() => {}, 1000);
  assert.equal(c.press('a'), false);
  assert.equal(c.armed(), 'a');
  assert.equal(c.press('a'), false, 'a double click does not confirm');
  assert.equal(c.armed(), 'a');
  mock.timers.tick(SETTLE_MS);
  assert.equal(c.press('a'), true);
  assert.equal(c.armed(), null);
  assert.equal(c.press('a'), false);
  c.disarm();
  mock.timers.reset();
});

test('pressing another id moves the arm without firing', () => {
  const c = createConfirm(() => {}, 1000);
  c.press('a');
  assert.equal(c.press('b'), false);
  assert.equal(c.armed(), 'b');
  c.disarm();
});

test('an armed button expires', () => {
  mock.timers.enable({ apis: ['setTimeout'] });
  const seen: (string | null)[] = [];
  const c = createConfirm((v) => seen.push(v), 1000);
  c.press('a');
  mock.timers.tick(999);
  assert.equal(c.armed(), 'a');
  mock.timers.tick(1);
  assert.equal(c.armed(), null);
  assert.equal(c.press('a'), false, 'a press after expiry arms again');
  assert.deepEqual(seen, ['a', null, 'a']);
  c.disarm();
  mock.timers.reset();
});
