import { test } from 'node:test';
import assert from 'node:assert/strict';
import { resultsOpenAfter, watchDismiss, type ResultsEvent } from './searchPopover.ts';

test('a view switch, navigation, the palette and a choice all close the results', () => {
  for (const event of ['view', 'navigate', 'palette', 'select', 'outside', 'escape'] as const) {
    assert.equal(resultsOpenAfter(event), false, event);
  }
  assert.equal(resultsOpenAfter('type'), true);
  assert.equal(resultsOpenAfter('focus'), true);
});

test('outside presses, Escape and hash changes dismiss; inside presses do not', () => {
  const target = new EventTarget();
  let inside = true;
  const seen: ResultsEvent[] = [];
  const stop = watchDismiss(target, () => inside, (e) => seen.push(e));
  target.dispatchEvent(new Event('pointerdown'));
  assert.deepEqual(seen, []);
  inside = false;
  target.dispatchEvent(new Event('pointerdown'));
  target.dispatchEvent(Object.assign(new Event('keydown'), { key: 'a' }));
  let reached = 0;
  target.addEventListener('keydown', () => { reached += 1; });
  target.dispatchEvent(Object.assign(new Event('keydown'), { key: 'Escape' }));
  target.dispatchEvent(new Event('hashchange'));
  assert.deepEqual(seen, ['outside', 'escape', 'navigate']);
  assert.equal(reached, 0, 'Escape outside a field stops at the list');
  stop();
  target.dispatchEvent(new Event('pointerdown'));
  assert.equal(seen.length, 3);
});
