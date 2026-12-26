import type {
  ApiAtomResult,
  Atom,
  StatusResponse,
  GraphNode,
  OntologyEntity,
  OntologyLink,
  OntologyRelation,
  OntologyResponse,
  ActivityPage,
  Answer,
  FullAtom,
  RepoFile,
  RepoList,
  RepoTree,
  SettingsResponse,
} from './types';
import { authHeaders, emitTokenInvalid, readToken } from './auth.ts';
import { describeProposal, type OntologyProposal } from './proposals.ts';
import { codeLatticeOf } from './repoLattice.ts';

export { describeProposal };
export type { OntologyProposal };

function text(value: unknown, fallback = '—'): string {
  if (value == null || value === '') return fallback;
  return String(value);
}

export function normalizeAtom(result: ApiAtomResult): Atom {
  const atom = result.atom ?? (result as RawFallback);
  const meta = (atom as { metadata?: Record<string, unknown> }).metadata ?? {};
  return {
    id: text(atom.id, crypto.randomUUID()),
    title: text(atom.title, 'Untitled memory'),
    summary: text(
      (atom as { summary?: string; content?: string }).summary ||
      (atom as { content?: string }).content ||
      (meta as { summary?: string }).summary,
      'No local summary available.'
    ),
    source: text(atom.source),
    source_id: text(atom.source_id),
    tags: Array.isArray(atom.tags) ? atom.tags : Array.isArray((meta as { tags?: string[] }).tags) ? (meta as { tags?: string[] }).tags! : [],
    file: (atom as { file_path?: string }).file_path || (meta as { file_path?: string }).file_path || '',
    indexed_at: (atom as { indexed_at?: string }).indexed_at || (meta as { indexed_at?: string }).indexed_at || '',
    last_accessed_at: (atom as { last_accessed_at?: string }).last_accessed_at || (meta as { last_accessed_at?: string }).last_accessed_at || '',
    score: Number(result.score) || 0,
    tier: ((atom as { tier?: string }).tier || (meta as { tier?: string }).tier || 'warm') as Atom['tier'],
    memory_tier: result.memory_tier,
    lean: false,
  };
}

type RawFallback = ApiAtomResult & { metadata?: Record<string, unknown> };

export function normalizeGraphNode(node: GraphNode): Atom {
  const n = node || {};
  return {
    id: text(n.id, crypto.randomUUID()),
    title: text(n.title, 'Untitled memory'),
    summary: text(n.summary, n.tier === 'hot' ? 'No local summary available.' : 'Lean stub — select to load details.'),
    source: text(n.source),
    source_id: text(n.source_id),
    tags: Array.isArray(n.tags) ? n.tags : [],
    file: '',
    indexed_at: n.indexed_at || '',
    last_accessed_at: n.last_accessed_at || '',
    score: n.tier === 'hot' ? 1 : n.tier === 'warm' ? 0.55 : 0.25,
    tier: (n.tier || 'warm') as Atom['tier'],
    lean: true,
  };
}

const dbg = (...args: unknown[]) => console.debug('[kurultai:api]', ...args);

/** A non-OK response. `status` and `code` let a page choose its error state. */
export class ApiError extends Error {
  readonly status: number;
  /** The body's `error` field, e.g. `read_only` or `unauthorized`. */
  readonly code: string | undefined;

  constructor(message: string, status: number, code?: string) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.code = code;
  }
}

/** The message of anything a `catch` received. */
export const errorText = (e: unknown): string => (e instanceof Error ? e.message : String(e));

/** The line a page shows when a load fails; 501 means this hub lacks the read. */
export function loadErrorText(e: unknown, what: string): string {
  if (e instanceof ApiError && e.status === 501) return `${what} is not supported on this hub.`;
  return errorText(e);
}

