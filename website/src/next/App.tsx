// ui-next app shell — stitches design-lab winners onto the real api.ts facade.
// Plan docs/plans/2026-09-25-001 U4. No new backend surface: every adapter maps
// onto existing /api calls.

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import * as api from '../api';
import { applyToken, useAuthMode } from '../auth';
import { SettingsDialog } from './SettingsDialog';
import { describeProposal } from '../proposals';
import { buildClassTree, entitiesToClassInstances, mergeClassInstances, relationRows } from '../ontologyUi';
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
import { V2Shell, type AtomDetail, type Toast } from './V2Shell';
import { EMPTY_FEED, applyActivityPage, pulseStats, type ActivityFeed } from '../activity';
import { HUMAN_CODENAME, buildTranscript, requestGate } from '../hey';
import { connectStartRequested, fetchConnectInfo, type McpInfo, finishConnectIfReturning, startConnect } from '../openrouterConnect';
import { computeWhatsNew, readLastVisit, safeLocalStorage, writeLastVisit } from '../brain/v2/whatsNew';
import { RepoBrowser } from '../repos/RepoBrowser';
import { memoryTierLabel, type MemoryTierLabel } from '../memoryTier';
import { StoreScreen } from './StoreScreen';
import { SettingsScreen } from './SettingsScreen';
import { useMode32 } from '../brain/v2/mode32';
import { useReduceEffects, useTheme } from '../brain/v2/theme';

