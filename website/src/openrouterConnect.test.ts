import { test } from 'node:test';
import assert from 'node:assert/strict';
import { finishConnectIfReturning } from './openrouterConnect.ts';

test('an exchange that yields no key posts nothing to the daemon', async () => {
  const posted: string[] = [];
  const memory = { getItem: () => 'verifier', setItem: () => {}, removeItem: () => {} };
  Object.assign(globalThis, {
    window: {
      location: { search: '?or_connect=1&code=abc', href: 'http://localhost/ui/?or_connect=1&code=abc', origin: 'http://localhost' },
      history: { replaceState: () => {} },
    },
    sessionStorage: memory,
    localStorage: memory,
  });
  globalThis.fetch = (async (input: Request | string) => {
    const url = typeof input === 'string' ? input : input.url;
    if (url.includes('/api/openrouter/key')) posted.push(url);
    return new Response(JSON.stringify({ key: '', user_id: null }), { headers: { 'Content-Type': 'application/json' } });
  }) as typeof fetch;

  const result = await finishConnectIfReturning();
  assert.deepEqual(posted, []);
  assert.deepEqual(result, { kind: 'error', message: 'OpenRouter returned no key. Nothing was changed.' });
});