async function toApiError(path: string, r: Response): Promise<ApiError> {
  const raw = (await r.text().catch(() => '')).trim();
  let body: { error?: string; message?: string; hint?: string } = {};
  let plain = raw;
  try {
    const parsed: unknown = JSON.parse(raw);
    if (parsed && typeof parsed === 'object') {
      body = parsed as typeof body;
      plain = '';
    }
  } catch { /* plain-text body */ }
  const message = body.message || body.error || body.hint || plain || `${path} failed (${r.status})`;
  return new ApiError(message, r.status, body.error);
}

/**
 * Every call in this module goes through here. Only a bad token clears the stored
 * one: a `read_only` refusal means this sign-in may not write.
 */
async function request(path: string, init: RequestInit = {}, stored = true): Promise<Response> {
  dbg(init.method ?? 'GET', path);
  const headers = new Headers(init.headers);
  if (init.body) headers.set('Content-Type', 'application/json');
  if (!stored) headers.set('Accept', 'application/json');
  const r = await fetch(path, { ...init, headers: stored ? authHeaders(headers) : headers });
  if (!r.ok) {
    const error = await toApiError(path, r);
    dbg('failed', path, r.status, error.code);
    // A refused caller-supplied token says nothing about the stored one.
    const ownToken = new Headers(init.headers).has('Authorization');
    if (stored && !ownToken && r.status === 401 && (error.code === undefined || error.code === 'unauthorized')) {
      emitTokenInvalid('unauthorized');
    }
    throw error;
  }
  return r;
}

async function getJson<T>(path: string, signal?: AbortSignal): Promise<T> {
  const r = await request(path, { cache: 'no-store', signal });
  return (await r.json()) as T;
}

async function sendJson<T>(method: 'POST' | 'PATCH', path: string, body: unknown, signal?: AbortSignal): Promise<T> {
  const r = await request(path, { method, body: JSON.stringify(body), signal });
  return (await r.json()) as T;
}

/** A 200 with the wrong shape is a failure too, never an empty list. */
function expectArray<T>(value: unknown, path: string): T[] {
  if (!Array.isArray(value)) throw new Error(`${path}: unexpected response`);
  return value as T[];
}

export async function fetchStatus(signal?: AbortSignal): Promise<StatusResponse> {
  return getJson<StatusResponse>('/api/status', signal);
}

/** Hey writes follow `canPost`; every other write control follows `canWrite`. */
export function writeAccess(s: StatusResponse): { canWrite: boolean; canPost: boolean } {
  const canWrite = s.can_write === true;
  return { canWrite, canPost: s.can_post === undefined ? canWrite : s.can_post === true };
}

export type Onboarding = {
  mcp_http_enabled?: boolean;
  mcp_path?: string;
  openrouter_key_present?: boolean;
};

export async function fetchOnboarding(signal?: AbortSignal): Promise<Onboarding> {
  return getJson<Onboarding>('/api/onboarding', signal);
}

export type DbRow = Record<string, unknown>;
export type DbTableResponse = {
  ok: boolean;
  table: string;
  /** Rows in this page. */
  count: number;
  /** Rows matching the filters before paging. */
  total: number;
  /** Distinct atom sources, for the source filter. */
  sources: string[];
  /** Totals per source; `null` when this store cannot count them. */
  source_stats?: { source: string; atoms: number; last_indexed: string | null }[] | null;
  rows: DbRow[];
};

/** Read-only /ui/db browse — server-side whitelist (atoms, links); SELECT only. */
export async function fetchDbTable(
  table: 'atoms' | 'links',
  opts: {
    sort?: string; dir?: 'asc' | 'desc'; q?: string;
    lane?: 'trusted' | 'quarantine';
    /** Memory tier. */
    tier?: 'hot' | 'warm' | 'cold';
    source?: string;
    limit?: number; offset?: number;
  },
  signal?: AbortSignal,
): Promise<DbTableResponse> {
  const p = new URLSearchParams();
  if (opts.sort) p.set('sort', opts.sort);
  if (opts.dir) p.set('dir', opts.dir);
  if (opts.q) p.set('q', opts.q);
  if (opts.lane) p.set('lane', opts.lane);
  if (opts.tier) p.set('tier', opts.tier);
  if (opts.source) p.set('source', opts.source);
  p.set('limit', String(opts.limit ?? 100));
  p.set('offset', String(opts.offset ?? 0));
  const data = await getJson<DbTableResponse>(`/api/db/${table}?${p.toString()}`, signal);
  expectArray(data.rows, '/api/db');
  return data;
}

