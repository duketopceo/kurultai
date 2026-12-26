/**
 * ONE shell for Brain v2 (`?brain=v2`): the brain canvas is the whole page; Brain | Repos | Ontology are
 * modes of that canvas (segmented control in the single top bar and in Ctrl+K); Inspect, Hey, Pulse, Ask
 * and Store live in ONE resizable right-hand slide-over panel (width remembered). Selecting a node opens
 * the panel on Inspect (cited answer + why-connected). A menu holds settings and the 32-bit toggle.
 */
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import type { Atom } from '../types';
import type { SearchResult, SearchState } from './gen/chrome/chrome';
import { PALETTE_COMMANDS, filterCommands, type PaletteCommand, type SurfaceKey, type ViewKey } from '../brain/v2/palette';
import type { ChainStep } from '../brain/v2/why';
import type { ThemePref } from '../brain/v2/theme';
import { AgentConnectModal } from './AgentConnectModal';
import { AnswerView } from './AnswerView';
import { isTextEntry } from '../textEntry';
import { resultsOpenAfter, watchDismiss, type ResultsEvent } from '../searchPopover';
import type { Answer, FullAtom } from '../types';
import { errorText } from '../api';
import './v2shell.css';
import { Dialog, Loading, Tabs, Toast as ToastView } from '../ui';

export type PanelTab = 'inspect' | Exclude<SurfaceKey, 'ontology'>;
/** The full atom behind the current selection. */
export type AtomDetail =
  | { id: string; status: 'loading' }
  | { id: string; status: 'error'; error: string }
  | { id: string; status: 'ready'; atom: FullAtom };
const TABS: PanelTab[] = ['inspect', 'hey', 'pulse', 'ask', 'store'];
/** The outcome of an action, shown until dismissed (successes also time out). */
export type Toast = { ok: boolean; text: string };
const TOAST_MS = 6_000;
const PANEL_W_KEY = 'kurultai.v2.panelW';
const VIEWS: { key: ViewKey; label: string }[] = [
  { key: 'brain', label: 'Brain' },
  { key: 'repos', label: 'Repos' },
  { key: 'ontology', label: 'Ontology' },
  { key: 'store', label: 'Store' },
];

function readPanelW(): number {
  try {
    const n = Number(window.localStorage.getItem(PANEL_W_KEY));
    if (n >= 300 && n <= 1400) return n;
  } catch { /* storage blocked */ }
  return 400;
}

export interface V2ShellProps {
  brain: ReactNode;
  daemonStatus: 'online' | 'connecting' | 'offline';
  query: string;
  onQueryChange: (q: string) => void;
  results: SearchResult[] | null;
  searchState: SearchState;
  onSelectResult: (r: SearchResult) => void;
  onReset: () => void;
  /** Panel body for hey/pulse/ask/store. Stays mounted; `visible` is false while hidden. */
  renderSurface: (tab: SurfaceKey, visible: boolean, openStore: () => void) => ReactNode;
  /** Views offered in the top-bar switch besides Brain, and their full-canvas bodies. */
  availableViews?: ViewKey[];
  renderView?: (view: Exclude<ViewKey, 'brain'>) => ReactNode;
  onOpenSettings: () => void;
  mode32: boolean;
  onMode32: (on: boolean) => void;
  themePref: ThemePref;
  onThemePref: (p: ThemePref) => void;
  reduceEffects: boolean;
  onReduceEffects: (on: boolean) => void;
  /** Reports how many px the open side panel covers (0 when closed / on narrow screens). */
  onPanelInset?: (px: number) => void;
  selected: Atom | null;
  detail: AtomDetail | null;
  onRetryDetail: () => void;
  /** Bumped to show Inspect again for the same selection. */
  inspectRequest: number;
  /** The selection is part of the loaded graph. */
  selectedInGraph: boolean;
  onOpenAtom: (id: string, title: string) => void;
  searchError: string | null;
  canWrite: boolean | null;
  synthesizer: string | null;
  onCloseSelected: () => void;
  tracing: boolean;
  onStartTrace: () => void;
  onCancelTrace: () => void;
  chain: ChainStep[] | null;
  chainMissing: boolean;
  onAsk: (atom: Atom, signal: AbortSignal) => Promise<Answer>;
  newBadge?: ReactNode;
  /** `null` while unknown. */
  orConnected?: boolean | null;
  orError?: string | null;
  toast?: Toast | null;
  onDismissToast?: () => void;
  onConnectOpenRouter?: () => void;
  mcpInfo?: { enabled: boolean; path: string } | null;
  mcpError?: string | null;
  instanceName?: string | null;
}

