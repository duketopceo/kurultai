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
  /** The server's classification; set on `/api/atoms` rows. */
  memory_tier?: string;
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
  memory_tier?: string;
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

export interface OntologyRelation {
  id: string;
  rel: string;
  /** True when the entity asked about is the link's source. */
  outgoing: boolean;
  entity: OntologyEntity;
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
    oauth?: boolean;
  };
  uptime_secs?: number;
  /** Base URL agents connect to, when the server has one configured. */
  api_url?: string | null;
  /** Total atoms in the store. */
  atoms?: number;
  /** Whether this viewer may use write controls. */
  can_write?: boolean;
  /** Whether this viewer may post to Hey; absent means `can_write`. */
  can_post?: boolean;
  /** Configured synthesizer: `openrouter`, `extractive`, ... */
  synthesizer?: string;
  brain?: {
    trusted_count?: number;
    quarantine_count?: number;
    merge_candidates_pending?: number;
  };
  memory?: { hot: number; warm: number; cold: number } | null;
  indexed_at?: string;
}

export interface ActivityEvent {
  seq: number;
  ts_unix: number;
  tool: string;
  query: string;
  atom_ids: string[];
  detail?: string;
}

export interface ActivityPage {
  next_seq: number;
  events: ActivityEvent[];
}

/** `GET /api/atoms/{id}` (the fields the UI reads). */
export interface FullAtom {
  id: string;
  source: string;
  source_id: string;
  title: string;
  content: string;
  tags: string[];
  trust_lane: string;
  memory_tier: 'hot' | 'warm' | 'cold';
  corpus_tier?: string;
  quarantine_reason?: string;
  indexed_at: string;
  last_accessed_at?: string;
  source_updated_at?: string;
  metadata?: Record<string, string>;
}

export interface Citation {
  /** Absent for web citations, which link by `url`. */
  atom_id?: string;
  source: string;
  source_id: string;
  title: string;
  url?: string | null;
  excerpt: string;
  file_path?: string;
}

export interface Answer {
  question: string;
  answer: string;
  citations: Citation[];
  confidence: number;
  gaps?: string[];
  synthesizer?: string;
}

export interface RepoSummary {
  repo: string;
  owner: string;
  name: string;
  files: number;
  chunks: number;
  quarantined: number;
  last_indexed: string | null;
}

export interface RepoList {
  repos: RepoSummary[];
  last_indexed: string | null;
}

export interface RepoFolderEntry {
  path: string;
  files: number;
}

export interface RepoFileEntry {
  path: string;
  chunks: number;
  bytes: number;
  quarantined: number;
  last_indexed: string | null;
}

/** Both lists are flat with repo-relative paths; folder counts are recursive. */
export interface RepoTree {
  repo: string;
  folders: RepoFolderEntry[];
  files: RepoFileEntry[];
}

export interface RepoChunk {
  id: string;
  source_id: string;
  title: string;
  chunk: number;
  bytes: number;
  trust_lane: string;
  indexed_at: string;
}

export interface RepoFile {
  repo: string;
  path: string;
  chunks: RepoChunk[];
}

export type LayoutMode = 'brain' | 'ontology';
export type LoadTier = 'low' | 'mid' | 'high' | 'max' | 'all';
export const LOAD_TIER_CAPS: Record<LoadTier, number> = { low: 500, mid: 2000, high: 6000, max: 20000, all: 50000 };
export type Theme = 'dark' | 'light';

export interface SettingRow {
  key: string;
  group: 'models' | 'features' | 'config';
  label: string;
  value: string | number | boolean | null;
  source: 'db' | 'env' | 'config' | 'default';
  editable: boolean;
  hint: string;
  /** Feature switches only: the environment's value and the stored one. */
  env?: boolean | null;
  stored?: string | null;
}

export interface SettingsSource {
  name: string;
  kind: string;
  enabled: boolean;
  poll_interval_secs: number;
  root: string | null;
  repos: string[] | null;
  repos_key: string | null;
  repos_source: 'db' | 'config';
}

export interface OAuthClientRow {
  client_id: string;
  kind: string;
  client_name: string;
  redirect_uris: string[];
  created_at: string;
  approved_at: string | null;
}

export interface SettingsResponse {
  instance: {
    name: string | null;
    version: string;
    uptime_secs: number;
    public_url: string | null;
    api_url: string | null;
    mcp_url: string | null;
    config_loaded: boolean;
  };
  auth: { mode: string; cf_access: boolean; oauth: boolean; write_policy: string; admin_emails: number };
  settings: SettingRow[];
  secrets: { id: string; set: boolean; editable: boolean; hint: string }[];
  sources: SettingsSource[];
  oauth_clients: OAuthClientRow[];
}