export async function fetchAtoms(limit: number, signal?: AbortSignal): Promise<Atom[]> {
  const data = await getJson<ApiAtomResult[]>(`/api/atoms?limit=${limit}`, signal);
  return expectArray<ApiAtomResult>(data, '/api/atoms').map(normalizeAtom);
}

export type GraphQuery = {
  tier?: 'hot' | 'warm' | 'cold';
  limit?: number;
  /** Exact source match (e.g. `repos` for the Repos strip). */
  source?: string;
  /** Drop one source from results (e.g. `repos` for the cortex). */
  excludeSource?: string;
};

export async function fetchGraph(
  query?: GraphQuery,
  signal?: AbortSignal,
): Promise<Atom[]> {
  const params = new URLSearchParams();
  if (query?.tier) params.set('tier', query.tier);
  if (query?.limit !== undefined) params.set('limit', String(query.limit));
  if (query?.source) params.set('source', query.source);
  if (query?.excludeSource) params.set('exclude_source', query.excludeSource);
  const qs = params.toString();
  const data = await getJson<{
    nodes?: GraphNode[];
    hot?: GraphNode[];
    warm?: GraphNode[];
    cold?: GraphNode[];
  }>(`/api/graph${qs ? `?${qs}` : ''}`, signal);
  if (!data.nodes && !data.hot && !data.warm && !data.cold) {
    throw new Error('/api/graph: unexpected response');
  }
  const nodes: GraphNode[] = data.nodes ?? [
    ...(data.hot ?? []),
    ...(data.warm ?? []),
    ...(data.cold ?? []),
  ];
  return nodes.map(normalizeGraphNode);
}

/** Events with `seq >= since`, plus the cursor to poll with next. */
export async function fetchActivity(since = 0, signal?: AbortSignal): Promise<ActivityPage> {
  const data = await getJson<ActivityPage>(`/api/activity?since=${since}`, signal);
  expectArray(data.events, '/api/activity');
  if (typeof data.next_seq !== 'number') throw new Error('/api/activity: unexpected response');
  return data;
}

export async function fetchAtom(id: string, signal?: AbortSignal): Promise<FullAtom> {
  return getJson<FullAtom>(`/api/atoms/${encodeURIComponent(id)}`, signal);
}

export async function fetchRepos(signal?: AbortSignal): Promise<RepoList> {
  const data = await getJson<RepoList>('/api/repos', signal);
  expectArray(data.repos, '/api/repos');
  return data;
}

/**
 * Repo names and sizes for the legacy shell. `/api/repos` is missing on some
 * hubs (501 on Postgres, 403 for hub keys, 404 on older daemons); those count
 * the `repos` atoms in `/api/graph` instead.
 */
export async function loadRepoCounts(signal?: AbortSignal): Promise<{ name: string; count: number }[]> {
  try {
    const { repos } = await fetchRepos(signal);
    return repos.map((r) => ({ name: r.repo, count: r.chunks }));
  } catch (e) {
    if (!(e instanceof ApiError) || ![403, 404, 501].includes(e.status)) throw e;
  }
  const counts = new Map<string, number>();
  for (const atom of await fetchGraph({ limit: 8000, source: 'repos' }, signal)) {
    const name = codeLatticeOf(atom);
    if (name) counts.set(name, (counts.get(name) ?? 0) + 1);
  }
  return Array.from(counts, ([name, count]) => ({ name, count })).sort((a, b) => b.count - a.count);
}

