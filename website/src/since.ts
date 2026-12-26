/** Timeline filter for the legacy shell: keep atoms newer than a point between the oldest atom and now. */

interface Dated {
  indexed_at?: string | null;
  last_accessed_at?: string | null;
}

function dateValue(atom: Dated): number {
  const d = Date.parse(atom.indexed_at || atom.last_accessed_at || '');
  return Number.isFinite(d) ? d : 0;
}

/** `since` runs 0..1; undated atoms always stay. */
export function filterSince<T extends Dated>(atoms: T[], since: number, now = Date.now()): T[] {
  if (!(since > 0) || !atoms.length) return atoms;
  const min = atoms.reduce((m, a) => {
    const d = dateValue(a);
    return d && d < m ? d : m;
  }, Infinity);
  if (!Number.isFinite(min)) return atoms;
  const cutoff = min + (now - min) * (1 - since);
  return atoms.filter((a) => !dateValue(a) || dateValue(a) >= cutoff);
}
