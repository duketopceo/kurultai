import { test } from 'node:test';
import assert from 'node:assert/strict';
import { parseRepoList, resolveApiOrigin, revokes, tokenSnippets, urlSnippets } from './agentConnect.ts';

test('the configured agent URL wins over the page origin', () => {
  assert.equal(resolveApiOrigin('https://api.example.test/', 'https://ui.example.test'), 'https://api.example.test');
  assert.equal(resolveApiOrigin(null, 'http://127.0.0.1:8421'), 'http://127.0.0.1:8421');
});

test('connect-by-URL snippets carry no credential', () => {
  const s = urlSnippets('kurultai', 'https://api.example.test/mcp');
  assert.doesNotMatch(s.claude + s.json, /Bearer|Authorization/);
});

test('shell snippets read the token from the environment', () => {
  const s = tokenSnippets({ lane: 'personal', codename: 'codex', seat: 'a', mcpUrl: 'https://x.test/mcp' });
  assert.match(s.omaseal, /"\$KURULTAI_TOKEN"/);
  assert.match(s.claude, /Bearer \$KURULTAI_TOKEN/);
});

test('repo lists split on lines and commas', () => {
  assert.deepEqual(parseRepoList(' a/b,\n c/d\n\n'), ['a/b', 'c/d']);
});

test('only the revoked seat loses its shown token', () => {
  const minted = { codename: 'codex', instance_id: 'a' };
  assert.equal(revokes(minted, 'codex', 'a'), true);
  assert.equal(revokes(minted, 'codex'), true);
  assert.equal(revokes(minted, 'codex', 'b'), false);
  assert.equal(revokes(minted, 'devin'), false);
});