export function V2Shell(p: V2ShellProps) {
  const [view, setView] = useState<ViewKey>('brain');
  const [panel, setPanel] = useState<PanelTab | null>(null);
  const [width, setWidth] = useState<number>(() => readPanelW());
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [agentOpen, setAgentOpen] = useState(false);
  const [agentTab, setAgentTab] = useState<'url' | 'mint' | 'oauth'>('url');
  const [menuOpen, setMenuOpen] = useState(false);
  const [pq, setPq] = useState('');
  const [answer, setAnswer] = useState<{ id: string; answer: Answer } | { id: string; error: string } | null>(null);
  const surfaceTab = useRef<SurfaceKey>('hey');
  if (panel && panel !== 'inspect') surfaceTab.current = panel;
  const [asking, setAsking] = useState(false);
  const paletteInput = useRef<HTMLInputElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const searchBox = useRef<HTMLDivElement>(null);
  const [resultsOpen, setResultsOpen] = useState(false);
  const onResults = useCallback((event: ResultsEvent) => setResultsOpen(resultsOpenAfter(event)), []);
  const resultsShown = resultsOpen && !!p.results?.length;
  const views = VIEWS.filter((v) => v.key === 'brain' || p.availableViews?.includes(v.key));

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setPaletteOpen((o) => !o);
      } else if (e.key === 'Escape') {
        setPaletteOpen(false);
        setMenuOpen(false);
        setAgentOpen(false);
        if (!isTextEntry(document.activeElement as HTMLInputElement | null)) setPanel(null);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);
  useEffect(() => {
    if (!menuOpen) return;
    const onDown = (e: PointerEvent) => {
      if (!menu.current?.contains(e.target as Node)) setMenuOpen(false);
    };
    // Capture: the brain canvas stops pointer events from bubbling.
    window.addEventListener('pointerdown', onDown, true);
    return () => window.removeEventListener('pointerdown', onDown, true);
  }, [menuOpen]);
  useEffect(() => {
    if (!resultsShown) return;
    return watchDismiss(window, (node) => !!searchBox.current?.contains(node as Node), onResults);
  }, [resultsShown, onResults]);
  useEffect(() => { onResults('view'); }, [view, onResults]);
  useEffect(() => { if (paletteOpen) onResults('palette'); }, [paletteOpen, onResults]);
  const { toast, onDismissToast } = p;
  useEffect(() => {
    if (!toast?.ok) return;
    const timer = setTimeout(() => onDismissToast?.(), TOAST_MS);
    return () => clearTimeout(timer);
  }, [toast, onDismissToast]);
  useEffect(() => { if (paletteOpen) { setPq(''); setTimeout(() => paletteInput.current?.focus(), 0); } }, [paletteOpen]);
  useEffect(() => { setAnswer(null); }, [p.selected?.id]);
  useEffect(() => { if (p.selected) setPanel('inspect'); }, [p.selected?.id, p.inspectRequest]); // selecting opens Inspect

  const matches = useMemo(() => filterCommands(PALETTE_COMMANDS.filter((c) => !c.view || c.view === 'brain' || c.view === 'settings' || views.some((v) => v.key === c.view)), pq), [pq, views.length]);
  const run = (c: PaletteCommand) => {
    setPaletteOpen(false);
    setMenuOpen(false);
    if (c.surface) setPanel(c.surface as PanelTab);
    else if (c.view === 'store') openStore();
    else if (c.view) setView(c.view);
    else if (c.action === 'settings') p.onOpenSettings();
    else if (c.action === 'mode32') p.onMode32(!p.mode32);
    else if (c.action === 'reset') { setView('brain'); p.onReset(); }
  };

  const openStore = useCallback(() => { setView('store'); setPanel(null); }, []);

  const ask = async (atom: Atom) => {
    setAsking(true);
    const ac = new AbortController();
    try {
      setAnswer({ id: atom.id, answer: await p.onAsk(atom, ac.signal) });
    } catch (e) {
      setAnswer({ id: atom.id, error: errorText(e) });
    } finally {
      setAsking(false);
    }
  };

  const startResize = useCallback((e: React.PointerEvent) => {
    e.preventDefault();
    const move = (ev: PointerEvent) => setWidth(Math.max(300, Math.min(window.innerWidth - 80, window.innerWidth - ev.clientX)));
    const up = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      setWidth((w) => { try { window.localStorage.setItem(PANEL_W_KEY, String(Math.round(w))); } catch { /* ignore */ } return w; });
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
  }, []);

  const { onPanelInset } = p;
  const narrow = typeof window !== 'undefined' && window.innerWidth <= 640;
  const inset = panel && !narrow ? width : 0;
  useEffect(() => { onPanelInset?.(inset); }, [inset, onPanelInset]);

  const statusLabel = p.daemonStatus === 'online' ? 'online' : p.daemonStatus === 'connecting' ? 'connecting' : 'offline';
  const sel = p.selected;
  const detail = sel && p.detail?.id === sel.id ? p.detail : null;
  const full = detail?.status === 'ready' ? detail.atom : null;
  const onMap = p.selectedInGraph && view === 'brain';
  const overlayView = view !== 'brain' ? p.renderView?.(view) : null;

  return (
    <div className="v2-app" data-view={view}>
      <div className="v2-brain" style={{ visibility: overlayView ? 'hidden' : 'visible' }}>{p.brain}</div>
      {overlayView && (
        <div className="v2-view" key={view} style={{ paddingRight: inset ? `min(${inset}px, calc(100% - 80px))` : undefined }}>
          {overlayView}
        </div>
      )}

      <div className="v2-top">
        <div className="v2-search" ref={searchBox}>
          <input
            type="search"
            aria-label="Search memory"
            placeholder="search memory"
            value={p.query}
            onChange={(e) => { p.onQueryChange(e.target.value); onResults('type'); }}
            onFocus={() => onResults('focus')}
            onClick={() => onResults('focus')}
            onKeyDown={(e) => { if (e.key === 'Escape') p.onReset(); }}
          />
          {(p.query || p.results) && (
            <button type="button" className="v2-clear" aria-label="Clear search and reset view" onClick={p.onReset}>
              clear
            </button>
          )}
          {p.searchState === 'loading' && <span className="v2-meta">searching</span>}
          {p.searchError && <span className="v2-meta v2-err" role="alert">search failed: {p.searchError}</span>}
          {p.searchState === 'idle' && p.results?.length === 0 && <span className="v2-meta">no matches</span>}
          {resultsShown && p.results && (
            <ul className="v2-results" role="listbox">
              {p.results.slice(0, 8).map((r) => (
                <li key={r.id}>
                  <button type="button" role="option" aria-selected="false" onClick={() => { onResults('select'); p.onSelectResult(r); }}>
                    {r.title}
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
        <Tabs label="View" className="v2-seg" value={view} options={views} onChange={setView} />
        <div className="v2-right">
          {p.newBadge}
          <button type="button" className="v2-panel-toggle" aria-pressed={panel !== null} onClick={() => setPanel((t) => (t ? null : sel ? 'inspect' : 'hey'))}>panel</button>
          <span className={`v2-dot v2-dot-${p.daemonStatus}`} role="status" aria-label={`daemon ${statusLabel}`} title={statusLabel} />
          <div ref={menu}>
          <button type="button" className="v2-menu" aria-haspopup="menu" aria-expanded={menuOpen} onClick={() => setMenuOpen((o) => !o)}>
            menu
          </button>
          {menuOpen && (
            <div className="v2-menu-pop" role="menu">
              <div className="v2-menu-sect">Connect</div>
              <button
                type="button"
                role="menuitem"
                onClick={() => { setMenuOpen(false); setAgentTab('url'); setAgentOpen(true); }}
              >
                <span>Agents &amp; tokens</span>
                <span className="v2-meta">connect</span>
              </button>
              <a
                className="v2-menu-link"
                role="menuitem"
                href="/connect"
                target="_blank"
                rel="noreferrer"
                onClick={() => setMenuOpen(false)}
              >
                <span>Approve device</span>
                <span className="v2-meta">/connect</span>
              </a>
              {p.orError && <span className="v2-meta v2-err" role="alert">OpenRouter status unavailable: {p.orError}</span>}
              {p.onConnectOpenRouter && !p.orConnected && p.canWrite === false && (
                <span className="v2-meta" role="note">Connect OpenRouter needs an admin sign-in</span>
              )}
              {p.onConnectOpenRouter && (p.orConnected || p.canWrite) && (
                <button type="button" role="menuitem" disabled={p.orConnected === true} onClick={() => { setMenuOpen(false); p.onConnectOpenRouter?.(); }}>
                  <span>{p.orConnected ? 'OpenRouter connected' : 'Connect OpenRouter'}</span>
                </button>
              )}

              <div className="v2-menu-sep" role="separator" />
              <div className="v2-menu-sect">Daemon</div>
              <button type="button" role="menuitem" onClick={() => { setMenuOpen(false); setPanel(null); setView('settings'); }}>
                <span>Settings</span>
              </button>
              <button type="button" role="menuitem" onClick={() => { setMenuOpen(false); p.onOpenSettings(); }}>
                <span>Access &amp; status</span>
                {p.instanceName && <span className="v2-meta">{p.instanceName}</span>}
              </button>
              <button type="button" role="menuitem" onClick={() => { setMenuOpen(false); setPaletteOpen(true); }}>
                <span>Command palette</span>
                <span className="v2-meta">ctrl+k</span>
              </button>

              <div className="v2-menu-sep" role="separator" />
              <div className="v2-menu-sect">Display</div>
              <div className="v2-themes" role="group" aria-label="Theme">
                {(['light', 'dark', 'system'] as ThemePref[]).map((t) => (
                  <button key={t} type="button" aria-pressed={p.themePref === t} className={p.themePref === t ? 'on' : ''} onClick={() => p.onThemePref(t)}>{t}</button>
                ))}
              </div>
              <label className="v2-switch" role="menuitemcheckbox" aria-checked={p.reduceEffects}>
                <input type="checkbox" checked={p.reduceEffects} onChange={(e) => p.onReduceEffects(e.target.checked)} />
                <span>reduce effects</span>
              </label>
              <label className="v2-switch" role="menuitemcheckbox" aria-checked={p.mode32}>
                <input type="checkbox" checked={p.mode32} onChange={(e) => p.onMode32(e.target.checked)} />
                <span>32-bit mode</span>
              </label>
            </div>
          )}
          </div>
        </div>
      </div>

      {p.toast && <ToastView toast={p.toast} onDismiss={() => p.onDismissToast?.()} />}

      <aside className="v2-panel" style={{ width }} aria-label="Side panel" hidden={!panel}>
        <div className="v2-grip" role="separator" aria-orientation="vertical" aria-label="Resize panel" onPointerDown={startResize} />
        <header className="v2-panel-head">
          <Tabs label="Panel" className="v2-tabs" value={panel} options={TABS.filter((t) => t !== 'inspect' || sel).map((t) => ({ key: t, label: t }))} onChange={setPanel} />
          <button type="button" aria-label="Close panel" onClick={() => setPanel(null)}>close</button>
        </header>
        <div className="v2-panel-body">
          {panel === 'inspect' && sel && (
            <div className="v2-inspect">
              <strong>{full?.title || sel.title}</strong>
              {!full && detail?.status !== 'error' && <Loading what="memory" />}
              {detail?.status === 'error' && (
                <p className="v2-err" role="alert">
                  Could not load this memory: {detail.error}{' '}
                  <button type="button" onClick={p.onRetryDetail}>retry</button>
                </p>
              )}
              {full && (
                <>
                  <p className="v2-meta">{full.source} · {full.memory_tier} · {full.trust_lane}</p>
                  <p className="v2-meta v2-wrap">{full.source_id}</p>
                  {full.tags.length > 0 && <p className="v2-meta v2-wrap">{full.tags.join(', ')}</p>}
                  <div className="v2-content">{full.content || 'This memory has no content.'}</div>
                </>
              )}
              <div className="v2-actions">
                <button type="button" disabled={asking} onClick={() => void ask(sel)}>{asking ? 'asking' : 'explain'}</button>
                {onMap && (p.tracing
                  ? <button type="button" onClick={p.onCancelTrace}>cancel trace</button>
                  : <button type="button" onClick={p.onStartTrace}>trace to another node</button>)}
                <button type="button" onClick={p.onCloseSelected}>deselect</button>
              </div>
              {!onMap && <p className="v2-meta">not shown on the brain map</p>}
              {onMap && p.tracing && <p className="v2-meta">Pick a second node to see why they are connected.</p>}
              {answer && answer.id === sel.id && (
                <section className="v2-answer" aria-live="polite">
                  {'answer' in answer
                    ? <AnswerView
                        answer={answer.answer}
                        configured={p.synthesizer}
                        canWrite={p.canWrite}
                        onOpenAtom={p.onOpenAtom}
                        onConnectOpenRouter={p.onConnectOpenRouter}
                      />
                    : <p className="v2-err" role="alert">{answer.error}</p>}
                </section>
              )}
              {p.chain && (
                <section className="v2-chain" aria-label="Why connected">
                  <h3>why connected</h3>
                  <ol>
                    {p.chain.map((st) => (
                      <li key={st.id}>{st.via.length > 0 && <span className="v2-via">via {st.via.slice(0, 3).join(', ')}</span>}{st.title}</li>
                    ))}
                  </ol>
                </section>
              )}
              {p.chainMissing && <p className="v2-meta">No path over the loaded edges. Load a higher tier to widen the graph.</p>}
            </div>
          )}
          {/* Mounted for the whole session: drafts and answers survive tab switches. */}
          <div className="v2-surface" hidden={!panel || panel === 'inspect'}>
            {p.renderSurface(surfaceTab.current, panel !== null && panel !== 'inspect', openStore)}
          </div>
        </div>
      </aside>

      {agentOpen && (
        <AgentConnectModal
          mcpPath={p.mcpInfo?.path ?? '/mcp'}
          mcpEnabled={p.mcpInfo?.enabled ?? null}
          mcpError={p.mcpError}
          instanceName={p.instanceName}
          initialTab={agentTab}
          onClose={() => setAgentOpen(false)}
        />
      )}

      {paletteOpen && (
        <Dialog label="Command palette" onClose={() => setPaletteOpen(false)} scrimClassName="v2-scrim" className="v2-palette">
            <input
              ref={paletteInput}
              aria-label="Command"
              placeholder="go to..."
              value={pq}
              onChange={(e) => setPq(e.target.value)}
              onKeyDown={(e) => { if (e.key === 'Enter' && matches[0]) run(matches[0]); }}
            />
            <ul>
              {matches.map((c) => (
                <li key={c.id}><button type="button" onClick={() => run(c)}>{c.label}<span className="v2-meta">{c.hint}</span></button></li>
              ))}
              {matches.length === 0 && <li className="v2-meta">no match</li>}
            </ul>
        </Dialog>
      )}
    </div>
  );
}
