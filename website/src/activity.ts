/** Pulse data: the activity cursor and the server-side counts. Pure. */
import type { ActivityEvent, ActivityPage, StatusResponse } from './types';

/** Events kept in the UI; matches the daemon's ring buffer. */
export const ACTIVITY_CAP = 64;

export interface ActivityFeed {
  cursor: number;
  /** Newest first. */
  events: readonly ActivityEvent[];
}

export const EMPTY_FEED: ActivityFeed = { cursor: 0, events: [] };

/**
 * Fold one poll into the feed. A `next_seq` behind the cursor means the daemon
 * restarted: the feed resets and the caller polls again from 0.
 */
export function applyActivityPage(feed: ActivityFeed, page: ActivityPage): { feed: ActivityFeed; restarted: boolean } {
  if (page.next_seq < feed.cursor) return { feed: EMPTY_FEED, restarted: true };
  const fresh = page.events.filter((e) => e.seq >= feed.cursor).sort((a, b) => b.seq - a.seq);
  return {
    feed: { cursor: page.next_seq, events: [...fresh, ...feed.events].slice(0, ACTIVITY_CAP) },
    restarted: false,
  };
}

export interface PulseStats {
  total: number | null;
  trusted: number | null;
  quarantine: number | null;
  hot: number | null;
  warm: number | null;
  cold: number | null;
}

/** A count the server did not send stays `null`, so it never reads as zero. */
export function pulseStats(status: StatusResponse): PulseStats {
  return {
    total: status.atoms ?? null,
    trusted: status.brain?.trusted_count ?? null,
    quarantine: status.brain?.quarantine_count ?? null,
    hot: status.memory?.hot ?? null,
    warm: status.memory?.warm ?? null,
    cold: status.memory?.cold ?? null,
  };
}
