/**
 * O3 proposal-queue shared shape + presentation helpers (#118).
 * Pure module — no fetch/auth imports so node --test can exercise it.
 */

export type OntologyProposal = {
  id: string;
  /** `promote_atom` | `new_link` | `new_entity`. */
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
      return 'class';
    case 'new_link':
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
    case 'new_link':
      return `${pl.from_id ?? '?'} —${pl.rel ?? '?'}→ ${pl.to_id ?? '?'}`;
    case 'new_entity':
      return `${pl.entity_kind ?? 'entity'} “${pl.name ?? pl.id ?? '?'}”`;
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
