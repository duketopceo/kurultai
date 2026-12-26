/** localStorage that never throws: private mode, blocked storage and quota errors read as absent. */

import { LOAD_TIER_CAPS, type LoadTier } from './types.ts';

export function safeGet(key: string): string | null {
  try {
    return globalThis.localStorage.getItem(key);
  } catch {
    return null;
  }
}

/** `false` when the value could not be stored. */
export function safeSet(key: string, value: string): boolean {
  try {
    globalThis.localStorage.setItem(key, value);
    return true;
  } catch {
    return false;
  }
}

export function savedLoadTier(): LoadTier {
  const saved = safeGet('kurultai-load-tier');
  return saved !== null && Object.prototype.hasOwnProperty.call(LOAD_TIER_CAPS, saved) ? (saved as LoadTier) : 'low';
}
