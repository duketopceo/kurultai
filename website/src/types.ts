export interface Atom {
  id: string;
  title: string;
  summary: string;
  source: string;
  source_id: string;
  tags: string[];
  file: string;
  indexed_at: string;
  last_accessed_at: string;
  score: number;
  tier: 'hot' | 'warm' | 'cold';
  lean: boolean;
}

export interface ApiAtomResult {
  atom?: RawAtom;
  score?: number;
  id?: string;
  title?: string;
  summary?: string;
  source?: string;
  source_id?: string;
  tags?: string[];
  file_path?: string;
  indexed_at?: string;
  last_accessed_at?: string;
  tier?: string;
  metadata?: Record<string, unknown>;
}

export interface RawAtom {
  id?: string;
  title?: string;
  summary?: string;
  content?: string;
  source?: string;
  source_id?: string;
  tags?: string[];
  file_path?: string;
  indexed_at?: string;
  last_accessed_at?: string;
  tier?: string;
  metadata?: Record<string, unknown>;
}

export interface GraphNode {
  id: string;
  title?: string;
  summary?: string;
  source?: string;
  source_id?: string;
  tags?: string[];
  indexed_at?: string;
  last_accessed_at?: string;
  tier?: string;
}

export interface Link {
  a: string;
  b: string;
  strength: number;
  /** Ontology rel when the edge is typed (`is_a`, `instance_of`, …). */
  rel?: string;
}

export interface OntologyEntity {
  id: string;
  kind: string;
  name: string;
  atom_id?: string | null;
  attributes?: unknown;
}

export interface OntologyLink {
  id: string;
  from_id: string;
  to_id: string;
  rel: string;
  confidence?: number;
  status?: string;
  actor?: string;
}

export interface OntologyResponse {
  ok: boolean;
  entities: OntologyEntity[];
  links: OntologyLink[];
  /** Every class row (not subject to the entities sample cap). */
  classes?: OntologyEntity[];
  /** Approved `instance_of` counts keyed by class id. */
  class_counts?: Record<string, number>;
}

export interface StatusResponse {
  ok: boolean;
  version?: string;
  instance?: string | null;
  auth?: {
    mode?: 'cloudflare' | 'token' | 'open';
    cf_access?: boolean;
  };
  atom_count?: number;
  indexed_at?: string;
}

export interface ActivityItem {
  id: string;
  event: string;
  source?: string;
  title?: string;
  ts?: string;
}

export type LayoutMode = 'brain' | 'ontology';
export type LoadTier = 'low' | 'mid' | 'high' | 'max' | 'all';
export const LOAD_TIER_CAPS: Record<LoadTier, number> = { low: 500, mid: 2000, high: 6000, max: 20000, all: 50000 };
export type Theme = 'dark' | 'light';
