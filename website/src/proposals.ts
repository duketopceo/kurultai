/**
 * O3 proposal-queue shared shape + presentation helpers (#118).
 * Pure module — no fetch/auth imports so node --test can exercise it.
 */

export type OntologyProposal = {
  id: string;
  /** `promote_atom` | `new_link` | `new_entity` | `propose_memory_link` | `propose_class`. */
  kind: string;
  /** Kind-specific params (atom_id/class_id, from/to/rel, entity fields). */
  payload: Record<string, unknown>;
  status: 'pending' | 'approved' | 'rejected' | string;
  proposed_by: string;
  reason?: string | null;
  created_at: string;
  decided_by?: string | null;
  decided_at?: string | null;
};

/** Semantic tier for UI filters (mirrors server `proposal_apply_tier`). */
export function proposalApplyTier(p: OntologyProposal): string {
  switch (p.kind) {
    case 'promote_atom':
    case 'propose_class':
      return 'class';
    case 'new_link':
    case 'propose_memory_link':
      return 'link';
    case 'new_entity':
      return p.payload?.entity_kind === 'class' ? 'class' : 'entity';
    default:
      return 'other';
  }
}

/** One-line human summary of a proposal payload for the review queue. */
export function describeProposal(p: OntologyProposal): string {
  const pl = p.payload ?? {};
  switch (p.kind) {
    case 'promote_atom':
      return `${pl.atom_id ?? '?'} → ${pl.class_id ?? '?'}`;
    case 'new_link': {
      // Document ids are hashes; the classifier quotes the title in `reason`.
      // Only the classifier's own reason is trusted for this.
      const title = p.proposed_by === 'auto-classify' && String(pl.from_id ?? '').startsWith('ent:doc-')
        ? /“(.*)”/.exec(p.reason ?? '')?.[1]
        : undefined;
      if (title) return `“${title}” —${pl.rel ?? '?'}→ ${pl.to_id ?? '?'}`;
      return `${pl.from_id ?? '?'} —${pl.rel ?? '?'}→ ${pl.to_id ?? '?'}`;
    }
    case 'new_entity':
      return `${pl.entity_kind ?? 'entity'} “${pl.name ?? pl.id ?? '?'}”${pl.class_id ? ` → ${pl.class_id}` : ''}`;
    case 'propose_memory_link': {
      const rel = pl.rel ?? 'associates_with';
      return `${pl.from_atom_id ?? '?'} —${rel}→ ${pl.to_atom_id ?? '?'}`;
    }
    case 'propose_class':
      return `class “${pl.name ?? pl.id ?? '?'}”${pl.parent_class_id ? ` ⊂ ${pl.parent_class_id}` : ''}`;
    default:
      return JSON.stringify(pl).slice(0, 80);
  }
}

export type BulkDecideResult = { id: string; outcome: string; error?: string | null };

/** Items the server could not decide, with the reason for each. */
export function bulkFailures(results: BulkDecideResult[]): Array<{ id: string; error: string }> {
  return results.flatMap((r) => (r.error ? [{ id: r.id, error: r.error }] : []));
}

/** Drop decided ids from the selection; failed and unsent ones stay selected. */
export function selectionAfterBulk(
  selected: ReadonlySet<string>,
  results: BulkDecideResult[],
): Set<string> {
  const next = new Set(selected);
  for (const r of results) {
    if (!r.error) next.delete(r.id);
  }
  return next;
}

/**
 * A date input value is a local day; the server compares `YYYY-MM-DD HH:MM:SS`
 * UTC strings. Returns the UTC timestamp of that local day's first or last second.
 */
export function localDayBoundUtc(day: string, edge: 'start' | 'end'): string | undefined {
  const at = new Date(`${day.trim()}T${edge === 'start' ? '00:00:00' : '23:59:59'}`);
  if (Number.isNaN(at.getTime())) return undefined;
  return at.toISOString().slice(0, 19).replace('T', ' ');
}