export async function fetchRepoTree(repo: string, signal?: AbortSignal): Promise<RepoTree> {
  const data = await getJson<RepoTree>(`/api/repos/tree?${new URLSearchParams({ repo })}`, signal);
  expectArray(data.folders, '/api/repos/tree');
  expectArray(data.files, '/api/repos/tree');
  return data;
}

export async function fetchRepoFile(path: string, signal?: AbortSignal): Promise<RepoFile> {
  const data = await getJson<RepoFile>(`/api/repos/file?${new URLSearchParams({ path })}`, signal);
  expectArray(data.chunks, '/api/repos/file');
  return data;
}

export async function fetchOntology(signal?: AbortSignal): Promise<OntologyResponse> {
  const data = await getJson<Partial<OntologyResponse>>('/api/ontology', signal);
  const class_counts =
    data.class_counts && typeof data.class_counts === 'object' && !Array.isArray(data.class_counts)
      ? (data.class_counts as Record<string, number>)
      : {};
  return {
    ok: data.ok !== false,
    entities: expectArray<OntologyEntity>(data.entities, '/api/ontology'),
    links: expectArray<OntologyLink>(data.links, '/api/ontology'),
    classes: Array.isArray(data.classes) ? data.classes : [],
    class_counts,
  };
}

export async function fetchOntologyClassInstances(
  classId: string,
  limit = 200,
  signal?: AbortSignal,
): Promise<OntologyEntity[]> {
  const params = new URLSearchParams({ limit: String(limit) });
  const data = await getJson<{ instances?: OntologyEntity[] }>(
    `/api/ontology/class/${encodeURIComponent(classId)}/instances?${params}`,
    signal,
  );
  return expectArray<OntologyEntity>(data.instances, '/api/ontology/class');
}

export async function fetchOntologyRelations(
  id: string,
  signal?: AbortSignal,
): Promise<{ relations: OntologyRelation[]; truncated: boolean }> {
  const data = await getJson<{ relations?: OntologyRelation[]; truncated?: boolean }>(
    `/api/ontology/relations?${new URLSearchParams({ id })}`,
    signal,
  );
  return {
    relations: expectArray<OntologyRelation>(data.relations, '/api/ontology/relations'),
    truncated: data.truncated === true,
  };
}

export type OntologyPromoteResult = {
  ok: boolean;
  entity_id: string;
  atom_id?: string | null;
  class_id: string;
};

/** Atom → ontology instance (not trust-lane promote). */
export async function promoteAtomToOntology(
  atomId: string,
  classId: string,
  signal?: AbortSignal,
): Promise<OntologyPromoteResult> {
  return sendJson<OntologyPromoteResult>('POST', '/api/ontology/promote', { atom_id: atomId, class_id: classId }, signal);
}

export async function searchAtoms(query: string, signal?: AbortSignal): Promise<Atom[]> {
  const data = await getJson<ApiAtomResult[]>(`/api/search?q=${encodeURIComponent(query)}&limit=20`, signal);
  return expectArray<ApiAtomResult>(data, '/api/search').map(normalizeAtom);
}

export async function askBrain(question: string, signal?: AbortSignal): Promise<Answer> {
  const data = await sendJson<Answer>('POST', '/api/ask', { question }, signal);
  if (typeof data.answer !== 'string') throw new Error('/api/ask: unexpected response');
  return data;
}

export async function touchAtom(atomId: string): Promise<Atom> {
  return normalizeAtom(await sendJson<ApiAtomResult>('POST', '/api/touch', { atom_id: atomId }));
}

export async function openFile(file: string): Promise<void> {
  // The daemon launches nothing without this header; links and <img> cannot send it.
  await request(`/api/open?file=${encodeURIComponent(file)}`, { headers: { 'X-Kurultai-Open': '1' } });
}

