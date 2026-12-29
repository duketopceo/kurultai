import { beforeEach, describe, it } from 'node:test';
import assert from 'node:assert/strict';
import * as api from './api.ts';
import { postKey } from './openrouterConnect.ts';
import { applyToken, authHeaders, TOKEN_INVALID_EVENT, TOKEN_KEY } from './auth.ts';

const storage = new Map<string, string>();
let invalidEvents = 0;
const windowStub = new EventTarget();
windowStub.addEventListener(TOKEN_INVALID_EVENT, () => { invalidEvents += 1; });
Object.assign(globalThis, {
  window: windowStub,
  localStorage: {
    getItem: (k: string) => storage.get(k) ?? null,
    setItem: (k: string, v: string) => { storage.set(k, v); },
    removeItem: (k: string) => { storage.delete(k); },
  },
});
console.debug = () => undefined;

let calls: { url: string; init?: RequestInit }[] = [];
function reply(status: number, body: unknown): void {
  globalThis.fetch = (async (url: string, init?: RequestInit) => {
    calls.push({ url: String(url), init });
    return new Response(typeof body === 'string' ? body : JSON.stringify(body), { status });
  }) as typeof fetch;
}

beforeEach(() => {
  calls = [];
  invalidEvents = 0;
  storage.set(TOKEN_KEY, 'stored-token');
});

describe('response shapes', () => {
  it('reads activity as {next_seq, events} from a cursor', async () => {
    const event = { seq: 4, ts_unix: 1, tool: 'search', query: 'q', atom_ids: ['a'] };
    reply(200, { next_seq: 5, events: [event] });
    const page = await api.fetchActivity(4);
    assert.deepEqual(page, { next_seq: 5, events: [event] });
    assert.equal(calls[0].url, '/api/activity?since=4');
  });

  it('returns the whole answer object from ask', async () => {
    const answer = { question: 'q', answer: 'text', citations: [], confidence: 0.4, synthesizer: 'extractive' };
    reply(200, answer);
    assert.deepEqual(await api.askBrain('q'), answer);
  });

  it('reads one full atom by encoded id', async () => {
    reply(200, { id: 'a/b', content: 'body', memory_tier: 'hot' });
    assert.equal((await api.fetchAtom('a/b')).content, 'body');
    assert.equal(calls[0].url, '/api/atoms/a%2Fb');
  });

  it('asks the repo endpoints with encoded parameters', async () => {
    reply(200, { repos: [], last_indexed: null });
    await api.fetchRepos();
    reply(200, { repo: 'o/n', folders: [], files: [] });
    await api.fetchRepoTree('o/n');
    reply(200, { repo: 'o/n', path: 'o/n/a b', chunks: [] });
    await api.fetchRepoFile('o/n/a b');
    assert.deepEqual(calls.map((c) => c.url), ['/api/repos', '/api/repos/tree?repo=o%2Fn', '/api/repos/file?path=o%2Fn%2Fa+b']);
  });

  it('keeps each listed atom memory tier, and leaves it unset when absent', async () => {
    reply(200, [{ atom: { id: 'a' }, memory_tier: 'cold' }, { atom: { id: 'b' } }]);
    const atoms = await api.fetchAtoms(2);
    assert.deepEqual(atoms.map((a) => a.memory_tier), ['cold', undefined]);
  });

  it('passes the source filter to the store browse', async () => {
    reply(200, { ok: true, table: 'atoms', count: 0, total: 9, sources: ['repos'], rows: [] });
    const page = await api.fetchDbTable('atoms', { source: 'repos', tier: 'hot' });
    assert.equal(page.total, 9);
    assert.match(calls[0].url, /source=repos/);
    assert.match(calls[0].url, /tier=hot/);
  });
});

