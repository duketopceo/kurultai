import { useCallback, useEffect, useMemo, useState } from 'react';
import * as api from '../api';
import type { OntologyResponse } from '../types';
import {
  bulkFailures,
  describeProposal,
  localDayBoundUtc,
  proposalApplyTier,
  selectionAfterBulk,
} from '../proposals';

/**
 * O3 review queue (#118): agents propose ontology changes; humans approve or
 * reject here. Approvals mutate the ontology — the parent re-fetches it.
 */
export function ProposalsPanel({
  onOntologyChanged,
}: {
  onOntologyChanged?: (onto: OntologyResponse) => void;
}) {
  const [proposals, setProposals] = useState<api.OntologyProposal[]>([]);
  const [showDecided, setShowDecided] = useState(false);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [bulkBusy, setBulkBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [refreshVersion, setRefreshVersion] = useState(0);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [bulkSummary, setBulkSummary] = useState<api.BulkDecideSummary | null>(null);
  const [filterProposer, setFilterProposer] = useState('');
  const [filterKind, setFilterKind] = useState('');
  const [filterDateFrom, setFilterDateFrom] = useState('');
  const [filterDateTo, setFilterDateTo] = useState('');

  const listFilters = useMemo((): api.OntologyProposalListFilters => {
    return {
      proposer: filterProposer.trim() || undefined,
      kind: filterKind.trim() || undefined,
      createdAfter: localDayBoundUtc(filterDateFrom, 'start'),
      createdBefore: localDayBoundUtc(filterDateTo, 'end'),
    };
  }, [filterProposer, filterKind, filterDateFrom, filterDateTo]);

  const refresh = useCallback(() => {
    setRefreshVersion((v) => v + 1);
  }, []);

  useEffect(() => {
    const controller = new AbortController();
    let running = false;
    const poll = async () => {
      if (running || controller.signal.aborted) return;
      running = true;
      try {
        const list = await api.fetchOntologyProposals(
          showDecided ? undefined : 'pending',
          showDecided ? 50 : 100,
          controller.signal,
          listFilters,
        );
        if (!controller.signal.aborted) {
          setProposals(list);
          setError(null);
          setSelected((prev) => {
            const ids = new Set(list.map((p) => p.id));
            const next = new Set<string>();
            for (const id of prev) {
              if (ids.has(id)) next.add(id);
            }
            return next;
          });
        }
      } catch {
        // Keep the last snapshot during transient failures.
      } finally {
        running = false;
      }
    };
    void poll();
    const timer = window.setInterval(() => void poll(), 15000);
    return () => {
      controller.abort();
      window.clearInterval(timer);
    };
  }, [showDecided, refreshVersion, listFilters]);

  const pending = proposals.filter((p) => p.status === 'pending');
  const pendingIds = useMemo(() => new Set(pending.map((p) => p.id)), [pending]);
  const allPendingSelected =
    pending.length > 0 && pending.every((p) => selected.has(p.id));

  const toggleSelect = useCallback((id: string) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }, []);

  const toggleSelectAll = useCallback(() => {
    setSelected((prev) => {
      if (allPendingSelected) {
        const next = new Set(prev);
        for (const id of pendingIds) next.delete(id);
        return next;
      }
      const next = new Set(prev);
      for (const id of pendingIds) next.add(id);
      return next;
    });
  }, [allPendingSelected, pendingIds]);

  const onDecide = useCallback(
    async (id: string, action: 'approve' | 'reject') => {
      setBusyId(id);
      setError(null);
      setBulkSummary(null);
      try {
        await api.decideOntologyProposal(id, action);
        if (action === 'approve' && onOntologyChanged) {
          const onto = await api.fetchOntology();
          onOntologyChanged(onto);
        }
        refresh();
      } catch (e) {
        setError(e instanceof Error ? e.message : 'decide failed');
      } finally {
        setBusyId(null);
      }
    },
    [onOntologyChanged, refresh],
  );

  const onBulkDecide = useCallback(
    async (action: 'approve' | 'reject') => {
      const ids = [...selected].filter((id) => pendingIds.has(id));
      if (ids.length === 0) return;
      const verb = action === 'approve' ? 'Approve' : 'Reject';
      if (!window.confirm(`${verb} ${ids.length} selected proposal(s)?`)) return;

      setBulkBusy(true);
      setError(null);
      setBulkSummary(null);
      try {
        const summary = await api.decideOntologyProposalsBulk({ action, ids });
        setBulkSummary(summary);
        setSelected((prev) => selectionAfterBulk(prev, summary.results));
        if (action === 'approve' && summary.approved > 0 && onOntologyChanged) {
          const onto = await api.fetchOntology();
          onOntologyChanged(onto);
        }
        refresh();
      } catch (e) {
        setError(e instanceof Error ? e.message : 'bulk decide failed');
      } finally {
        setBulkBusy(false);
      }
    },
    [selected, pendingIds, onOntologyChanged, refresh],
  );

  const selectedCount = [...selected].filter((id) => pendingIds.has(id)).length;

  return (
    <section className="panel chrome-panel proposals-panel" aria-label="Ontology review queue">
      <header className="panel-head">
        <h2>Review queue{pending.length > 0 ? ` (${pending.length})` : ''}</h2>
        <button
          type="button"
          className="ghost"
          onClick={() => setShowDecided((v) => !v)}
          aria-pressed={showDecided}
        >
          {showDecided ? 'Pending only' : 'History'}
        </button>
      </header>
      <p className="muted proposals-caption">
        Agent-proposed ontology changes — nothing mutates until you decide.
      </p>
      <div className="proposals-filters" role="search" aria-label="Filter proposals">
        <label className="proposals-filter">
          <span>Proposer</span>
          <input
            type="search"
            value={filterProposer}
            onChange={(e) => setFilterProposer(e.target.value)}
            placeholder="agent codename"
            autoComplete="off"
          />
        </label>
        <label className="proposals-filter">
          <span>Kind</span>
          <select value={filterKind} onChange={(e) => setFilterKind(e.target.value)}>
            <option value="">All</option>
            <option value="class">Class</option>
            <option value="entity">Entity</option>
            <option value="link">Link</option>
          </select>
        </label>
        <label className="proposals-filter">
          <span>From</span>
          <input
            type="date"
            value={filterDateFrom}
            onChange={(e) => setFilterDateFrom(e.target.value)}
          />
        </label>
        <label className="proposals-filter">
          <span>To</span>
          <input
            type="date"
            value={filterDateTo}
            onChange={(e) => setFilterDateTo(e.target.value)}
          />
        </label>
      </div>
      {!showDecided && pending.length > 0 && (
        <div className="proposals-bulk-bar">
          <label className="proposals-select-all">
            <input
              type="checkbox"
              checked={allPendingSelected}
              onChange={toggleSelectAll}
              disabled={bulkBusy}
            />
            Select all ({pending.length})
          </label>
          <button
            type="button"
            className="proposal-approve"
            disabled={bulkBusy || selectedCount === 0}
            onClick={() => void onBulkDecide('approve')}
          >
            Approve selected{selectedCount > 0 ? ` (${selectedCount})` : ''}
          </button>
          <button
            type="button"
            className="proposal-reject"
            disabled={bulkBusy || selectedCount === 0}
            onClick={() => void onBulkDecide('reject')}
          >
            Reject selected{selectedCount > 0 ? ` (${selectedCount})` : ''}
          </button>
        </div>
      )}
      {bulkSummary && (
        <p className="proposals-bulk-summary" role="status">
          Bulk: {bulkSummary.approved} approved, {bulkSummary.rejected} rejected,{' '}
          {bulkSummary.failed} failed.
          {bulkSummary.truncated ? ' Limit reached: more proposals still match.' : ''}
        </p>
      )}
      {bulkSummary && bulkSummary.failed > 0 && (
        <ul className="proposals-bulk-failures" role="alert">
          {bulkFailures(bulkSummary.results).map((f) => {
            const p = proposals.find((x) => x.id === f.id);
            return (
              <li key={f.id} className="proposals-error">
                {p ? describeProposal(p) : f.id}: {f.error}
              </li>
            );
          })}
        </ul>
      )}
      {error && <p className="proposals-error" role="alert">{error}</p>}
      {proposals.length === 0 && (
        <p className="muted">No {showDecided ? '' : 'pending '}proposals.</p>
      )}
      <ul className="proposals-list">
        {proposals.map((p) => (
          <li key={p.id} className={`proposal proposal-${p.status}`}>
            {p.status === 'pending' && !showDecided && (
              <input
                type="checkbox"
                className="proposal-select"
                checked={selected.has(p.id)}
                onChange={() => toggleSelect(p.id)}
                disabled={bulkBusy}
                aria-label={`Select proposal ${describeProposal(p)}`}
              />
            )}
            <div className="proposal-body">
              <div className="proposal-head">
                <span className="proposal-kind">
                  {p.kind.replace('_', ' ')} · {proposalApplyTier(p)}
                </span>
                <span className="proposal-desc">{api.describeProposal(p)}</span>
              </div>
              <span className="proposal-meta">
                by {p.proposed_by}
                {p.reason ? ` · ${p.reason}` : ''}
                {p.status !== 'pending' && p.decided_by
                  ? ` · ${p.status} by ${p.decided_by}`
                  : ''}
              </span>
              {p.status === 'pending' && (
                <div className="proposal-actions">
                  <button
                    type="button"
                    className="proposal-approve"
                    disabled={busyId === p.id || bulkBusy}
                    onClick={() => void onDecide(p.id, 'approve')}
                  >
                    Approve
                  </button>
                  <button
                    type="button"
                    className="proposal-reject"
                    disabled={busyId === p.id || bulkBusy}
                    onClick={() => void onDecide(p.id, 'reject')}
                  >
                    Reject
                  </button>
                </div>
              )}
            </div>
          </li>
        ))}
      </ul>
    </section>
  );
}