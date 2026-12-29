/** Drill-down over the flat `/api/repos/tree` lists. Pure. */
import type { RepoFileEntry, RepoFolderEntry, RepoSummary, RepoTree } from './types';

export type Named<T> = T & { name: string };

export interface FolderListing {
  folders: Named<RepoFolderEntry>[];
  files: Named<RepoFileEntry>[];
}

function childrenOf<T extends { path: string }>(rows: readonly T[], dir: string): Named<T>[] {
  const prefix = dir ? `${dir}/` : '';
  return rows
    .filter((row) => row.path.startsWith(prefix) && !row.path.slice(prefix.length).includes('/'))
    .map((row) => ({ ...row, name: row.path.slice(prefix.length) }))
    .sort((a, b) => a.name.localeCompare(b.name));
}

/** Immediate children of `dir` (`''` is the repo root). */
export function listFolder(tree: RepoTree, dir: string): FolderListing {
  return { folders: childrenOf(tree.folders, dir), files: childrenOf(tree.files, dir) };
}

export function breadcrumbs(dir: string): { name: string; path: string }[] {
  if (!dir) return [];
  const parts = dir.split('/');
  return parts.map((name, i) => ({ name, path: parts.slice(0, i + 1).join('/') }));
}

/** The repo with the most files, or `null` when nothing is indexed. */
export function defaultRepo(repos: readonly RepoSummary[]): string | null {
  let best: RepoSummary | null = null;
  for (const r of repos) if (!best || r.files > best.files) best = r;
  return best?.repo ?? null;
}