describe('failures reject', () => {
  it('never resolves a non-OK response to an empty list', async () => {
    reply(500, { ok: false, error: 'boom' });
    for (const call of [
      () => api.fetchAtoms(5),
      () => api.searchAtoms('q'),
      () => api.fetchHeyThreads(),
      () => api.fetchHeyMessages('t'),
      () => api.fetchHeyPresence(),
      () => api.fetchAgents(),
      () => api.fetchOntologyProposals(),
      () => api.fetchRepos(),
    ]) await assert.rejects(call, /boom/);
  });

  it('rejects an OK response with the wrong shape instead of coercing it', async () => {
    reply(200, { unexpected: true });
    for (const call of [
      () => api.fetchAtoms(5),
      () => api.searchAtoms('q'),
      () => api.fetchHeyThreads(),
      () => api.fetchHeyMessages('t'),
      () => api.fetchHeyPresence(),
      () => api.fetchAgents(),
      () => api.fetchActivity(),
      () => api.fetchRepos(),
      () => api.fetchOntology(),
      () => api.fetchGraph(),
    ]) await assert.rejects(call, /unexpected response/);
  });

  it('keeps the status code so a page can show "unsupported on this hub"', async () => {
    reply(501, { ok: false, error: 'repo index not supported on this store' });
    await assert.rejects(api.fetchRepos(), (e: { status?: number }) => e.status === 501);
  });
});

describe('legacy repo counts', () => {
  for (const status of [403, 404, 501]) {
    it(`counts repos atoms from the graph when /api/repos answers ${status}`, async () => {
      const real = globalThis.fetch;
      const urls: string[] = [];
      globalThis.fetch = (async (url: string) => {
        urls.push(String(url));
        const graph = String(url).startsWith('/api/graph');
        const node = (id: string) => ({ id, source: 'repos', source_id: `acme/widgets/${id}.rs` });
        return new Response(JSON.stringify(graph ? { nodes: [node('a'), node('b')] } : { error: 'no' }), { status: graph ? 200 : status });
      }) as typeof fetch;
      try {
        assert.deepEqual(await api.loadRepoCounts(), [{ name: 'acme/widgets', count: 2 }]);
        assert.deepEqual(urls, ['/api/repos', '/api/graph?limit=8000&source=repos']);
      } finally {
        globalThis.fetch = real;
      }
    });
  }

  it('rejects on any other failure instead of showing an empty list', async () => {
    reply(500, { ok: false, error: 'boom' });
    await assert.rejects(api.loadRepoCounts(), /boom/);
  });
});

describe('auth refusals', () => {
  for (const status of [401, 403, 503]) {
    it(`leaves the stored token on a read_only ${status}`, async () => {
      reply(status, { ok: false, error: 'read_only', message: 'read-only: admin sign-in needed' });
      await assert.rejects(api.postHeyMessage('t', 'hi'), /admin sign-in needed/);
      assert.equal(storage.get(TOKEN_KEY), 'stored-token');
      assert.equal(invalidEvents, 0);
    });
  }

  it('leaves the stored token on a 403 that is not about the token', async () => {
    reply(403, 'not the message author');
    await assert.rejects(api.updateHeyMessage('m', 'x'), /not the message author/);
    assert.equal(storage.get(TOKEN_KEY), 'stored-token');
  });

  it('clears the token on a 401 unauthorized', async () => {
    reply(401, { ok: false, error: 'unauthorized' });
    await assert.rejects(api.fetchStatus());
    assert.equal(storage.get(TOKEN_KEY), undefined);
    assert.equal(invalidEvents, 1);
  });

  it('creates a thread through the threads endpoint', async () => {
    reply(200, { id: 'th1', name: 'n' });
    assert.equal((await api.createHeyThread('n')).id, 'th1');
    assert.equal(calls[0].url, '/api/hey/threads');
    assert.equal(calls[0].init?.method, 'POST');
  });
});

describe('write access', () => {
  it('takes can_post and can_write separately', () => {
    assert.deepEqual(api.writeAccess({ ok: true, can_write: false, can_post: true }), { canWrite: false, canPost: true });
    assert.deepEqual(api.writeAccess({ ok: true, can_write: true, can_post: false }), { canWrite: true, canPost: false });
  });

  it('treats a missing can_post as can_write, and a missing can_write as no', () => {
    assert.deepEqual(api.writeAccess({ ok: true, can_write: true }), { canWrite: true, canPost: true });
    assert.deepEqual(api.writeAccess({ ok: true }), { canWrite: false, canPost: false });
  });
});

