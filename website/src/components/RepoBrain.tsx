import { useEffect, useRef, useState } from 'react';
import { BrainView } from '../brain/BrainView';
import { fetchGraph, errorText, fetchHeyPresence, loadRepoCounts, type HeyPresence } from '../api';
import { claimsForRepo, formatClaim } from '../claims';
import type { Atom } from '../types';

const dbg = (...args: unknown[]) => console.debug('[kurultai:repo-brain]', ...args);

const NO_REPOS = 'No repositories indexed. This list shows only the source named "repos"; code indexed under another source name stays on the main brain.';

export function RepoStrip({ repos, error }: { repos: { name: string; count: number }[]; error?: string | null }) {
  const [presence, setPresence] = useState<HeyPresence[]>([]);

  useEffect(() => {
    let alive = true;
    const load = () => {
      fetchHeyPresence(80)
        .then((rows) => {
          if (alive) setPresence(rows);
        })
        .catch(() => {
          if (alive) setPresence([]);
        });
    };
    load();
    const id = window.setInterval(load, 20000);
    return () => {
      alive = false;
      window.clearInterval(id);
    };
  }, []);

  return (
    <section className="repo-strip chrome-strip" aria-label="Code repositories">
      <hr className="repo-strip-rule" />
      <div className="repo-strip-head">
        <h2>Repos <span className="beta-badge">beta</span></h2>
        <p>Code lattices — kept off the main brain. Agent WIP claims from the Hey board show under each repo.</p>
      </div>
      {error && <p className="repo-strip-empty" role="alert">Could not load repositories: {error}</p>}
      {repos.length === 0 ? (
        !error && <p className="repo-strip-empty">{NO_REPOS}</p>
      ) : (
        <div className="repo-grid">
          {repos.map(({ name, count }) => {
            const claims = claimsForRepo(name, presence);
            return (
              <a key={name} href={`#/repo/${encodeURIComponent(name)}`} className="repo-card">
                <strong>{name}</strong>
                <span>{count} memories</span>
                {claims.length ? (
                  <span className="repo-claims" title={claims.map((c) => c.content_preview).join('\n')}>
                    {claims.map(formatClaim).join(' · ')}
                  </span>
                ) : null}
              </a>
            );
          })}
        </div>
      )}
    </section>
  );
}

export function RepoBrainPage() {
  const hash = window.location.hash;
  const repoName = hash.startsWith('#/repo/') ? decodeURIComponent(hash.slice(7)) : null;

  if (repoName) return <RepoBrainView repo={repoName} />;
  return <RepoListPage />;
}

function RepoListPage() {
  const [repos, setRepos] = useState<{ name: string; count: number }[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    loadRepoCounts().then((counts) => {
      setRepos(counts);
      setLoading(false);
    }).catch((e) => {
      setError(errorText(e));
      setLoading(false);
    });
  }, []);

  return (
    <div className="repo-list-page">
      <div className="repo-list-header">
        <a href="#/" className="back-link">← brain</a>
        <h2>Repo Brains <span className="beta-badge">beta</span></h2>
        <p className="repo-list-sub">Git repositories only. Notes, pond, and dayflow stay on the main brain.</p>
      </div>
      {loading && <p className="repo-list-loading">Loading repositories…</p>}
      {error && <p className="repo-strip-empty" role="alert">Could not load repositories: {error}</p>}
      {!loading && !error && repos.length === 0 && (
        <p className="repo-strip-empty">{NO_REPOS}</p>
      )}
      <div className="repo-grid">
        {repos.map(({ name, count }) => (
          <a key={name} href={`#/repo/${encodeURIComponent(name)}`} className="repo-card">
            <strong>{name}</strong>
            <span>{count} memories</span>
          </a>
        ))}
      </div>
    </div>
  );
}

function RepoBrainView({ repo }: { repo: string }) {
  const hostRef = useRef<HTMLDivElement>(null);
  const brainRef = useRef<BrainView | null>(null);
  const [status, setStatus] = useState(`Loading ${repo}…`);
  const [selected, setSelected] = useState<Atom | null>(null);

  useEffect(() => {
    if (!hostRef.current) return;
    dbg('RepoBrainView init for', repo);
    const brain = new BrainView(hostRef.current, {
      theme: 'dark',
      reducedMotion: window.matchMedia('(prefers-reduced-motion: reduce)').matches,
      onHoverAtom: (atom) => setSelected(atom),
      onSelectAtom: (atom) => setSelected(atom),
      onClearHover: () => {},
      onZoomOut: () => {},
      onReady: () => {
        dbg('ready');
        fetchGraph({ limit: 20000, source: 'repos' }).then((all) => {
          const atoms = all.filter((a) => a.source_id.startsWith(`${repo}/`));
          dbg(`${atoms.length} atoms for repo ${repo}`);
          setStatus(`${atoms.length} memories`);
          const links = buildLinks(atoms);
          brain.setData(atoms, links);
        }).catch((e) => { setStatus('Failed to load'); dbg('error', e); });
      },
      onError: (msg) => { setStatus('WebGL error'); console.error('[RepoBrain]', msg); },
    });
    brainRef.current = brain;
    return () => { brain.dispose(); brainRef.current = null; };
  }, [repo]);

  return (
    <div className="repo-brain-page">
      <div className="repo-brain-topbar">
        <a href="#/repos" className="back-link">← repos</a>
        <span className="repo-brain-title">{repo} <span className="beta-badge">beta</span></span>
        <span className="repo-brain-count">{status}</span>
      </div>
      <div className="repo-brain-canvas theme-dark" ref={hostRef} />
      {selected && (
        <div className="repo-brain-inspector">
          <strong>{selected.title}</strong>
          <span>{selected.source_id}</span>
          <span>{selected.tags.join(', ')}</span>
        </div>
      )}
    </div>
  );
}

function buildLinks(atoms: Atom[]) {
  const tagIndex = new Map<string, string[]>();
  atoms.forEach((a) => a.tags.forEach((t) => {
    const list = tagIndex.get(t) ?? [];
    list.push(a.id);
    tagIndex.set(t, list);
  }));
  const seen = new Set<string>();
  const links: { a: string; b: string; strength: number }[] = [];
  tagIndex.forEach((ids) => {
    const limit = Math.min(ids.length, 30);
    for (let i = 0; i < limit; i++) {
      for (let j = i + 1; j < limit; j++) {
        const key = ids[i] < ids[j] ? `${ids[i]}:${ids[j]}` : `${ids[j]}:${ids[i]}`;
        if (!seen.has(key)) { seen.add(key); links.push({ a: ids[i], b: ids[j], strength: 1 }); }
      }
    }
  });
  return links;
}
