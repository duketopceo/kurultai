/** Hey board derivations: ordering, reactions, presence age. Pure. */

/** A presence claim older than this is stale. */
export const PRESENCE_STALE_MS = 15 * 60_000;

/** Codename the daemon records for a human admin's posts and reactions. */
export const HUMAN_CODENAME = 'luke';

interface Row {
  id: string;
  agent_id: string;
  agent_codename?: string;
  parent_id?: string | null;
  kind: string;
  content: string;
  created_at: string;
}

export interface Reaction {
  emoji: string;
  count: number;
  reactedByMe: boolean;
}

/** Ascending by created time; the API returns newest first. */
export function sortByCreated<T extends { created_at: string }>(messages: readonly T[]): T[] {
  return [...messages].sort(
    (a, b) => (Date.parse(a.created_at) || 0) - (Date.parse(b.created_at) || 0)
      || a.created_at.localeCompare(b.created_at),
  );
}

/**
 * Messages oldest first, each with the reactions that target it (`parent_id`).
 * One author counts once per emoji.
 */
export function buildTranscript<T extends Row>(
  rows: readonly T[],
  selfCodename: string | null,
): { message: T; reactions: Reaction[] }[] {
  const sorted = sortByCreated(rows);
  const byTarget = new Map<string, Map<string, Map<string, string | undefined>>>();
  for (const row of sorted) {
    if (row.kind !== 'reaction' || !row.parent_id) continue;
    const emojis = byTarget.get(row.parent_id) ?? new Map<string, Map<string, string | undefined>>();
    const authors = emojis.get(row.content) ?? new Map<string, string | undefined>();
    authors.set(row.agent_id, row.agent_codename);
    emojis.set(row.content, authors);
    byTarget.set(row.parent_id, emojis);
  }
  return sorted
    .filter((row) => row.kind !== 'reaction')
    .map((message) => ({
      message,
      reactions: [...(byTarget.get(message.id) ?? [])].map(([emoji, authors]) => ({
        emoji,
        count: authors.size,
        reactedByMe: selfCodename !== null && [...authors.values()].includes(selfCodename),
      })),
    }));
}

export function presenceAge(createdAt: string, now: number): { label: string; stale: boolean } {
  const at = Date.parse(createdAt);
  if (!Number.isFinite(at)) return { label: 'unknown age', stale: true };
  const age = Math.max(0, now - at);
  const minutes = Math.floor(age / 60_000);
  const label = minutes < 1 ? 'just now'
    : minutes < 60 ? `${minutes}m ago`
    : minutes < 24 * 60 ? `${Math.floor(minutes / 60)}h ago`
    : `${Math.floor(minutes / (24 * 60))}d ago`;
  return { label, stale: age > PRESENCE_STALE_MS };
}

/**
 * Latest request wins, per key. An interval poll is skipped while one is pending;
 * an explicit reload always runs and supersedes it.
 */
export function requestGate() {
  const latest = new Map<string, number>();
  const pending = new Set<string>();
  return {
    /** `null` when a poll should be skipped. */
    enter(key: string, poll: boolean): { current: () => boolean; done: () => void } | null {
      if (poll && pending.has(key)) return null;
      const ticket = (latest.get(key) ?? 0) + 1;
      latest.set(key, ticket);
      pending.add(key);
      const current = () => latest.get(key) === ticket;
      return { current, done: () => { if (current()) pending.delete(key); } };
    },
  };
}