describe('applyToken', () => {
  it('keeps an accepted token', async () => {
    reply(200, { ok: true });
    await applyToken('new-token');
    assert.equal(storage.get(TOKEN_KEY), 'new-token');
  });

  for (const status of [401, 403, 500]) {
    it(`restores the previous token when the check answers ${status}`, async () => {
      reply(status, { ok: false });
      await assert.rejects(applyToken('bad-token'));
      assert.equal(storage.get(TOKEN_KEY), 'stored-token');
    });
  }

  it('restores the previous token on a network error', async () => {
    globalThis.fetch = (async () => { throw new TypeError('fetch failed'); }) as typeof fetch;
    await assert.rejects(applyToken('bad-token'), /fetch failed/);
    assert.equal(storage.get(TOKEN_KEY), 'stored-token');
  });

  it('leaves no token behind when there was none before', async () => {
    storage.delete(TOKEN_KEY);
    reply(401, { ok: false });
    await assert.rejects(applyToken('bad-token'), /token rejected/);
    assert.equal(storage.get(TOKEN_KEY), undefined);
  });
});

describe('request headers', () => {
  const sent = () => new Headers(calls[0].init?.headers);

  it('openFile sends the open header alongside auth', async () => {
    reply(200, { ok: true });
    await api.openFile('/notes/a b.md');
    assert.equal(calls[0].url, '/api/open?file=%2Fnotes%2Fa%20b.md');
    assert.equal(sent().get('x-kurultai-open'), '1');
    assert.equal(sent().get('authorization'), 'Bearer stored-token');
    assert.equal(sent().get('accept'), 'application/json');
  });

  it('keeps the JSON content type on writes and adds no open header', async () => {
    reply(200, { question: 'q', answer: 'a', citations: [], confidence: 0, synthesizer: 'x' });
    await api.askBrain('q');
    assert.equal(sent().get('content-type'), 'application/json');
    assert.equal(sent().get('x-kurultai-open'), null);
  });
});

describe('a caller-supplied token', () => {
  it('replaces the stored one', () => {
    storage.set(TOKEN_KEY, 'stored');
    const sent = new Headers(authHeaders({ Authorization: 'Bearer admin' }));
    assert.equal(sent.get('Authorization'), 'Bearer admin');
    storage.clear();
  });
});

describe('a stored key that Settings refuses', () => {
  const auth = () => calls.map((c) => new Headers(c.init?.headers).get('authorization'));
  /** Refuses any Authorization header, as the gate does when Access is the sign-in. */
  function gate(refusal = 401): void {
    globalThis.fetch = (async (url: string, init?: RequestInit) => {
      calls.push({ url: String(url), init });
      const sent = new Headers(init?.headers).has('authorization');
      return new Response(JSON.stringify(sent ? { ok: false, error: 'read_only' } : { ok: true }), { status: sent ? refusal : 200 });
    }) as typeof fetch;
  }

  it('is left off on a second try, and kept in storage', async () => {
    gate();
    await api.patchSettings({ 'judge.enabled': true });
    assert.deepEqual(auth(), ['Bearer stored-token', null]);
    assert.equal(calls[1].init?.method, 'PATCH');
    assert.equal(new Headers(calls[1].init?.headers).get('content-type'), 'application/json');
    assert.equal(storage.get(TOKEN_KEY), 'stored-token');
  });

  it('is left off on a second try after a 403 as well', async () => {
    gate(403);
    await api.fetchSettings();
    assert.deepEqual(auth(), ['Bearer stored-token', null]);
  });

  it('does not retry a typed admin token', async () => {
    gate();
    await assert.rejects(api.fetchSettings('typed'));
    assert.deepEqual(auth(), ['Bearer typed']);
  });

  it('retries only once', async () => {
    reply(401, { ok: false, error: 'read_only' });
    await assert.rejects(api.fetchSettings());
    assert.equal(calls.length, 2);
  });

  it('also connects OpenRouter past a stored key', async () => {
    gate(403);
    assert.equal((await postKey('sk-or-v1-x')).status, 200);
    assert.deepEqual(auth(), ['Bearer stored-token', null]);
  });
});

describe('agent tokens', () => {
  it('send the admin token and forward an abort signal', async () => {
    const signal = new AbortController().signal;
    reply(200, {});
    await api.mintAgentToken('codex', 'a', 'admin', signal);
    reply(200, {});
    await api.revokeAgentToken('codex', 'a', false, 'admin', signal);
    for (const call of calls) {
      assert.equal(call.init?.signal, signal, call.url);
      assert.deepEqual(call.init?.headers && new Headers(call.init.headers).get('authorization'), 'Bearer admin');
    }
    assert.equal(calls.length, 2);
  });
});
