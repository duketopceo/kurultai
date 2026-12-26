import { useReducer, useEffect, useCallback, useRef, useState } from 'react';
import { reducer, initialState, AppContext } from './state';
import { fetchStatus, fetchGraph, fetchOntology, loadRepoCounts, errorText } from './api';
import { safeGet, safeSet, savedLoadTier } from './storage';
import { filterSince } from './since';
import { TopBar } from './components/TopBar';
import { BrainStage, BrainStageHandle } from './components/BrainStage';
import { CommandStrip } from './components/CommandStrip';
import { ActivityPanel } from './components/ActivityPanel';
import { InspectorPanel } from './components/InspectorPanel';
import { AskPanel } from './components/AskPanel';
import { StatsPanel } from './components/StatsPanel';
import { HeyPanel } from './components/HeyPanel';
import { ProposalsPanel } from './components/ProposalsPanel';
import { RepoStrip } from './components/RepoBrain';
import { CommandRail, type RailTab } from './components/CommandRail';
import { MissionControl, type MissionTab } from './components/MissionControl';
import { SettingsPanel } from './components/SettingsPanel';
import { LogsPanel } from './components/LogsPanel';
import type { Atom, LayoutMode, LoadTier, OntologyResponse } from './types';
import { LOAD_TIER_CAPS } from './types';
import { initPerf, perfTierOf, reportPerf, setPerfTier } from './perf';

const dbg = (...args: unknown[]) => console.debug('[kurultai:app]', ...args);

function initialTheme(): string {
  if (typeof window === 'undefined') return 'dark';
  const saved = safeGet('kurultai-theme');
  if (saved === 'light' || saved === 'dark') return saved;
  return window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
}

