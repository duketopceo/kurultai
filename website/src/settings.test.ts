import { beforeEach, test } from 'node:test';
import assert from 'node:assert/strict';
import { AUTH_CHANGED_EVENT, TOKEN_KEY, applyToken } from './auth.ts';
import { agentSummary, visibleAgents } from './agents.ts';
import { fetchConnectInfo } from './openrouterConnect.ts';
import type { RegisteredAgent } from './api.ts';

const storage = new Map<string, string>();
let changed = 0;
const windowStub = new EventTarget();
windowStub.addEventListener(AUTH_CHANGED_EVENT, () => { changed += 1; });
Object.assign(globalThis, {
  window: windowStub,
  localStorage: {
    getItem: (k: string) => storage.get(k) ?? null,
    setItem: (k: string, v: string) => { storage.set(k, v); },
    removeItem: (k: string) => { storage.delete(k); },
  },
});
console.debug = () => undefined;

/** A locked daemon that accepts exactly `good`. */
function daemon(good: string): void {
  globalThis.fetch = (async (_url: string, init?: RequestInit) => {
    const auth = new Headers(init?.headers).get('Authorization');
    return new Response('{}', { status: auth === `Bearer ${good}` ? 200 : 401 });
  }) as typeof fetch;
}

beforeEach(() => { storage.clear(); changed = 0; });

test('signing in stores the token and announces the change', async () => {
  daemon('right');
  await applyToken(' right ');
  assert.equal(storage.get(TOKEN_KEY), 'right');
  assert.equal(changed, 1);
});

test('a rejected token fails loudly and is not kept', async () => {
  daemon('right');
  await assert.rejects(applyToken('wrong'), /token rejected/);
  assert.equal(storage.has(TOKEN_KEY), false);
  assert.equal(changed, 0);
});

test('an unreachable daemon is not reported as a successful sign-in', async () => {
  globalThis.fetch = (async () => new Response('', { status: 502 })) as typeof fetch;
  await assert.rejects(applyToken('right'), /could not check the token/);
});

const agent = (codename: string, over: Partial<RegisteredAgent> = {}): RegisteredAgent => ({
  id: codename, codename, created_at: '2026-12-01T00:00:00Z', revoked: false, reserved: false,
  seat_count: 1, grant_count: 0, last_refresh: null, ...over,
});

test('fully revoked agents are hidden', () => {
  const rows = [agent('a'), agent('gone', { revoked: true }), agent('human', { reserved: true })];
  assert.deepEqual(visibleAgents(rows).map((a) => a.codename), ['a', 'human']);
});

test('an agent row states seats, grants and last refresh', () => {
  assert.equal(agentSummary(agent('a', { seat_count: 2, grant_count: 1 })), '2 seats · 1 OAuth grant · never refreshed');
  assert.match(agentSummary(agent('a', { last_refresh: '2026-12-20T10:00:00Z' })), /^1 seat · 0 OAuth grants · refreshed 2026-12-20$/);
});

test('one onboarding read reports MCP and key state', async () => {
  let requests = 0;
  globalThis.fetch = (async () => {
    requests += 1;
    return new Response(JSON.stringify({
      mcp_http_enabled: true, mcp_path: '/mcp', openrouter_key_present: true,
    }));
  }) as typeof fetch;
  assert.deepEqual(await fetchConnectInfo(), { mcp: { enabled: true, path: '/mcp' }, keyPresent: true });
  assert.equal(requests, 1);
});

test('a failed onboarding read is an error, not "off" or "no key"', async () => {
  globalThis.fetch = (async () => new Response('down', { status: 500 })) as typeof fetch;
  await assert.rejects(fetchConnectInfo(), /down/);
});
