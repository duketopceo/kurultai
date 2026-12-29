/** How an answer's parts are shown. Pure. */
import type { Citation } from './types';

export type CitationTarget =
  | { kind: 'atom'; id: string }
  | { kind: 'url'; href: string }
  | { kind: 'none' };

/** Stored atoms open in Inspect; web hits link out, over http(s) only. */
export function citationTarget(citation: Citation): CitationTarget {
  if (citation.atom_id) return { kind: 'atom', id: citation.atom_id };
  if (citation.url && /^https?:\/\//i.test(citation.url)) return { kind: 'url', href: citation.url };
  return { kind: 'none' };
}

export function confidenceLabel(confidence: number): string {
  if (!Number.isFinite(confidence)) return 'unknown';
  return `${Math.round(Math.min(1, Math.max(0, confidence)) * 100)}%`;
}