export function App() {
  const [state, dispatch] = useReducer(reducer, initialState);
  const [selected, setSelected] = useState<Atom | null>(null);
  const [live, setLive] = useState(true);
  const [loadMsg, setLoadMsg] = useState('Loading memories…');
  const [codeRepos, setCodeRepos] = useState<{ name: string; count: number }[]>([]);
  const [codeReposError, setCodeReposError] = useState<string | null>(null);
  const [loadTier, setLoadTier] = useState<LoadTier>(savedLoadTier);
  const [layout, setLayout] = useState<LayoutMode>(initialState.layout);
  const [theme, setTheme] = useState(initialTheme);
  const [rightTab, setRightTab] = useState<RailTab>('hey');
  const [missionTab, setMissionTab] = useState<MissionTab>('pulse');
  const [ontology, setOntology] = useState<OntologyResponse>({ ok: true, entities: [], links: [] });
  const graphAbortRef = useRef<AbortController | null>(null);
  const statusAbortRef = useRef<AbortController | null>(null);
  const brainRef = useRef<BrainStageHandle | null>(null);

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    safeSet('kurultai-theme', theme);
  }, [theme]);

  const filteredAtoms = useCallback(
    () => filterSince(state.atoms, state.since),
    [state.atoms, state.since],
  );

  const loadAtoms = useCallback(async (tier: LoadTier = loadTier) => {
    graphAbortRef.current?.abort();
    const ac = new AbortController();
    graphAbortRef.current = ac;
    try {
      dbg('fetchGraph start, tier:', tier);
      setLoadMsg(`Loading ${tier}…`);
      const t0 = performance.now();
      const cap = LOAD_TIER_CAPS[tier];
      const [brainAtoms, repoList, onto] = await Promise.all([
        fetchGraph({ limit: cap, excludeSource: 'repos' }, ac.signal),
        loadRepoCounts(ac.signal).then(
          (repos) => ({ repos, error: null }),
          (e) => ({ repos: null, error: errorText(e) }),
        ),
        fetchOntology(ac.signal).catch(() => ({ ok: true, entities: [], links: [] })),
      ]);
      if (!ac.signal.aborted) setOntology(onto);
      if (!ac.signal.aborted) {
        if (repoList.repos) setCodeRepos(repoList.repos);
        setCodeReposError(repoList.error);
      }
      const atoms = brainAtoms.slice(0, cap);
      const elapsed = performance.now() - t0;
      dbg(`fetchGraph done: ${atoms.length} cortex + ${repoList.repos?.length ?? 0} repos in ${elapsed.toFixed(0)}ms (tier: ${tier})`);
      reportPerf('tier_load_ms', elapsed, perfTierOf(tier));
      setLoadMsg(`${atoms.length} memories · ${tier}`);
      dispatch({ type: 'SET_ATOMS', atoms, total: brainAtoms.length });
    } catch (e) {
      if ((e as Error)?.name !== 'AbortError') {
        dbg('fetchGraph error:', e);
        setLoadMsg('Failed to load memories — check daemon');
      }
    }
  }, [loadTier]);

  useEffect(() => {
    let alive = true;
    const poll = async () => {
      while (alive) {
        try {
          statusAbortRef.current?.abort();
          const ac = new AbortController();
          statusAbortRef.current = ac;
          const status = await fetchStatus(ac.signal);
          dispatch({ type: 'SET_DAEMON', ok: status.ok, version: status.version });
        } catch { /* ignore */ }
        await new Promise((r) => setTimeout(r, 8000));
      }
    };
    poll();
    return () => {
      alive = false;
      statusAbortRef.current?.abort();
      graphAbortRef.current?.abort();
    };
  }, []);

  useEffect(() => { initPerf(); }, []);
  useEffect(() => { setPerfTier(perfTierOf(loadTier)); loadAtoms(loadTier); }, [loadTier]);

  const handleLayoutChange = (mode: LayoutMode) => {
    setLayout(mode);
    dispatch({ type: 'SET_LAYOUT', layout: mode });
    safeSet('kurultai-layout', mode);
  };

  const handleLoadTier = (tier: LoadTier) => {
    setLoadTier(tier);
    safeSet('kurultai-load-tier', tier);
  };

  const handleSince = (since: number) => {
    dispatch({ type: 'SET_SINCE', since });
  };

  const handleSelectAndFocus = (atom: Atom) => {
    setSelected(atom);
    brainRef.current?.focusAtom(atom);
  };

  const handleRandom = () => brainRef.current?.randomConnection();

  const visible = filteredAtoms();
  const renderCap = LOAD_TIER_CAPS[loadTier];

  const caption = (() => {
    if (layout === 'ontology') {
      const classes = ontology.entities.filter((e) => e.kind === 'class').length;
      const instances = ontology.entities.filter((e) => e.kind === 'instance').length;
      if (instances === 0) {
        return classes > 0
          ? 'Ontology scaffold ready — select a memory, then Promote in the inspector'
          : 'Ontology empty — select a memory and Promote in the inspector';
      }
      return `${classes} classes · ${instances} instances · expand a class in ontology mode`;
    }
    const shown = Math.min(visible.length, renderCap);
    const total = Math.max(state.atomTotal, state.atoms.length);
    if (total === 0) return '0 memories — kurultai init --docs · then index --full';
    if (total > shown) return `${shown} of ${total} memories · ${loadTier} · hover to trace`;
    return `${shown} memories · ${loadTier} · hover to trace connections`;
  })();

  const handleOntologyChanged = useCallback((onto: OntologyResponse) => setOntology(onto), []);

  return (
    <AppContext.Provider value={{ state, dispatch }}>
      <a className="skip-link" href="#workspace">Skip to workspace</a>
      <TopBar daemonOk={state.daemonOk} daemonVersion={state.daemonVersion} />
      <main id="workspace" className="workspace">
        <div className="top-pill">
          <CommandStrip
            layout={layout}
            loadTier={loadTier}
            atomTotal={state.atomTotal}
            atomsLoaded={state.atoms.length}
            onLayoutChange={handleLayoutChange}
            onLoadTier={handleLoadTier}
            onSince={handleSince}
            onSelectAtom={handleSelectAndFocus}
            onRandom={handleRandom}
          />
        </div>
        <section id="brain" className="brain-hero theme-dark" aria-label="Brain visualization">
          <BrainStage
            ref={brainRef}
            atoms={visible}
            renderCap={renderCap}
            layout={layout}
            ontology={ontology}
            atomTotal={state.atomTotal}
            onSelect={setSelected}
            onHover={(atom) => { if (atom) setSelected(atom); }}
            onOntologyChanged={handleOntologyChanged}
            caption={caption}
          />
        </section>
        {selected && (
          <aside className="floating-inspector" aria-label="Node inspector">
            <button className="floating-inspector-close" type="button" onClick={() => setSelected(null)} aria-label="Close inspector">×</button>
            <InspectorPanel atom={selected} allAtoms={visible} onOntologyChanged={handleOntologyChanged} />
          </aside>
        )}
        <CommandRail
          active={rightTab}
          onChange={setRightTab}
          daemonOk={state.daemonOk}
          daemonVersion={state.daemonVersion}
        >
          {{
            hey: <HeyPanel />,
            repos: <RepoStrip repos={codeRepos} error={codeReposError} />,
            logs: <LogsPanel />,
            settings: (
              <SettingsPanel
                theme={theme}
                onTheme={setTheme}
                loadTier={loadTier}
                onLoadTier={handleLoadTier}
                layout={layout}
                onLayout={handleLayoutChange}
              />
            ),
          }}
        </CommandRail>
        <MissionControl active={missionTab} onChange={setMissionTab}>
          {{
            pulse: <ActivityPanel live={live} onLiveToggle={setLive} />,
            focus: <StatsPanel atoms={visible} atomTotal={state.atomTotal} />,
            synthesize: <AskPanel />,
            ask: <ProposalsPanel onOntologyChanged={handleOntologyChanged} />,
          }}
        </MissionControl>
      </main>
      <footer className="footer">Kurultai — your knowledge remains yours.</footer>
    </AppContext.Provider>
  );
}
