export type MemoryTierLabel = 'hot' | 'warm' | 'cold' | 'unknown';

/** The server's `memory_tier`; anything else is `unknown`, never a guess. */
export function memoryTierLabel(tier: unknown): MemoryTierLabel {
  return tier === 'hot' || tier === 'warm' || tier === 'cold' ? tier : 'unknown';
}