import { TopBar, CommandStrip, type NavKey, type SearchResult, type SearchState } from './gen/chrome/chrome';
import { BrainHero } from './gen/brain-hero/brain-hero';
import { Inspector, type Atom as InspectorAtom, type OntologyClass as InspectorClass } from './gen/inspector/inspector';
import WorkSurface, {
  type Loadable,
  type HeyPresenceClaim,
  type PulseProps,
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
const failed = (e: unknown): L<never> => ({ status: 'error', error: api.errorText(e) });

const LANE_TO_STATUS: Record<string, TaskStatus> = {
  inbox: 'queued',
  todo: 'queued',
  review: 'doing',
  doing: 'doing',
  done: 'done',
};
/** Rows on the panel's recent-atoms tab. */
const RECENT_ATOMS = 20;
/** How often the Pulse view polls status and activity. */
const PULSE_POLL_MS = 5_000;
/** A polled read that takes longer than this fails, so it cannot wedge its poll. */
const POLL_TIMEOUT_MS = 15_000;

/** A selection for an atom the loaded graph does not hold; Inspect fetches the rest. */
const stubAtom = (id: string, title: string): Atom => api.normalizeGraphNode({ id, title });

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
    uptimeSec?: number | null;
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
  // `null` until the first status answer; write controls stay hidden meanwhile.
  const [canWrite, setCanWrite] = useState<boolean | null>(null);
  const [canPost, setCanPost] = useState<boolean | null>(null);
  const [synthesizer, setSynthesizer] = useState<string | null>(null);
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
    let from = tracingFrom.current;
    if (from && !atoms.some((x) => x.id === a.id)) {
      // Not on the map, so there is no path to trace to it.
      tracingFrom.current = null;
      setTracing(false);
      from = null;
    }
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

  // ── full atom for the selection ───────────────────────────────────
  const [detail, setDetail] = useState<AtomDetail | null>(null);
  const [detailAttempt, setDetailAttempt] = useState(0);
  const [inspectRequest, setInspectRequest] = useState(0);
  const selectedId = selected?.id ?? null;
  useEffect(() => {
    if (!selectedId) { setDetail(null); return; }
    const ac = new AbortController();
    setDetail({ id: selectedId, status: 'loading' });
    api.fetchAtom(selectedId, ac.signal).then(
      (atom) => { if (!ac.signal.aborted) setDetail({ id: selectedId, status: 'ready', atom }); },
      (e) => { if (!ac.signal.aborted) setDetail({ id: selectedId, status: 'error', error: api.errorText(e) }); },
    );
    return () => ac.abort();
  }, [selectedId, detailAttempt]);
  const retryDetail = useCallback(() => setDetailAttempt((n) => n + 1), []);

  /** Open any atom in Inspect, whether or not the graph holds it. */
  const openAtom = useCallback((id: string, title: string) => {
    const loaded = atoms.find((a) => a.id === id);
    const hit = searchHits.current.find((a) => a.id === id);
    selectRef.current(loaded ?? hit ?? stubAtom(id, title));
    if (loaded) brainRef.current?.focusAtom(loaded);
    setInspectRequest((n) => n + 1);
  }, [atoms]);

  // ── search state ──────────────────────────────────────────────────
  const [query, setQuery] = useState('');
  const [results, setResults] = useState<SearchResult[] | null>(null);
  const [searchState, setSearchState] = useState<SearchState>('idle');
  const [searchError, setSearchError] = useState<string | null>(null);
  const searchHits = useRef<readonly Atom[]>([]);
  const proposalsAbort = useRef<AbortController | null>(null);

  // ── worksurface slices ────────────────────────────────────────────
  const [threads, setThreads] = useState<L<readonly import('./gen/worksurface/worksurface').Thread[]>>(loading);
  const [conversations, setConversations] = useState<Record<string, L<readonly import('./gen/worksurface/worksurface').Message[]> | undefined>>({});
  const [activeThread, setActiveThread] = useState<string | null>(null);
  const [presence, setPresence] = useState<L<HeyPresenceClaim | null>>(loading);
  const [heyErrors, setHeyErrors] = useState<Record<string, string | undefined>>({});
  const heyGate = useRef(requestGate());
  const [presenceSeats, setPresenceSeats] = useState<PresenceSeat[] | null>(null);
  const pulseFeed = useRef<ActivityFeed>(EMPTY_FEED);
  const [classes, setClasses] = useState<L<OntologyClassTree>>(loading);
  const [proposalHistory, setProposalHistory] = useState(false);
  const [proposals, setProposals] = useState<L<readonly { id: string; description: string; status: 'pending' | 'approved' | 'rejected' }[]>>(loading);
  const [storeAtoms, setStoreAtoms] = useState<L<readonly { id: string; title: string; tier: MemoryTierLabel; indexedAt: string | null }[]>>(loading);

  useEffect(() => { initPerf(); }, []);

  // `null` while unknown, including when the check failed (the error says why).
  const [orConnected, setOrConnected] = useState<boolean | null>(null);
  const [orError, setOrError] = useState<string | null>(null);
  const [toast, setToast] = useState<Toast | null>(null);
  const dismissToast = useCallback(() => setToast(null), []);
  const [mcpInfo, setMcpInfo] = useState<McpInfo | null>(null);
  const [mcpError, setMcpError] = useState<string | null>(null);
  const loadOnboarding = useCallback(() => {
    fetchConnectInfo().then(
      ({ mcp, keyPresent }) => {
        setMcpInfo(mcp);
        setMcpError(null);
        setOrConnected((was) => was === true || keyPresent);
        setOrError(null);
      },
      (e) => {
        setMcpError(api.errorText(e));
        setOrError(api.errorText(e));
      },
    );
  }, []);
  useEffect(() => { loadOnboarding(); }, [loadOnboarding]);
  const connectOpenRouter = useCallback(() => {
    startConnect().catch(() => setToast({ ok: false, text: 'Could not start OpenRouter connect.' }));
  }, []);
  useEffect(() => {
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
        setToast({ ok: true, text: r.restartRequired ? 'OpenRouter connected. Restart the daemon to use it.' : 'OpenRouter connected.' });
      } else if (r.kind === 'error') {
        setToast({ ok: false, text: r.message });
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
        uptimeSec: s.uptime_secs ?? null,
        instance: s.instance ?? null,
        authMode: s.auth?.mode ?? null,
        cfAccess: s.auth?.cf_access ?? false,
      });
      const access = api.writeAccess(s);
      setCanWrite(access.canWrite);
      setCanPost(access.canPost);
      setSynthesizer(s.synthesizer ?? null);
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
      // A failed ontology read keeps the last edges; its own tab shows the error.
      const [graphAtoms, onto] = await Promise.all([
        api.fetchGraph({ limit: cap, excludeSource: 'repos' }, ac.signal),
        api.fetchOntology(ac.signal).catch(() => null),
      ]);
      if (ac.signal.aborted) return;
      reportPerf('tier_load_ms', performance.now() - t0, perfTierOf(t));
      setAtoms(graphAtoms.slice(0, cap));
      setAtomTotal(graphAtoms.length);
      if (onto) setOntology(onto);
      setGraphLoaded(true);
    } catch { /* abort or offline — status poll reports it */ }
  }, []);

  const signIn = useCallback(async (token: string) => {
    await applyToken(token);
    setSettingsOpen(false);
    setToast({ ok: true, text: 'Signed in.' });
    void loadStatus();
    loadOnboarding();
  }, [loadStatus, loadOnboarding]);

  /** A failed refresh keeps the last good data and says so. */
  const noteHey = useCallback((part: string, error: string | undefined) => {
    setHeyErrors((cur) => (cur[part] === error ? cur : { ...cur, [part]: error }));
  }, []);

  const loadThreads = useCallback(async (poll = false) => {
    const request = heyGate.current.enter('threads', poll);
    if (!request) return;
    try {
      const list = await api.fetchHeyThreads(20, AbortSignal.timeout(POLL_TIMEOUT_MS));
      if (!request.current()) return;
      setThreads(ready(list.map((t) => ({
        id: t.id,
        name: t.name,
        unread: false,
        lastActiveAt: t.updated_at ?? t.created_at ?? new Date(0).toISOString(),
      }))));
      setActiveThread((cur) => cur ?? list.find((t) => t.name === 'hey.md')?.id ?? list[0]?.id ?? null);
      noteHey('threads', undefined);
    } catch (e) {
      if (!request.current()) return;
      setThreads((cur) => (cur.status === 'ready' ? cur : failed(e)));
      noteHey('threads', api.errorText(e));
    } finally {
      request.done();
    }
  }, [noteHey]);

  const loadMessages = useCallback(async (threadId: string, poll = false) => {
    const request = heyGate.current.enter(`messages:${threadId}`, poll);
    if (!request) return;
    setConversations((c) => (c[threadId]?.status === 'ready' ? c : { ...c, [threadId]: loading }));
    try {
      // Reactions share the limit with messages.
      const rows = await api.fetchHeyMessages(threadId, 200, AbortSignal.timeout(POLL_TIMEOUT_MS));
      if (!request.current()) return;
      setConversations((c) => ({
        ...c,
        [threadId]: ready(buildTranscript(rows, HUMAN_CODENAME).map(({ message: m, reactions }) => ({
          id: m.id,
          codename: m.agent_codename ?? m.agent_id,
          instanceId: m.instance_id ?? '',
          createdAt: m.created_at,
          body: m.content,
          replyToId: m.parent_id ?? undefined,
          canEdit: true,
          canDelete: true,
          reactions,
        }))),
      }));
      noteHey('messages', undefined);
    } catch (e) {
      if (!request.current()) return;
      setConversations((c) => (c[threadId]?.status === 'ready' ? c : { ...c, [threadId]: failed(e) }));
      noteHey('messages', api.errorText(e));
    } finally {
      request.done();
    }
  }, [noteHey]);

  const loadPresence = useCallback(async () => {
    try {
      const seats = await api.fetchHeyPresence(50, AbortSignal.timeout(POLL_TIMEOUT_MS));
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
      setPresence(ready(latest ? {
        codename: latest.agent_codename,
        instanceId: latest.instance_id ?? '',
        workspace: latest.repo,
        lastSeen: latest.created_at,
      } : null));
    } catch (e) {
      setPresence(failed(e));
      setPresenceSeats(null);
    }
  }, []);

  const subscribePulse = useCallback<PulseProps['subscribe']>((onSnapshot, onError) => {
    let stopped = false;
    let busy = false;
    const tick = async () => {
      if (busy) return;
      busy = true;
      try {
        const [status, page] = await Promise.all([
          api.fetchStatus(AbortSignal.timeout(POLL_TIMEOUT_MS)),
          api.fetchActivity(pulseFeed.current.cursor, AbortSignal.timeout(POLL_TIMEOUT_MS)),
        ]);
        let next = applyActivityPage(pulseFeed.current, page);
        if (next.restarted) next = applyActivityPage(next.feed, await api.fetchActivity(next.feed.cursor, AbortSignal.timeout(POLL_TIMEOUT_MS)));
        if (stopped) return;
        pulseFeed.current = next.feed;
        onSnapshot({
          stats: pulseStats(status),
          events: next.feed.events.map((e) => ({
            id: `${e.seq}`,
            event: e.tool,
            title: e.query,
            hits: e.atom_ids.length,
            at: new Date(e.ts_unix * 1000).toISOString(),
          })),
        });
      } catch (e) {
        if (!stopped) onError(e instanceof Error ? e : new Error(String(e)));
      } finally {
        busy = false;
      }
    };
    void tick();
    const timer = setInterval(() => void tick(), PULSE_POLL_MS);
    return () => {
      stopped = true;
      clearInterval(timer);
    };
  }, []);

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
      const list = await api.fetchAtoms(RECENT_ATOMS);
      setStoreAtoms(ready(list.map((a) => ({
        id: a.id,
        title: a.title,
        indexedAt: a.indexed_at,
        tier: memoryTierLabel(a.memory_tier),
      }))));
    } catch (e) { setStoreAtoms(failed(api.loadErrorText(e, 'Store'))); }
  }, []);

  // ── polling ───────────────────────────────────────────────────────
  useEffect(() => {
    void loadStatus();
    const id = setInterval(loadStatus, 8000);
    return () => clearInterval(id);
  }, [loadStatus]);

  useEffect(() => { setPerfTier(perfTierOf(tier)); void loadGraph(tier); }, [tier, loadGraph]);

  useEffect(() => {
    void loadThreads(); void loadPresence(); void loadOntologyClasses();
  }, [loadThreads, loadPresence, loadOntologyClasses]);

  useEffect(() => {
    void loadProposals();
  }, [loadProposals]);

  useEffect(() => {
    if (activeThread) void loadMessages(activeThread);
  }, [activeThread, loadMessages]);

  // ── search ────────────────────────────────────────────────────────
  useEffect(() => {
    setSearchError(null);
    if (!query.trim()) { setResults(null); setSearchState('idle'); return; }
    setSearchState('loading');
    const ac = new AbortController();
    const id = setTimeout(async () => {
      try {
        const hits = await api.searchAtoms(query, ac.signal);
        if (!ac.signal.aborted) {
          searchHits.current = hits;
          setResults(hits.map((a) => ({ id: a.id, title: a.title, summary: a.summary })));
          setSearchState('idle');
        }
      } catch (e) {
        if (ac.signal.aborted) return;
        setResults(null);
        setSearchState('error');
        setSearchError(api.errorText(e));
      }
    }, 250);
    return () => { clearTimeout(id); ac.abort(); };
  }, [query]);

  // ── hey mutations ─────────────────────────────────────────────────
  const mutateThread = useCallback((threadId: string) => {
    void loadMessages(threadId);
    void loadThreads();
  }, [loadMessages, loadThreads]);

  const activeConversation = activeThread ? conversations[activeThread] : undefined;
  const board: L<readonly Task[]> = activeConversation?.status === 'ready'
    ? ready(activeConversation.data.map((m) => ({
        id: m.id,
        title: laneBody(m.body).slice(0, 120),
        status: LANE_TO_STATUS[laneOf(m.body)] ?? 'queued',
        assignee: m.codename,
      })))
    : activeConversation ?? (activeThread ? loading
      : threads.status === 'ready' ? ready([]) : threads);

  const heyProps = {
    presence,
    canPost,
    refreshError: Object.values(heyErrors).find(Boolean) ?? null,
    onPoll: () => {
      void loadThreads(true);
      void loadPresence();
      if (activeThread) void loadMessages(activeThread, true);
    },
    threads,
    conversations,
    board,
    onSelectThread: (id: string) => setActiveThread(id),
    onCreateThread: async () => {
      const t = await api.createHeyThread(`thread-${Date.now().toString(36)}`);
      const row = { id: t.id, name: t.name, unread: false, lastActiveAt: t.updated_at ?? new Date().toISOString() };
      setThreads((cur) => ready([row, ...(cur.status === 'ready' ? cur.data.filter((x) => x.id !== t.id) : [])]));
      setActiveThread(t.id);
      void loadThreads();
      return t.id;
    },
    onCreateTask: async (title: string) => {
      // `hey.md` is created by the daemon on first post.
      const msg = await api.postHeyMessage(activeThread ?? 'hey.md', `[todo] ${title}`);
      setActiveThread(msg.thread_id);
      mutateThread(msg.thread_id);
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
    canWrite,
    onOpen: () => { void loadOntologyClasses(); void loadProposals(); },
    onOpenAtom: openAtom,
    classes,
    proposals,
    showProposalHistory: proposalHistory,
    onToggleProposalHistory: () => setProposalHistory((v) => !v),
    onExpandClass: (classId: string) => void loadClassInstances(classId),
    onRetryClass: (classId: string) => void loadClassInstances(classId),
    onLoadRelations: async (id: string) => {
      const { relations, truncated } = await api.fetchOntologyRelations(id);
      return { rows: relationRows(relations), truncated };
    },
    onRetry: () => { void loadOntologyClasses(); void loadProposals(); },
    onDecide: async (proposalId: string, decision: 'approved' | 'rejected') => {
      await api.decideOntologyProposal(proposalId, decision === 'approved' ? 'approve' : 'reject');
      await Promise.all([loadProposals(), loadOntologyClasses()]);
    },
  };

  const storeProps = {
    atoms: storeAtoms,
    onLoad: loadStore,
  };

  // ── inspector adapter ─────────────────────────────────────────────
  const fullAtom = detail?.status === 'ready' && detail.id === selected?.id ? detail.atom : null;
  const inspectorAtom: InspectorAtom | null = selected ? {
    id: selected.id,
    title: fullAtom?.title ?? selected.title,
    summary: fullAtom?.content ?? selected.summary,
    tier: fullAtom?.memory_tier ?? memoryTierLabel(selected.memory_tier),
    score: selected.score,
    source: fullAtom?.source ?? selected.source,
    sourceUrl: selected.file || null,
    tags: fullAtom?.tags ?? selected.tags,
    indexedAt: fullAtom?.indexed_at ?? selected.indexed_at,
    links: null,
  } : null;
  const inspectorClasses: InspectorClass[] = ontology.entities
    .filter((e) => e.kind === 'class')
    .map((e) => ({ id: e.id, label: e.name }));

  const whatsNew = useMemo(() => computeWhatsNew(atoms, lastVisit), [atoms, lastVisit]);
  const askProps = {
    onAsk: (q: string, signal: AbortSignal) => api.askBrain(q, signal),
    configured: synthesizer,
    canWrite,
    onOpenAtom: openAtom,
    onConnectOpenRouter: connectOpenRouter,
  };
  const workSurface = (tab: 'hey' | 'pulse' | 'ontology' | 'ask' | 'store', visible = true, openStore?: () => void) => (
    <WorkSurface
      hey={heyProps}
      pulse={{ subscribe: subscribePulse }}
      ontology={ontologyProps}
      ask={askProps}
      store={{ ...storeProps, onOpenStore: openStore }}
      tab={tab}
      visible={visible}
    />
  );

  const settingsDialog = settingsOpen && (
    <SettingsDialog onClose={() => setSettingsOpen(false)}>
      <SettingsPanel
        daemon={{
          online: daemon.status === 'online',
          version: daemon.apiVersion ?? null,
          instance: daemon.instance ?? null,
          uptimeSec: daemon.uptimeSec ?? null,
        }}
        presence={presenceSeats}
        mode={(daemon.authMode ?? (authMode === 'locked' ? 'token' : 'open')) as AccessMode}
        cfAccess={Boolean(daemon.cfAccess)}
        onLogin={signIn}
      />
    </SettingsDialog>
  );

  if (brainVersion() === 'v2') {
    return (
      <>
        <V2Shell
          orConnected={orConnected}
          orError={orError}
          toast={toast}
          onDismissToast={dismissToast}
          onConnectOpenRouter={connectOpenRouter}
          mcpInfo={mcpInfo}
          mcpError={mcpError}
          instanceName={daemon.instance ?? null}
          daemonStatus={daemon.status}
          query={query}
          onQueryChange={setQuery}
          results={results}
          searchState={searchState}
          searchError={searchError}
          onSelectResult={(r) => openAtom(r.id, r.title)}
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
                    <button key={i.id} type="button" role="listitem" onClick={() => openAtom(i.id, i.title)}>{i.title}</button>
                  ))}
                </div>
              )}
            </>
          ) : undefined}
          selected={selected}
          detail={detail}
          onRetryDetail={retryDetail}
          inspectRequest={inspectRequest}
          selectedInGraph={selected !== null && atoms.some((a) => a.id === selected.id)}
          onOpenAtom={openAtom}
          canWrite={canWrite}
          synthesizer={synthesizer}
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
          availableViews={['repos', 'ontology', 'store']}
          renderView={(v) => {
            if (v === 'ontology') return workSurface('ontology');
            if (v === 'settings') return <SettingsScreen />;
            return v === 'store' ? <StoreScreen /> : <RepoBrowser onOpenAtom={openAtom} />;
          }}
          themePref={themeCtl.pref}
          onThemePref={themeCtl.setPref}
          reduceEffects={reduceFx}
          onReduceEffects={setReduceFx}
          onPanelInset={setPanelInset}
          renderSurface={workSurface}
        />
        {settingsDialog}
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
        onSelectResult={(r) => openAtom(r.id, r.title)}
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
            pulse={{ subscribe: subscribePulse }}
            ontology={ontologyProps}
            ask={askProps}
            store={storeProps}
          />
        </section>
      </main>
      <div className="next-inspector">
        <Inspector
          atom={inspectorAtom}
          detailLoading={detail?.status === 'loading'}
          detailError={detail?.status === 'error' ? detail.error : null}
          onRetryDetail={retryDetail}
          mode={selected ? 'pinned' : 'preview'}
          classes={inspectorClasses}
          onPromote={async (atomId, classId) => {
            await api.promoteAtomToOntology(atomId, classId);
            await loadOntologyClasses();
          }}
          onOpenSource={(a) => {
            if (!a.sourceUrl) return;
            setToast(null);
            api.openFile(a.sourceUrl).catch((e) =>
              setToast({ ok: false, text: `Could not open the source file: ${api.errorText(e)}` }));
          }}
          onClose={() => setSelected(null)}
        />
      </div>
      {toast && (
        <div className={`v2-toast${toast.ok ? '' : ' v2-err'}`} style={{ position: 'fixed' }} role={toast.ok ? 'status' : 'alert'}>
          <span>{toast.text}</span>
          <button type="button" onClick={dismissToast}>dismiss</button>
        </div>
      )}
      {settingsDialog}
    </div>
  );
}