export type HeyThread = {
  id: string;
  name: string;
  parent_thread_id?: string | null;
  turn_cap?: number;
  turns_used?: number;
  created_at?: string;
  updated_at?: string;
};

export type HeyMessage = {
  id: string;
  thread_id: string;
  agent_id: string;
  agent_codename?: string;
  parent_id?: string | null;
  kind: string;
  content: string;
  request_reply?: boolean;
  turns_consumed?: number;
  created_at: string;
  repo?: string | null;
  instance_id?: string | null;
};

export type HeyPresence = {
  agent_id: string;
  agent_codename: string;
  instance_id?: string | null;
  repo: string;
  message_id: string;
  created_at: string;
  content_preview: string;
};

export async function fetchHeyThreads(limit = 20, signal?: AbortSignal): Promise<HeyThread[]> {
  const data = await getJson<HeyThread[]>(`/api/hey/threads?limit=${limit}`, signal);
  return expectArray<HeyThread>(data, '/api/hey');
}

export async function fetchHeyMessages(
  thread: string,
  limit = 50,
  signal?: AbortSignal,
): Promise<HeyMessage[]> {
  const data = await getJson<HeyMessage[]>(
    `/api/hey/threads/${encodeURIComponent(thread)}/messages?limit=${limit}`,
    signal,
  );
  return expectArray<HeyMessage>(data, '/api/hey');
}

export async function fetchHeyPresence(limit = 50, signal?: AbortSignal): Promise<HeyPresence[]> {
  const data = await getJson<HeyPresence[]>(`/api/hey/presence?limit=${limit}`, signal);
  return expectArray<HeyPresence>(data, '/api/hey');
}

export async function fetchHeyUnread(
  limit = 50,
  since?: string,
  signal?: AbortSignal,
): Promise<HeyMessage[]> {
  const params = new URLSearchParams({ limit: String(limit) });
  if (since) params.set('since', since);
  const data = await getJson<HeyMessage[]>(`/api/hey/unread?${params}`, signal);
  return expectArray<HeyMessage>(data, '/api/hey');
}

export type HeyPostOptions = {
  parent_id?: string;
  request_reply?: boolean;
  thread_name?: string;
  repo?: string;
  instance_id?: string;
};

export async function createHeyThread(name: string, signal?: AbortSignal): Promise<HeyThread> {
  return sendJson<HeyThread>('POST', '/api/hey/threads', { name }, signal);
}

export async function postHeyMessage(
  thread: string,
  content: string,
  opts: HeyPostOptions = {},
  signal?: AbortSignal,
): Promise<HeyMessage> {
  const path = `/api/hey/threads/${encodeURIComponent(thread)}/messages`;
  return sendJson<HeyMessage>('POST', path, { content, ...opts }, signal);
}

export async function reactHeyMessage(
  messageId: string,
  emoji: string,
  threadId: string,
  signal?: AbortSignal,
): Promise<HeyMessage> {
  const path = `/api/hey/messages/${encodeURIComponent(messageId)}/react`;
  return sendJson<HeyMessage>('POST', path, { emoji, thread_id: threadId }, signal);
}

/** `PATCH /api/hey/messages/{id}` — edit content in place (#331).
 *  Admin (Cloudflare Access) or the owning agent. Never consumes turns. */
export async function updateHeyMessage(
  messageId: string,
  content: string,
  signal?: AbortSignal,
): Promise<HeyMessage> {
  return sendJson<HeyMessage>('PATCH', `/api/hey/messages/${encodeURIComponent(messageId)}`, { content }, signal);
}

/** `DELETE /api/hey/messages/{id}` — remove a message and its reactions (#331). */
export async function deleteHeyMessage(
  messageId: string,
  signal?: AbortSignal,
): Promise<void> {
  await request(`/api/hey/messages/${encodeURIComponent(messageId)}`, { method: 'DELETE', signal });
}

