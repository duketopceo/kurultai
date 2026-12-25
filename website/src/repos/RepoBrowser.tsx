/** Repos view: pick a repo, walk its folders, open a file's chunks in Inspect. */
import { useCallback, useEffect, useState, type DependencyList, type ReactNode } from 'react';
import { fetchRepoFile, fetchRepoTree, fetchRepos, loadErrorText } from '../api';
import { breadcrumbs, defaultRepo, listFolder } from '../repoTree';

type Load<T> =
  | { status: 'loading' }
  | { status: 'error'; error: string }
  | { status: 'ready'; data: T };

/** `null` load means nothing is selected yet. */
function useLoad<T>(load: ((signal: AbortSignal) => Promise<T>) | null, deps: DependencyList) {
  const [attempt, setAttempt] = useState(0);
  const [state, setState] = useState<Load<T>>({ status: 'loading' });
  useEffect(() => {
    if (!load) return;
    const ac = new AbortController();
    setState({ status: 'loading' });
    load(ac.signal).then(
      (data) => { if (!ac.signal.aborted) setState({ status: 'ready', data }); },
      (e) => { if (!ac.signal.aborted) setState({ status: 'error', error: loadErrorText(e, 'The repo browser') }); },
    );
    return () => ac.abort();
    // `load` is rebuilt every render; `deps` says when its inputs change.
  }, [...deps, attempt]);
  const retry = useCallback(() => setAttempt((n) => n + 1), []);
  return { state, retry };
}

function Loaded<T>({ load, retry, what, children }: {
  load: Load<T>;
  retry: () => void;
  what: string;
  children: (data: T) => ReactNode;
}) {
  if (load.status === 'loading') return <p className="v2-meta" role="status">loading {what}</p>;
  if (load.status === 'error') {
    return (
      <p className="v2-err" role="alert">
        Could not load {what}: {load.error} <button type="button" onClick={retry}>retry</button>
      </p>
    );
  }
  return <>{children(load.data)}</>;
}

const when = (iso: string | null): string => {
  if (!iso) return 'never';
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleString();
};
const plural = (n: number, word: string): string => `${n.toLocaleString()} ${word}${n === 1 ? '' : 's'}`;

export function RepoBrowser({ onOpenAtom }: { onOpenAtom: (id: string, title: string) => void }) {
  const [picked, setPicked] = useState<string | null>(null);
  const [dir, setDir] = useState('');
  const [file, setFile] = useState<string | null>(null);

  const list = useLoad((signal) => fetchRepos(signal), []);
  const repos = list.state.status === 'ready' ? list.state.data.repos : [];
  const repo = picked ?? defaultRepo(repos);
  const tree = useLoad(repo ? (signal) => fetchRepoTree(repo, signal) : null, [repo]);
  const path = repo && file ? `${repo}/${file}` : null;
  const chunks = useLoad(path ? (signal) => fetchRepoFile(path, signal) : null, [path]);

  const openDir = (next: string) => { setDir(next); setFile(null); };

  return (
    <div className="v2-repos" aria-label="Repos">
      <Loaded load={list.state} retry={list.retry} what="repos">
        {(data) => data.repos.length === 0 ? (
          <p className="v2-meta">No repos indexed. Enable a repo source and run an index.</p>
        ) : (
          <>
            <header>
              <strong>Repos</strong>
              <select
                aria-label="Repository"
                value={repo ?? ''}
                onChange={(e) => { setPicked(e.target.value); openDir(''); }}
              >
                {data.repos.map((r) => <option key={r.repo} value={r.repo}>{r.repo} ({plural(r.files, 'file')})</option>)}
              </select>
              <span className="v2-meta">
                {plural(data.repos.length, 'repo')} · last indexed {when(data.last_indexed)}
              </span>
            </header>
            <nav className="v2-crumbs" aria-label="Folder path">
              <button type="button" onClick={() => openDir('')}>{repo}</button>
              {breadcrumbs(dir).map((c) => (
                <button key={c.path} type="button" onClick={() => openDir(c.path)}>{c.name}</button>
              ))}
            </nav>
            <div className="v2-repo-columns">
              <Loaded load={tree.state} retry={tree.retry} what="files">
                {(t) => {
                  const listing = listFolder(t, dir);
                  return listing.folders.length + listing.files.length === 0 ? (
                    <p className="v2-meta">No files here.</p>
                  ) : (
                    <ul className="v2-repo-list" aria-label="Folder contents">
                      {listing.folders.map((f) => (
                        <li key={`d:${f.path}`}>
                          <button type="button" onClick={() => openDir(f.path)}>
                            <span>{f.name}/</span>
                            <span className="v2-meta">{plural(f.files, 'file')}</span>
                          </button>
                        </li>
                      ))}
                      {listing.files.map((f) => (
                        <li key={`f:${f.path}`}>
                          <button type="button" aria-pressed={file === f.path} onClick={() => setFile(f.path)}>
                            <span>{f.name}</span>
                            <span className="v2-meta">
                              {plural(f.chunks, 'chunk')}{f.quarantined > 0 ? ` · ${f.quarantined} quarantined` : ''}
                            </span>
                          </button>
                        </li>
                      ))}
                    </ul>
                  );
                }}
              </Loaded>
              {file && (
                <section className="v2-repo-file" aria-label="File chunks">
                  <strong className="v2-wrap">{file}</strong>
                  <Loaded load={chunks.state} retry={chunks.retry} what="chunks">
                    {(f) => f.chunks.length === 0 ? (
                      <p className="v2-meta">No chunks are indexed for this file.</p>
                    ) : (
                      <ul className="v2-repo-list">
                        {f.chunks.map((c) => (
                          <li key={c.id}>
                            <button type="button" onClick={() => onOpenAtom(c.id, c.title)}>
                              <span>chunk {c.chunk} · {c.title}</span>
                              <span className="v2-meta">{c.trust_lane} · {when(c.indexed_at)}</span>
                            </button>
                          </li>
                        ))}
                      </ul>
                    )}
                  </Loaded>
                </section>
              )}
            </div>
          </>
        )}
      </Loaded>
    </div>
  );
}
