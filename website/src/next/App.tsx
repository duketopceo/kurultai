// ui-next app shell — stitches design-lab winners onto the real api.ts facade.
// Plan docs/plans/2026-09-25-001 U4. No new backend surface: every adapter maps
// onto existing /api calls.

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import * as api from '../api';
import { useAuthMode } from '../auth';
import { describeProposal } from '../proposals';
import { buildClassTree, entitiesToClassInstances, mergeClassInstances } from '../ontologyUi';
import { BrainStage, type BrainStageHandle } from '../components/BrainStage';
import { laneBody, laneOf, withLane } from '../components/hey-kanban/kanbanMapping';
import { initPerf, perfTierOf, reportPerf, setPerfTier } from '../perf';
import {
  LOAD_TIER_CAPS,
  type Atom,
  type LoadTier,
  type OntologyResponse,
} from '../types';
import { UI_VERSION } from '../version';
import { brainVersion } from '../brain/v2/flag';
import { describeChain, type ChainStep } from '../brain/v2/why';
import { V2Shell } from './V2Shell';
import { connectStartRequested, fetchKeyPresent, fetchMcpInfo, type McpInfo, finishConnectIfReturning, startConnect } from '../openrouterConnect';
import { computeWhatsNew, readLastVisit, safeLocalStorage, writeLastVisit } from '../brain/v2/whatsNew';
import { RepoFloorplan } from '../repos/RepoFloorplan';
import { useMode32 } from '../brain/v2/mode32';
import { useReduceEffects, useTheme } from '../brain/v2/theme';

import { TopBar, CommandStrip, type NavKey, type SearchResult, type SearchState } from './gen/chrome/chrome';
import { BrainHero } from './gen/brain-hero/brain-hero';
import { Inspector, type Atom as InspectorAtom, type OntologyClass as InspectorClass } from './gen/inspector/inspector';
import WorkSurface, {
  type Loadable,
  type MemoryEvent,
  type PulseSnapshot,
  type OntologyClassTree,
  type Task,
  type TaskStatus,
} from './gen/worksurface/worksurface';
import { SettingsPanel, type AccessMode, type PresenceSeat } from './gen/settings-access/settings-access';

// Per-surface stylesheets (self-scoped classes — no global collisions).
import './gen/brain-hero/brain-hero.css';
import './gen/chrome/chrome.css';
import './gen/worksurface/worksurface.css';
import './gen/inspector/inspector.css';
import './gen/settings-access/settings-access.css';

type L<T> = Loadable<T>;
const loading: L<never> = { status: 'loading' };
const ready = <T,>(data: T): L<T> => ({ status: 'ready', data });
const failed = (e: unknown): L<never> => ({
  status: 'error',
  error: e instanceof Error ? e.message : String(e),
});

const LANE_TO_STATUS: Record<string, TaskStatus> = {
  inbox: 'queued',
  todo: 'queued',
  review: 'doing',
  doing: 'doing',
  done: 'done',
};
const STATUS_TO_LANE: Record<TaskStatus, string> = {
  queued: 'todo',
  doing: 'doing',
  done: 'done',
};

