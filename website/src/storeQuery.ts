/** Store view filters mapped to `/api/db/atoms`, and its rows mapped back. Pure. */
import { memoryTierLabel, type MemoryTierLabel } from './memoryTier.ts';

export const STORE_PAGE = 50;

export type StoreColumn = 'title' | 'tier' | 'corpus_tier' | 'lane' | 'source' | 'indexed_at';
/** Memory tier is derived from access time and corpus, so no column sorts by it. */
export type SortColumn = Exclude<StoreColumn, 'tier'>;
export type SortDirection = 'asc' | 'desc';

export interface StoreFilters {
  search: string;
  lane: 'trusted' | 'quarantine' | 'all';
  /** Memory tier. */
  tier: 'hot' | 'warm' | 'cold' | 'all';
  source: string;
  sortColumn: SortColumn;
  sortDirection: SortDirection;
  /** Zero-based. */
  page: number;
}

export interface StoreRow {
  id: string;
  title: string | null;
  tier: MemoryTierLabel;
  corpus_tier: string | null;
  lane: string | null;
  source: string | null;
  indexed_at: string | null;
  quarantine_reason: string | null;
}

const SORT_KEY: Record<SortColumn, string> = {
  title: 'title',
  corpus_tier: 'corpus_tier',
  lane: 'trust_lane',
  source: 'source',
  indexed_at: 'indexed_at',
};

/** Sortable columns, in table order. */
export const SORT_COLUMNS = Object.keys(SORT_KEY) as SortColumn[];

export function storeRequest(f: StoreFilters) {
  return {
    sort: SORT_KEY[f.sortColumn],
    dir: f.sortDirection,
    q: f.search || undefined,
    lane: f.lane === 'all' ? undefined : f.lane,
    tier: f.tier === 'all' ? undefined : f.tier,
    source: f.source === 'all' ? undefined : f.source,
    limit: STORE_PAGE,
    offset: f.page * STORE_PAGE,
  };
}

const str = (v: unknown): string | null => (typeof v === 'string' && v !== '' ? v : null);

export function storeRow(row: Record<string, unknown>): StoreRow {
  return {
    id: String(row.id),
    title: str(row.title),
    tier: memoryTierLabel(row.memory_tier),
    corpus_tier: str(row.corpus_tier),
    lane: str(row.trust_lane),
    source: str(row.source),
    indexed_at: str(row.indexed_at),
    quarantine_reason: str(row.quarantine_reason),
  };
}
