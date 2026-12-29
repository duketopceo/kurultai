import { test } from 'node:test';
import assert from 'node:assert/strict';
import { regrantSeat } from './agents.ts';
import type { RegisteredAgent } from './api.ts';

const agent = (ids: string[]) =>
  ({ seats: ids.map((instance_id) => ({ instance_id, revoked: true })) }) as RegisteredAgent;

test('an agent-level re-grant needs exactly one known seat', () => {
  assert.equal(regrantSeat(agent(['laptop'])), 'laptop');
  assert.equal(regrantSeat(agent([])), null);
  assert.equal(regrantSeat({} as RegisteredAgent), null);
  assert.equal(regrantSeat(agent(['a', 'b'])), null);
});
