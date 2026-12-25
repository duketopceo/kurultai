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
}

export function StoreScreen() {
  const [filters, setFilters] = useState<StoreFilters>(FIRST);
  const [page, setPage] = useState<Page>({ rows: [], total: 0, sources: [] });
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [openId, setOpenId] = useState<string | null>(null);
  const [detail, setDetail] = useState<StoreDetail | null>(null);
  const [detailAttempt, setDetailAttempt] = useState(0);

  useEffect(() => {
    const ac = new AbortController();
    setLoading(true);
    setError(null);
    fetchDbTable('atoms', storeRequest(filters), ac.signal).then(
      (data) => {
        if (ac.signal.aborted) return;
        setPage({ rows: data.rows.map(storeRow), total: data.total, sources: data.sources ?? [] });
        setLoading(false);
      },
      (e) => {
        if (ac.signal.aborted) return;
        setError(loadErrorText(e, 'Store'));
        setLoading(false);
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
    <StoreView
      rows={page.rows}
      total={page.total}
      sources={page.sources}
      filters={filters}
      loading={loading}
      error={error}
      onFilter={(patch) => setFilters((f) => ({ ...f, ...patch }))}
      onSort={(sortColumn, sortDirection) => setFilters((f) => ({ ...f, sortColumn, sortDirection, page: 0 }))}
      onPage={(n) => setFilters((f) => ({ ...f, page: n }))}
      onOpenRow={(row) => { setOpenId(row.id); setDetailAttempt((n) => n + 1); }}
      detail={detail}
      onRetryDetail={() => setDetailAttempt((n) => n + 1)}
    />
  );
}
