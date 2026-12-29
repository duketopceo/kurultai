/** Full-canvas Store view: binds `StoreView` to `/api/db/atoms` and the full-atom read. */
import { useEffect, useState } from 'react';
import { fetchAtom, fetchDbTable, loadErrorText } from '../api';
import { storeRequest, storeRow, type StoreFilters, type StoreRow } from '../storeQuery';
import StoreView, { type StoreDetail } from './gen/store-db/store-view';

const FIRST: StoreFilters = {
  search: '', lane: 'all', tier: 'all', source: 'all',
  sortColumn: 'indexed_at', sortDirection: 'desc', page: 0,
};

interface Page {
  rows: StoreRow[];
  total: number;
  sources: string[];
  stats: { source: string; atoms: number; last_indexed: string | null }[];
  /** The filters these rows answer; anything else on screen is still loading. */
  filters: StoreFilters | null;
  error: string | null;
}

export function StoreScreen() {
  const [filters, setFilters] = useState<StoreFilters>(FIRST);
  const [page, setPage] = useState<Page>({ rows: [], total: 0, sources: [], stats: [], filters: null, error: null });
  const [openId, setOpenId] = useState<string | null>(null);
  const [detail, setDetail] = useState<StoreDetail | null>(null);
  const [detailAttempt, setDetailAttempt] = useState(0);
  const loading = page.filters !== filters;

  useEffect(() => {
    const ac = new AbortController();
    fetchDbTable('atoms', storeRequest(filters), ac.signal).then(
      (data) => {
        if (ac.signal.aborted) return;
        setPage({ rows: data.rows.map(storeRow), total: data.total, sources: data.sources ?? [], stats: data.source_stats ?? [], filters, error: null });
      },
      (e) => {
        if (ac.signal.aborted) return;
        setPage((p) => ({ ...p, filters, error: loadErrorText(e, 'Store') }));
      },
    );
    return () => ac.abort();
  }, [filters]);

  useEffect(() => {
    if (!openId) return;
    const ac = new AbortController();
    setDetail({ status: 'loading' });
    fetchAtom(openId, ac.signal).then(
      (atom) => { if (!ac.signal.aborted) setDetail({ status: 'ready', atom }); },
      (e) => { if (!ac.signal.aborted) setDetail({ status: 'error', error: loadErrorText(e, 'Reading atoms') }); },
    );
    return () => ac.abort();
  }, [openId, detailAttempt]);

  return (
    <div className="v2-store">
      {page.stats.length > 0 && (
        <ul className="v2-source-stats" aria-label="Atoms per source">
          {page.stats.map((s) => (
            <li key={s.source} className="v2-meta">
              <strong>{s.source}</strong> {s.atoms.toLocaleString()} · last indexed{' '}
              {s.last_indexed ? new Date(s.last_indexed).toLocaleString() : 'never'}
            </li>
          ))}
        </ul>
      )}
    <StoreView
      rows={page.rows}
      total={page.total}
      sources={page.sources}
      filters={filters}
      loading={loading}
      error={loading ? null : page.error}
      onFilter={(patch) => setFilters((f) => ({ ...f, ...patch }))}
      onSort={(sortColumn, sortDirection) => setFilters((f) => ({ ...f, sortColumn, sortDirection, page: 0 }))}
      onPage={(n) => setFilters((f) => ({ ...f, page: n }))}
      onOpenRow={(row) => {
        // Before the next paint, so the last row's content never shows under this one.
        setDetail({ status: 'loading' });
        setOpenId(row.id);
        setDetailAttempt((n) => n + 1);
      }}
      detail={detail}
      onRetryDetail={() => setDetailAttempt((n) => n + 1)}
    />
    </div>
  );
}