export function NextApp() {
  const authMode = useAuthMode();
  // ── daemon + graph state ──────────────────────────────────────────
  const [daemon, setDaemon] = useState<{
    status: 'online' | 'connecting' | 'offline';
    apiVersion?: string | null;
    instance?: string | null;
    authMode?: AccessMode | null;
    cfAccess?: boolean;
  }>({ status: 'connecting' });
  const [nav, setNav] = useState<NavKey>('brain');
  const [layout, setLayout] = useState<'brain' | 'ontology'>('brain');
  const [tier, setTier] = useState<LoadTier>(brainVersion() === 'v2' ? 'mid' : 'low');
  const [atoms, setAtoms] = useState<Atom[]>([]);
  const [atomTotal, setAtomTotal] = useState(0);
  const [graphLoaded, setGraphLoaded] = useState(false);
  const [ontology, setOntology] = useState<OntologyResponse>({ ok: true, entities: [], links: [] });
  const [selected, setSelected] = useState<Atom | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [mode32, setMode32] = useMode32();
  const themeCtl = useTheme();
  const [panelInset, setPanelInset] = useState(0);
  const [reduceFx, setReduceFx] = useReduceEffects();
  const brainRef = useRef<BrainStageHandle | null>(null);
  // ── v2: trace-to-another-node state ───────────────────────────────
  const [tracing, setTracing] = useState(false);
  // What's new since the last visit (marker is read once, written on load + pagehide).
  const [lastVisit] = useState(() => readLastVisit(safeLocalStorage()));
  const [newOpen, setNewOpen] = useState(false);
  const [newLit, setNewLit] = useState(false);
  useEffect(() => {
    if (brainVersion() !== 'v2') return;
    const mark = () => writeLastVisit(safeLocalStorage());
    mark();
    window.addEventListener('pagehide', mark);
    return () => window.removeEventListener('pagehide', mark);
  }, []);
  // Tiered load: first paint at 'mid' (2k), then widen to the server ceiling (50k) in the background.
  useEffect(() => {
    if (brainVersion() === 'v2' && graphLoaded && tier === 'mid') setTier('all');
  }, [graphLoaded, tier]);
  const [chain, setChain] = useState<ChainStep[] | null>(null);
  const [chainMissing, setChainMissing] = useState(false);
  const tracingFrom = useRef<Atom | null>(null);
  const selectRef = useRef<(a: Atom) => void>(() => undefined);
  selectRef.current = (a: Atom) => {
    const from = tracingFrom.current;
    if (from && from.id !== a.id) {
      const path = brainRef.current?.findPath(from.id, a.id) ?? null;
      tracingFrom.current = null;
      setTracing(false);
      if (path) {
        brainRef.current?.setPath(path);
        setChain(describeChain(path, new Map(atoms.map((x) => [x.id, x]))));
        setChainMissing(false);
      } else {
        brainRef.current?.setPath([]);
        setChain(null);
        setChainMissing(true);
      }
      setSelected(a);
      return;
    }
    brainRef.current?.setPath([]);
    setChain(null);
    setChainMissing(false);
    setSelected(a);
  };
  const graphAbort = useRef<AbortController | null>(null);

  // ── search state ──────────────────────────────────────────────────
  const [query, setQuery] = useState('');
  const [results, setResults] = useState<SearchResult[] | null>(null);
  const [searchState, setSearchState] = useState<SearchState>('idle');
  const searchAbort = useRef<AbortController | null>(null);
  const proposalsAbort = useRef<AbortController | null>(null);

  // ── worksurface slices ────────────────────────────────────────────
  const [threads, setThreads] = useState<L<readonly import('./gen/worksurface/worksurface').Thread[]>>(loading);
  const [conversations, setConversations] = useState<Record<string, L<readonly import('./gen/worksurface/worksurface').Message[]> | undefined>>({});
  const [activeThread, setActiveThread] = useState<string | null>(null);
  const [presence, setPresence] = useState<import('./gen/worksurface/worksurface').HeyProps['presence']>(null);
  const [presenceSeats, setPresenceSeats] = useState<PresenceSeat[] | null>(null);
  const [pulse, setPulse] = useState<L<PulseSnapshot>>(loading);
  const [classes, setClasses] = useState<L<OntologyClassTree>>(loading);
  const [proposalHistory, setProposalHistory] = useState(false);
  const [proposals, setProposals] = useState<L<readonly { id: string; description: string; status: 'pending' | 'approved' | 'rejected' }[]>>(loading);
  const [storeAtoms, setStoreAtoms] = useState<L<readonly { id: string; title: string; tier: 'hot' | 'warm' | 'cold'; indexedAt: string | null }[]>>(loading);

  useEffect(() => { initPerf(); }, []);

  const [orConnected, setOrConnected] = useState(false);
  const [orMessage, setOrMessage] = useState<{ ok: boolean; text: string } | null>(null);
  const [mcpInfo, setMcpInfo] = useState<McpInfo | null>(null);
  useEffect(() => { void fetchMcpInfo().then(setMcpInfo); }, []);
  const connectOpenRouter = useCallback(() => {
    startConnect().catch(() => setOrMessage({ ok: false, text: 'Could not start OpenRouter connect.' }));
  }, []);
  useEffect(() => {
    void fetchKeyPresent().then(setOrConnected);
    if (connectStartRequested()) {
      const u = new URL(window.location.href);
      u.searchParams.delete('or_connect');
      window.history.replaceState(null, '', u.pathname + u.search + u.hash);
      connectOpenRouter();
      return;
    }
    void finishConnectIfReturning().then((r) => {
      if (r.kind === 'ok') {
        setOrConnected(true);
        setOrMessage({ ok: true, text: 'OpenRouter connected.' });
      } else if (r.kind === 'error') {
        setOrMessage({ ok: false, text: r.message });
      }
    });
  }, [connectOpenRouter]);

  // ── data loaders ──────────────────────────────────────────────────
  const loadStatus = useCallback(async () => {
    try {
      const s = await api.fetchStatus();
      setDaemon({
        status: 'online',
        apiVersion: s.version ?? null,
        instance: s.instance ?? null,
        authMode: s.auth?.mode ?? null,
        cfAccess: s.auth?.cf_access ?? false,
      });
    } catch {
      setDaemon({ status: 'offline' });
    }
  }, []);

  const loadGraph = useCallback(async (t: LoadTier) => {
    graphAbort.current?.abort();
    const ac = new AbortController();
    graphAbort.current = ac;
    const cap = LOAD_TIER_CAPS[t];
    try {
      const t0 = performance.now();
      const [graphAtoms, onto] = await Promise.all([
        api.fetchGraph({ limit: cap, excludeSource: 'repos' }, ac.signal),
        api.fetchOntology(ac.signal).catch(() => ({ ok: true, entities: [], links: [] })),
      ]);
      if (ac.signal.aborted) return;
      reportPerf('tier_load_ms', performance.now() - t0, perfTierOf(t));
      setAtoms(graphAtoms.slice(0, cap));
      setAtomTotal(graphAtoms.length);
      setOntology(onto);
      setGraphLoaded(true);
    } catch { /* abort or offline — status poll reports it */ }
  }, []);

  const loadThreads = useCallback(async () => {
    try {
      const list = await api.fetchHeyThreads(20);
      setThreads(ready(list.map((t) => ({
        id: t.id,
        name: t.name,
        unread: false,
        lastActiveAt: t.updated_at ?? t.created_at ?? new Date(0).toISOString(),
      }))));
      setActiveThread((cur) => cur ?? list.find((t) => t.name === 'hey.md')?.id ?? list[0]?.id ?? null);
    } catch (e) { setThreads(failed(e)); }
  }, []);

  const loadMessages = useCallback(async (threadId: string) => {
    setConversations((c) => ({ ...c, [threadId]: loading }));
    try {
      const msgs = await api.fetchHeyMessages(threadId, 60);
      setConversations((c) => ({
        ...c,
        [threadId]: ready(msgs.filter((m) => m.kind !== 'reaction').map((m) => ({
          id: m.id,
          codename: m.agent_codename ?? m.agent_id,
          instanceId: m.instance_id ?? '',
          createdAt: m.created_at,
          body: m.content,
          replyToId: m.parent_id ?? undefined,
          canEdit: true,
          canDelete: true,
        }))),
      }));
    } catch (e) {
      setConversations((c) => ({ ...c, [threadId]: failed(e) }));
    }
  }, []);

  const loadPresence = useCallback(async () => {
    try {
      const seats = await api.fetchHeyPresence(50);
      const bySeat = new Map<string, PresenceSeat>();
      for (const s of seats) {
        const seatId = s.instance_id || 'default';
        const key = `${s.agent_codename}@${seatId}`;
        const prev = bySeat.get(key);
        const curMs = s.created_at ? Date.parse(s.created_at) : 0;
        const prevMs = prev?.last_seen ? Date.parse(String(prev.last_seen)) : 0;
        if (!prev || curMs >= prevMs) {
          bySeat.set(key, {
            codename: s.agent_codename,
            instance_id: seatId,
            last_seen: s.created_at || null,
          });
        }
      }
      setPresenceSeats([...bySeat.values()]);
      const latest = seats[0];
      setPresence(latest ? {
        codename: latest.agent_codename,
        instanceId: latest.instance_id ?? '',
        status: 'online',
        workspace: latest.repo,
      } : null);
    } catch {
      setPresence(null);
      setPresenceSeats(null);
    }
  }, []);

  const loadPulse = useCallback(async () => {
    try {
      const [s, activity] = await Promise.all([
        api.fetchStatus(),
        api.fetchActivity().catch(() => [] as import('../types').ActivityItem[]),
      ]);
      const events: MemoryEvent[] = activity.map((a) => ({
        id: a.id, event: a.event, title: a.title ?? '', source: a.source ?? '',
      }));
      setPulse(ready({
        stats: {
          loaded: atoms.length, total: atomTotal || s.atom_count || 0,
          hot: atoms.filter((a) => a.tier === 'hot').length,
          warm: atoms.filter((a) => a.tier === 'warm').length,
          cold: atoms.filter((a) => a.tier === 'cold').length,
          trusted: atoms.length,
        },
        events,
      }));
    } catch (e) { setPulse(failed(e)); }
  }, [atoms, atomTotal]);

  const loadOntologyClasses = useCallback(async () => {
    try {
      const onto = await api.fetchOntology();
      setOntology(onto);
      setClasses(ready(buildClassTree(onto)));
    } catch (e) { setClasses(failed(e)); }
  }, []);

  const loadProposals = useCallback(async () => {
    proposalsAbort.current?.abort();
    const ac = new AbortController();
    proposalsAbort.current = ac;
    const showHistory = proposalHistory;
    try {
      const list = await api.fetchOntologyProposals(
        showHistory ? undefined : 'pending',
        showHistory ? 50 : 100,
        ac.signal,
      );
      if (ac.signal.aborted) return;
      setProposals(ready(list.map((p) => ({
        id: p.id,
        description: describeProposal(p),
        status: (p.status === 'approved' || p.status === 'rejected' ? p.status : 'pending'),
      }))));
    } catch (e) {
      if (ac.signal.aborted) return;
      setProposals(failed(e));
    }
  }, [proposalHistory]);

  const loadClassInstances = useCallback(async (classId: string) => {
    setClasses((prev) => {
      if (prev.status !== 'ready') return prev;
      return ready(mergeClassInstances(prev.data, classId, loading));
    });
    try {
      const rows = await api.fetchOntologyClassInstances(classId);
      const data = entitiesToClassInstances(rows);
      setClasses((prev) => {
        if (prev.status !== 'ready') return prev;
        return ready(mergeClassInstances(prev.data, classId, ready(data)));
      });
    } catch (e) {
      setClasses((prev) => {
        if (prev.status !== 'ready') return prev;
        return ready(mergeClassInstances(prev.data, classId, failed(e)));
      });
    }
  }, []);

  const loadStore = useCallback(async () => {
    try {
      const list = await api.fetchAtoms(50);
      setStoreAtoms(ready(list.map((a) => ({
        id: a.id, title: a.title, tier: a.tier, indexedAt: a.indexed_at,
      }))));
    } catch (e) { setStoreAtoms(failed(e)); }
  }, []);

  // ── polling ───────────────────────────────────────────────────────
  useEffect(() => {
    void loadStatus();
    const id = setInterval(loadStatus, 8000);
    return () => clearInterval(id);
  }, [loadStatus]);

  useEffect(() => { setPerfTier(perfTierOf(tier)); void loadGraph(tier); }, [tier, loadGraph]);

  useEffect(() => {
    void loadThreads(); void loadPresence(); void loadOntologyClasses(); void loadStore();
  }, [loadThreads, loadPresence, loadOntologyClasses, loadStore]);

  useEffect(() => {
    void loadProposals();
  }, [loadProposals]);

  useEffect(() => { void loadPulse(); }, [loadPulse]);

  useEffect(() => {
    if (activeThread) void loadMessages(activeThread);
  }, [activeThread, loadMessages]);

  // ── search ────────────────────────────────────────────────────────
  useEffect(() => {
    if (!query.trim()) { setResults(null); setSearchState('idle'); return; }
    setSearchState('loading');
    searchAbort.current?.abort();
    const ac = new AbortController();
    searchAbort.current = ac;
    const id = setTimeout(async () => {
      try {
        const hits = await api.searchAtoms(query, ac.signal);
        if (!ac.signal.aborted) {
          setResults(hits.map((a) => ({ id: a.id, title: a.title, summary: a.summary })));
          setSearchState('idle');
        }
      } catch { if (!ac.signal.aborted) setSearchState('error'); }
    }, 250);
    return () => clearTimeout(id);
  }, [query]);

  // ── hey mutations ─────────────────────────────────────────────────
  const mutateThread = useCallback((threadId: string) => {
    void loadMessages(threadId);
    void loadThreads();
  }, [loadMessages, loadThreads]);

  const heyProps = {
    presence,
    threads,
    conversations,
    board: activeThread && conversations[activeThread]?.status === 'ready'
      ? ready((conversations[activeThread]!.data ?? [])
          .filter((m) => true)
          .map((m) => {
            const lane = laneOf(m.body);
            return {
              id: m.id,
              title: laneBody(m.body).slice(0, 120),
              status: LANE_TO_STATUS[lane] ?? 'queued',
              assignee: m.codename,
            } satisfies Task;
          }))
      : loading as L<readonly Task[]>,
    onSelectThread: (id: string) => setActiveThread(id),
    onCreateThread: async () => {
      const name = `thread-${Date.now().toString(36)}`;
      await api.postHeyMessage(name, '[inbox] thread opened', { thread_name: name });
      await loadThreads();
    },
    onCreateTask: async () => {
      if (!activeThread) return;
      await api.postHeyMessage(activeThread, '[todo] new task');
      mutateThread(activeThread);
    },
    onRetry: (section: string, threadId?: string) => {
      if (section === 'threads') void loadThreads();
      if (section === 'board' || section === 'conversation') void loadMessages(threadId ?? activeThread ?? '');
    },
    onSend: async (threadId: string, body: string, replyToId?: string) => {
      await api.postHeyMessage(threadId, body, replyToId ? { parent_id: replyToId } : {});
      mutateThread(threadId);
    },
    onEditMessage: async (threadId: string, messageId: string, body: string) => {
      await api.updateHeyMessage(messageId, body);
      mutateThread(threadId);
    },
    onDeleteMessage: async (threadId: string, messageId: string) => {
      await api.deleteHeyMessage(messageId);
      mutateThread(threadId);
    },
    onReact: async (threadId: string, messageId: string, emoji: string) => {
      await api.reactHeyMessage(messageId, emoji, threadId);
      mutateThread(threadId);
    },
    onMoveTask: async (taskId: string, status: TaskStatus) => {
      const conv = activeThread ? conversations[activeThread] : undefined;
      const msg = conv?.status === 'ready' ? conv.data.find((m) => m.id === taskId) : undefined;
      if (!msg) return;
      await api.updateHeyMessage(taskId, withLane(msg.body, STATUS_TO_LANE[status]));
      if (activeThread) mutateThread(activeThread);
    },
  };

  const ontologyProps = {
    classes,
    proposals,
    showProposalHistory: proposalHistory,
    onToggleProposalHistory: () => setProposalHistory((v) => !v),
    onExpandClass: (classId: string) => void loadClassInstances(classId),
    onRetryClass: (classId: string) => void loadClassInstances(classId),
    onRetry: () => { void loadOntologyClasses(); void loadProposals(); },
    onDecide: async (proposalId: string, decision: 'approved' | 'rejected') => {
      await api.decideOntologyProposal(proposalId, decision === 'approved' ? 'approve' : 'reject');
      await Promise.all([loadProposals(), loadOntologyClasses()]);
    },
  };

  const storeProps = {
    atoms: storeAtoms,
    onRetry: () => void loadStore(),
  };

  // ── inspector adapter ─────────────────────────────────────────────
  const inspectorAtom: InspectorAtom | null = selected ? {
    id: selected.id,
    title: selected.title,
    summary: selected.summary,
    tier: selected.tier,
    score: selected.score,
    source: selected.source,
    sourceUrl: selected.file || null,
    tags: selected.tags,
    indexedAt: selected.indexed_at,
    links: null,
  } : null;
  const inspectorClasses: InspectorClass[] = ontology.entities
    .filter((e) => e.kind === 'class')
    .map((e) => ({ id: e.id, label: e.name }));

  const whatsNew = useMemo(() => computeWhatsNew(atoms, lastVisit), [atoms, lastVisit]);
  const workSurface = (tab: 'hey' | 'pulse' | 'ontology' | 'ask' | 'store') => (
            <WorkSurface
              hey={heyProps}
              pulse={{
                data: pulse,
                onRetry: () => void loadPulse(),
                subscribe: (onSnapshot) => {
                  const id = setInterval(() => void loadPulse().then(() => {
                    setPulse((cur) => { if (cur.status === 'ready') onSnapshot(cur.data); return cur; });
                  }), 10_000);
                  return () => clearInterval(id);
                },
              }}
              ontology={ontologyProps}
              ask={{ onAsk: (q, signal) => api.askBrain(q, signal) }}
              store={storeProps}
              defaultTab={tab}
            />
          );

  if (brainVersion() === 'v2') {
    return (
      <>
        <V2Shell
          orConnected={orConnected}
          orMessage={orMessage}
          onConnectOpenRouter={connectOpenRouter}
          mcpInfo={mcpInfo}
          instanceName={daemon.instance ?? null}
          daemonStatus={daemon.status}
          query={query}
          onQueryChange={setQuery}
          results={results}
          searchState={searchState}
          onSelectResult={(r) => {
            const atom = atoms.find((a) => a.id === r.id);
            if (atom) { setSelected(atom); brainRef.current?.focusAtom(atom); }
          }}
          onReset={() => {
            setQuery(''); setResults(null); setSearchState('idle');
            setSelected(null); setChain(null); setChainMissing(false); setTracing(false);
            tracingFrom.current = null;
            brainRef.current?.resetView();
          }}
          onOpenSettings={() => setSettingsOpen(true)}
          newBadge={whatsNew.items.length > 0 ? (
            <>
              <button
                type="button"
                aria-pressed={newLit}
                onClick={() => {
                  const next = !newLit;
                  setNewLit(next);
                  setNewOpen(next);
                  brainRef.current?.setFresh(next ? whatsNew.items.map((i) => i.id) : []);
                }}
              >
                {whatsNew.items.length} new
              </button>
              {newOpen && (
                <div className="v2-menu-pop v2-new-list" role="list" aria-label="New since your last visit">
                  {whatsNew.newSources.length > 0 && <span className="v2-meta">new sources: {whatsNew.newSources.join(', ')}</span>}
                  {whatsNew.items.slice(0, 30).map((i) => (
                    <button key={i.id} type="button" role="listitem" onClick={() => {
                      const atom = atoms.find((a) => a.id === i.id);
                      if (atom) { setSelected(atom); brainRef.current?.focusAtom(atom); }
                    }}>{i.title}</button>
                  ))}
                </div>
              )}
            </>
          ) : undefined}
          selected={selected}
          onCloseSelected={() => { setSelected(null); setChain(null); setChainMissing(false); brainRef.current?.setPath([]); }}
          tracing={tracing}
          onStartTrace={() => { tracingFrom.current = selected; setTracing(true); setChain(null); setChainMissing(false); }}
          onCancelTrace={() => { tracingFrom.current = null; setTracing(false); }}
          chain={chain}
          chainMissing={chainMissing}
          onAsk={(a, signal) => api.askBrain(`What is "${a.title}" and how does it relate to the rest of the brain?`, signal)}
          brain={(
            <BrainStage
              ref={brainRef}
              atoms={atoms}
              renderCap={LOAD_TIER_CAPS[tier]}
              layout="brain"
              ontology={ontology}
              atomTotal={atomTotal}
              onSelect={(a) => selectRef.current(a)}
              onHover={() => undefined}
              onOntologyChanged={setOntology}
              caption=""
              pixel={mode32}
              theme={themeCtl.theme}
              effects={!reduceFx}
              rightInset={panelInset}
            />
          )}
          mode32={mode32}
          onMode32={setMode32}
          availableViews={['repos', 'ontology']}
          renderView={(v) => (v === 'ontology' ? workSurface('ontology') : <RepoFloorplan onClose={() => undefined} />)}
          themePref={themeCtl.pref}
          onThemePref={themeCtl.setPref}
          reduceEffects={reduceFx}
          onReduceEffects={setReduceFx}
          onPanelInset={setPanelInset}
          renderSurface={workSurface}
        />
        {settingsOpen && (
          <div
            role="dialog"
            aria-modal="true"
            onKeyDown={(e) => { if (e.key === 'Escape') setSettingsOpen(false); }}
            ref={(el) => el?.focus()}
            tabIndex={-1}
            style={{ position: 'fixed', inset: 0, zIndex: 300, background: 'var(--scrim)' }}
            onClick={(e) => { if (e.target === e.currentTarget) setSettingsOpen(false); }}
          >
            <div style={{ maxWidth: 720, margin: '8vh auto', maxHeight: '84vh', overflow: 'auto' }}>
              <SettingsPanel
                daemon={{
                  online: daemon.status === 'online',
                  version: daemon.apiVersion ?? null,
                  instance: daemon.instance ?? null,
                }}
                presence={presenceSeats}
                mode={(daemon.authMode ?? (authMode === 'locked' ? 'token' : 'open')) as AccessMode}
                cfAccess={Boolean(daemon.cfAccess)}
                onLogin={async () => setSettingsOpen(false)}
              />
            </div>
          </div>
        )}
      </>
    );
  }

  return (
    <div className="next-app">
      <a className="skip-link" href="#ws">Skip to workspace</a>
      <TopBar
        version={`${UI_VERSION}·${typeof __UI_BUILD__ !== 'undefined' ? __UI_BUILD__ : 'dev'}`}
        active={nav}
        onNavigate={setNav}
        daemon={daemon}
        onOpenAccess={() => setSettingsOpen(true)}
      />
      <CommandStrip
        daemonStatus={daemon.status}
        query={query}
        onQueryChange={setQuery}
        results={results}
        searchState={searchState}
        onSelectResult={(r) => {
          const atom = atoms.find((a) => a.id === r.id);
          if (atom) { setSelected(atom); brainRef.current?.focusAtom(atom); }
        }}
        onResetSearch={() => { setQuery(''); setResults(null); setSearchState('idle'); }}
        tier={perfTierOf(tier)}
        onTierChange={setTier}
        layout={layout}
        onLayoutChange={setLayout}
      />
      <main id="ws" className="next-main">
        <section className="next-hero">
          <BrainHero
            atomCount={atoms.length}
            atomTotal={Math.max(atomTotal, atoms.length)}
            tier={tier}
            layout={layout === 'ontology' ? 'ontology' : 'force'}
            fps={null}
            synapses={null}
            empty={graphLoaded && atomTotal === 0 && atoms.length === 0}
          >
            <BrainStage
              ref={brainRef}
              atoms={atoms}
              renderCap={LOAD_TIER_CAPS[tier]}
              layout={layout}
              ontology={ontology}
              atomTotal={atomTotal}
              onSelect={setSelected}
              onHover={() => undefined}
              onOntologyChanged={setOntology}
              caption=""
            />
          </BrainHero>
        </section>
        <section className="next-worksurface">
          <WorkSurface
            hey={heyProps}
            pulse={{
              data: pulse,
              onRetry: () => void loadPulse(),
              subscribe: (onSnapshot) => {
                const id = setInterval(() => void loadPulse().then(() => {
                  // push latest ready snapshot into subscriber
                  setPulse((cur) => { if (cur.status === 'ready') onSnapshot(cur.data); return cur; });
                }), 10_000);
                return () => clearInterval(id);
              },
            }}
            ontology={ontologyProps}
            ask={{
              onAsk: (q, signal) => api.askBrain(q, signal),
            }}
            store={storeProps}
          />
        </section>
      </main>
      <div className="next-inspector">
        <Inspector
          atom={inspectorAtom}
          mode={selected ? 'pinned' : 'preview'}
          classes={inspectorClasses}
          onPromote={async (atomId, classId) => {
            await api.promoteAtomToOntology(atomId, classId);
            await loadOntologyClasses();
          }}
          onOpenSource={(a) => { if (a.sourceUrl) void api.openFile(a.sourceUrl); }}
          onClose={() => setSelected(null)}
        />
      </div>
      {settingsOpen && (
        <div
          role="dialog"
          aria-modal="true"
          onKeyDown={(e) => { if (e.key === 'Escape') setSettingsOpen(false); }}
          ref={(el) => el?.focus()}
          tabIndex={-1}
          style={{ position: 'fixed', inset: 0, zIndex: 300, background: 'var(--scrim)' }}
          onClick={(e) => { if (e.target === e.currentTarget) setSettingsOpen(false); }}
        >
          <div style={{ maxWidth: 720, margin: '8vh auto', maxHeight: '84vh', overflow: 'auto' }}>
            <SettingsPanel
              daemon={{
                online: daemon.status === 'online',
                version: daemon.apiVersion ?? null,
                instance: daemon.instance ?? null,
              }}
              presence={presenceSeats}
              mode={(daemon.authMode ?? (authMode === 'locked' ? 'token' : 'open')) as AccessMode}
              cfAccess={Boolean(daemon.cfAccess)}
              onLogin={async () => setSettingsOpen(false)}
            />
          </div>
        </div>
      )}
    </div>
  );
}