// ── O3: ontology proposal queue (#118) ───────────────────────────────────────

export type OntologyProposalListFilters = {
  proposer?: string;
  seat?: string;
  kind?: string;
  createdAfter?: string;
  createdBefore?: string;
};

export async function fetchOntologyProposals(
  status?: 'pending' | 'approved' | 'rejected',
  limit = 50,
  signal?: AbortSignal,
  filters: OntologyProposalListFilters = {},
): Promise<OntologyProposal[]> {
  const params = new URLSearchParams({ limit: String(limit) });
  if (status) params.set('status', status);
  if (filters.proposer) params.set('proposer', filters.proposer);
  if (filters.seat) params.set('seat', filters.seat);
  if (filters.kind) params.set('kind', filters.kind);
  if (filters.createdAfter) params.set('created_after', filters.createdAfter);
  if (filters.createdBefore) params.set('created_before', filters.createdBefore);
  const data = await getJson<{ proposals?: OntologyProposal[] }>(
    `/api/ontology/proposals?${params}`,
    signal,
  );
  return expectArray<OntologyProposal>(data.proposals, '/api/ontology/proposals');
}

export type BulkDecideSummary = {
  approved: number;
  rejected: number;
  failed: number;
  results: Array<{ id: string; outcome: string; error?: string | null }>;
  /** A filter matched more than one call may decide; run it again for the rest. */
  truncated?: boolean;
};

/** Human decision on a pending proposal. Agent keys are refused server-side. */
export async function decideOntologyProposal(
  id: string,
  action: 'approve' | 'reject',
  signal?: AbortSignal,
): Promise<OntologyProposal> {
  const path = `/api/ontology/proposals/${encodeURIComponent(id)}/decide`;
  const data = await sendJson<OntologyProposal & { proposal?: OntologyProposal }>('POST', path, { action }, signal);
  return data.proposal ?? data;
}

/** Human bulk decision on pending proposals (agent keys refused server-side). */
export async function decideOntologyProposalsBulk(
  input: {
    action: 'approve' | 'reject';
    ids?: string[];
    filter?: OntologyProposalListFilters;
    note?: string;
  },
  signal?: AbortSignal,
): Promise<BulkDecideSummary> {
  return sendJson<BulkDecideSummary>(
    'POST',
    '/api/ontology/proposals/decide-bulk',
    {
      action: input.action,
      ids: input.ids ?? [],
      filter:
        input.filter && Object.keys(input.filter).length > 0
          ? {
              proposer: input.filter.proposer,
              seat: input.filter.seat,
              kind: input.filter.kind,
              created_after: input.filter.createdAfter,
              created_before: input.filter.createdBefore,
            }
          : undefined,
      note: input.note,
    },
    signal,
  );
}

// ── #316: human-lane board writes (agents are refused server-side) ────────────

export async function createOntologyEntity(
  input: {
    kind: 'class' | 'instance' | 'metric';
    name: string;
    atom_id?: string;
    attributes?: Record<string, unknown>;
  },
  signal?: AbortSignal,
): Promise<OntologyEntity> {
  const data = await sendJson<{ entity: OntologyEntity }>('POST', '/api/ontology/entity', input, signal);
  return data.entity;
}

export async function createOntologyLink(
  fromId: string,
  toId: string,
  rel: string,
  signal?: AbortSignal,
): Promise<OntologyLink> {
  const data = await sendJson<{ link: OntologyLink }>('POST', '/api/ontology/link', { from_id: fromId, to_id: toId, rel }, signal);
  return data.link;
}

/** Board v2 (#320): delete an entity plus every link touching it. */
export async function deleteOntologyEntity(id: string, signal?: AbortSignal): Promise<void> {
  await request(`/api/ontology/entity/${encodeURIComponent(id)}`, { method: 'DELETE', signal });
}

