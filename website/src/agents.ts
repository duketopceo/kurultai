/** Agent roster presentation. Pure. */
import type { RegisteredAgent } from './api.ts';

const plural = (n: number, word: string): string => `${n} ${word}${n === 1 ? '' : 's'}`;

export function agentSummary(a: RegisteredAgent): string {
  const refreshed = a.last_refresh ? `refreshed ${a.last_refresh.slice(0, 10)}` : 'never refreshed';
  return `${plural(a.seat_count, 'seat')} · ${plural(a.grant_count, 'OAuth grant')} · ${refreshed}`;
}
