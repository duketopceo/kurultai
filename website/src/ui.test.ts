import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { citationTarget, confidenceLabel } from './answer.ts';
import { memoryTierLabel } from './memoryTier.ts';
import { breadcrumbs, listFolder } from './repoTree.ts';
import { isTextEntry } from './textEntry.ts';

describe('memoryTierLabel', () => {
  it('passes real tiers and never invents one', () => {
    assert.equal(memoryTierLabel('hot'), 'hot');
    assert.equal(memoryTierLabel('cold'), 'cold');
    assert.equal(memoryTierLabel(undefined), 'unknown');
    assert.equal(memoryTierLabel('trusted'), 'unknown');
  });
});

describe('citationTarget', () => {
  const base = { source: 's', source_id: 'x', title: 't', excerpt: '' };
  it('opens atoms by id and web hits by url', () => {
    assert.deepEqual(citationTarget({ ...base, atom_id: 'a1' }), { kind: 'atom', id: 'a1' });
    assert.deepEqual(citationTarget({ ...base, url: 'https://example.test/p' }), { kind: 'url', href: 'https://example.test/p' });
  });
  it('never links a non-http url', () => {
    assert.deepEqual(citationTarget({ ...base, url: 'javascript:alert(1)' }), { kind: 'none' });
    assert.deepEqual(citationTarget(base), { kind: 'none' });
  });
  it('labels confidence as a bounded percentage', () => {
    assert.equal(confidenceLabel(0.456), '46%');
    assert.equal(confidenceLabel(3), '100%');
    assert.equal(confidenceLabel(Number.NaN), 'unknown');
  });
});

describe('repo tree', () => {
  const file = (path: string) => ({ path, chunks: 1, bytes: 1, quarantined: 0, last_indexed: null });
  const tree = {
    repo: 'o/n',
    folders: [{ path: 'src/deep', files: 1 }, { path: 'src', files: 2 }, { path: 'docs', files: 1 }],
    files: [file('README.md'), file('src/z.rs'), file('src/deep/a.rs'), file('docs/x.md'), file('src-other.txt')],
  };
  it('lists only immediate children, sorted by name', () => {
    const root = listFolder(tree, '');
    assert.deepEqual(root.folders.map((f) => [f.name, f.files]), [['docs', 1], ['src', 2]]);
    assert.deepEqual(root.files.map((f) => f.name), ['README.md', 'src-other.txt']);
    const src = listFolder(tree, 'src');
    assert.deepEqual(src.folders.map((f) => f.path), ['src/deep']);
    assert.deepEqual(src.files.map((f) => f.name), ['z.rs']);
  });
  it('returns nothing for a folder that does not exist', () => {
    assert.deepEqual(listFolder(tree, 'nope'), { folders: [], files: [] });
  });
  it('builds breadcrumbs from the root', () => {
    assert.deepEqual(breadcrumbs(''), []);
    assert.deepEqual(breadcrumbs('src/deep'), [{ name: 'src', path: 'src' }, { name: 'deep', path: 'src/deep' }]);
  });
});

describe('isTextEntry', () => {
  it('is true only where Escape belongs to the field', () => {
    assert.equal(isTextEntry({ tagName: 'TEXTAREA' }), true);
    assert.equal(isTextEntry({ tagName: 'INPUT', type: 'search' }), true);
    assert.equal(isTextEntry({ tagName: 'DIV', isContentEditable: true }), true);
    assert.equal(isTextEntry({ tagName: 'SELECT' }), true);
    assert.equal(isTextEntry({ tagName: 'INPUT', type: 'checkbox' }), false);
    assert.equal(isTextEntry({ tagName: 'BUTTON' }), false);
    assert.equal(isTextEntry(null), false);
  });
});