/** Board v2 (#320): delete a typed link by id. */
export async function deleteOntologyLink(id: string, signal?: AbortSignal): Promise<void> {
  await request(`/api/ontology/link/${encodeURIComponent(id)}`, { method: 'DELETE', signal });
}

export type RegisteredAgent = {
  id: string;
  codename: string;
  created_at: string;
  /** No live key, seat or OAuth grant remains. */
  revoked: boolean;
  /** Human admin identity: never offered for revoke. */
  reserved: boolean;
  seat_count: number;
  grant_count: number;
  last_refresh: string | null;
  seats?: AgentSeat[];
};

export type AgentSeat = {
  instance_id: string;
  approved_by: string;
  created_at: string;
  revoked: boolean;
};

export type MintTokenResponse = {
  ok: boolean;
  codename: string;
  instance_id: string;
  token: string;
  mcp_path: string;
};

export type RevokeAgentResponse = {
  ok: boolean;
  codename: string;
  instance_id?: string | null;
  revoked: number;
};

/** A typed admin token is sent for this call only; it is never stored. */
const adminHeaders = (token?: string): HeadersInit | undefined =>
  token ? { Authorization: `Bearer ${token}` } : undefined;

async function settingsCall<T>(method: string, path: string, adminToken?: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  const init: RequestInit = {
    method,
    cache: 'no-store',
    headers: adminHeaders(adminToken),
    body: body === undefined ? undefined : JSON.stringify(body),
    signal,
  };
  const hadStored = readToken() !== '';
  let r: Response;
  try {
    r = await request(path, init);
  } catch (e) {
    // A stored hub key outranks the Cloudflare Access cookie and is refused
    // here, so try once more as the signed-in browser alone.
    if (adminToken || !hadStored || !(e instanceof ApiError) || (e.status !== 401 && e.status !== 403)) throw e;
    r = await request(path, init, false);
  }
  return (await r.json()) as T;
}

export const fetchSettings = (adminToken?: string, signal?: AbortSignal) =>
  settingsCall<SettingsResponse>('GET', '/api/settings', adminToken, undefined, signal);

export const patchSettings = (changes: Record<string, string | boolean | null>, adminToken?: string) =>
  settingsCall<SettingsResponse>('PATCH', '/api/settings', adminToken, { changes });

export const removeOAuthClient = (clientId: string, adminToken?: string) =>
  settingsCall<{ ok: boolean }>('DELETE', '/api/settings/oauth-clients', adminToken, { client_id: clientId });

export const clearOpenRouterKey = (adminToken?: string) =>
  settingsCall<{ ok: boolean; still_set: boolean }>('DELETE', '/api/settings/openrouter-key', adminToken);

/** Write-only: the daemon never returns a key. */
export const replaceOpenRouterKey = (key: string, adminToken?: string) =>
  settingsCall<{ ok: boolean }>('POST', '/api/settings/openrouter-key', adminToken, { key });
export async function fetchAgents(signal?: AbortSignal, adminToken?: string): Promise<RegisteredAgent[]> {
  const data = await settingsCall<{ agents?: RegisteredAgent[] }>('GET', '/api/agents', adminToken, undefined, signal);
  return expectArray<RegisteredAgent>(data.agents, '/api/agents');
}

export async function mintAgentToken(
  codename: string,
  instanceId: string,
  adminToken?: string,
  signal?: AbortSignal,
): Promise<MintTokenResponse> {
  return settingsCall<MintTokenResponse>('POST', '/api/agents/token', adminToken, { codename, instance_id: instanceId }, signal);
}

export async function revokeAgentToken(
  codename: string,
  instanceId?: string,
  allSeats = false,
  adminToken?: string,
  signal?: AbortSignal,
): Promise<RevokeAgentResponse> {
  const body = { codename, instance_id: instanceId || undefined, all_seats: allSeats };
  return settingsCall<RevokeAgentResponse>('POST', '/api/agents/revoke', adminToken, body, signal);
}

