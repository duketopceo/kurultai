import { test } from 'node:test';
import assert from 'node:assert/strict';
import { defaultRepo, listFolder } from '../repoTree.ts';
import { ApiError, loadErrorText } from '../api.ts';
import type { RepoSummary, RepoTree } from '../types.ts';

const repo = (name: string, files: number): RepoSummary => ({
  repo: `o/${name}`, owner: 'o', name, files, chunks: files, quarantined: 0, last_indexed: null,
});
const file = (path: string) => ({ path, chunks: 1, bytes: 1, quarantined: 0, last_indexed: null });

test('the picker defaults to the repo with the most files', () => {
  assert.equal(defaultRepo([repo('small', 2), repo('big', 600), repo('mid', 30)]), 'o/big');
  assert.equal(defaultRepo([]), null);
});

test('a folder lists its own children with counts, folders and files apart, by name', () => {
  const tree: RepoTree = {
    repo: 'o/n',
    folders: [{ path: 'z', files: 0 }, { path: 'a/b', files: 1 }, { path: 'a', files: 2 }],
    files: [file('a/d.rs'), file('a/b/c.rs'), file('README.md')],
  };
  const root = listFolder(tree, '');
  assert.deepEqual(root.folders.map((f) => [f.name, f.files]), [['a', 2], ['z', 0]]);
  assert.deepEqual(root.files.map((f) => f.name), ['README.md']);
  const a = listFolder(tree, 'a');
  assert.deepEqual(a.folders.map((f) => [f.name, f.files]), [['b', 1]]);
  assert.deepEqual(a.files.map((f) => f.name), ['d.rs']);
});

test('every file of a very wide folder is listed', () => {
  const files = Array.from({ length: 600 }, (_, i) => file(`wide/f${i}.ts`));
  const listing = listFolder({ repo: 'o/n', folders: [{ path: 'wide', files: 600 }], files }, 'wide');
  assert.equal(listing.files.length, 600);
});

test('a 501 reads as unsupported, other failures keep their message', () => {
  assert.equal(loadErrorText(new ApiError('nope', 501), 'Store'), 'Store is not supported on this hub.');
  assert.equal(loadErrorText(new ApiError('boom', 500), 'Store'), 'boom');
  assert.equal(loadErrorText('raw', 'Store'), 'raw');
});
