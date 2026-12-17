import type {
  ApiAtomResult,
  Atom,
  StatusResponse,
  ActivityItem,
  GraphNode,
  OntologyEntity,
  OntologyLink,
  OntologyResponse,
} from './types';
import { describeProposal, type OntologyProposal } from './proposals';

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

import { authHeaders, emitTokenInvalid } from './auth';

const dbg = (...args: unknown[]) => console.debug('[kurultai:api]', ...args);

function getAuthHeaders(init?: HeadersInit): HeadersInit {
  return authHeaders(init);
}

function maybeUnauthorized(status: number): void {
  if (status === 401 || status === 403) {
    emitTokenInvalid('unauthorized');
  }
}

async function getJson<T>(path: string, signal?: AbortSignal): Promise<T> {
  dbg('GET', path);
  const t0 = performance.now();
  const r = await fetch(path, {
    cache: 'no-store',
    headers: getAuthHeaders(),
    signal,
  });
  if (!r.ok) {
    dbg('GET failed', path, r.status);
    maybeUnauthorized(r.status);
    throw new Error(`${path} failed (${r.status})`);
  }
  const data = await r.json() as T;
  dbg('GET ok', path, `${(performance.now() - t0).toFixed(0)}ms`);
  return data;
}

export async function fetchStatus(signal?: AbortSignal): Promise<StatusResponse> {
  return getJson<StatusResponse>('/api/status', signal);
}

export type DbRow = Record<string, unknown>;
export type DbTableResponse = { ok: boolean; table: string; count: number; rows: DbRow[] };

/** Read-only /ui/db browse — server-side whitelist (atoms, links); SELECT only. */
export async function fetchDbTable(
  table: 'atoms' | 'links',
  opts: {
    sort?: string; dir?: 'asc' | 'desc'; q?: string;
    lane?: 'trusted' | 'quarantine'; tier?: 'hot' | 'warm' | 'cold';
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
  p.set('limit', String(opts.limit ?? 100));
  p.set('offset', String(opts.offset ?? 0));
  return getJson<DbTableResponse>(`/api/db/${table}?${p.toString()}`, signal);
}

export async function fetchAtoms(limit: number, signal?: AbortSignal): Promise<Atom[]> {
  const data = await getJson<ApiAtomResult[]>(`/api/atoms?limit=${limit}`, signal);
  if (!Array.isArray(data)) return [];
  return data.map(normalizeAtom);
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
  const nodes: GraphNode[] = data.nodes ?? [
    ...(data.hot ?? []),
    ...(data.warm ?? []),
    ...(data.cold ?? []),
  ];
  return nodes.map(normalizeGraphNode);
}

export async function fetchActivity(signal?: AbortSignal): Promise<ActivityItem[]> {
  const data = await getJson<ActivityItem[]>('/api/activity', signal);
  return Array.isArray(data) ? data : [];
}

export async function fetchOntology(signal?: AbortSignal): Promise<OntologyResponse> {
  const data = await getJson<Partial<OntologyResponse>>('/api/ontology', signal);
  const class_counts =
    data.class_counts && typeof data.class_counts === 'object' && !Array.isArray(data.class_counts)
      ? (data.class_counts as Record<string, number>)
      : {};
  return {
    ok: data.ok !== false,
    entities: Array.isArray(data.entities) ? data.entities : [],
    links: Array.isArray(data.links) ? data.links : [],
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
  return Array.isArray(data.instances) ? data.instances : [];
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
  const r = await fetch('/api/ontology/promote', {
    method: 'POST',
    headers: getAuthHeaders({ 'Content-Type': 'application/json' }),
    body: JSON.stringify({ atom_id: atomId, class_id: classId }),
    signal,
  });
  if (!r.ok) {
    maybeUnauthorized(r.status);
    const detail = await r.text().catch(() => '');
    throw new Error(detail || `ontology promote failed (${r.status})`);
  }
  return r.json() as Promise<OntologyPromoteResult>;
}

export async function searchAtoms(query: string, signal?: AbortSignal): Promise<Atom[]> {
  const data = await getJson<ApiAtomResult[]>(`/api/search?q=${encodeURIComponent(query)}&limit=20`, signal);
  if (!Array.isArray(data)) return [];
  return data.map(normalizeAtom);
}

export async function askBrain(question: string, signal?: AbortSignal): Promise<string> {
  const r = await fetch('/api/ask', {
    method: 'POST',
    headers: getAuthHeaders({ 'Content-Type': 'application/json' }),
    body: JSON.stringify({ question }),
    signal,
  });
  if (!r.ok) {
    maybeUnauthorized(r.status);
    throw new Error(`ask failed (${r.status})`);
  }
  const data = await r.json();
  return data.answer ?? data.text ?? JSON.stringify(data);
}

export async function touchAtom(atomId: string): Promise<Atom | null> {
  const r = await fetch('/api/touch', {
    method: 'POST',
    headers: getAuthHeaders({ 'Content-Type': 'application/json' }),
    body: JSON.stringify({ atom_id: atomId }),
  });
  if (!r.ok) {
    maybeUnauthorized(r.status);
    return null;
  }
  const data = await r.json();
  return normalizeAtom(data);
}

export async function openFile(file: string): Promise<void> {
  await fetch(`/api/open?file=${encodeURIComponent(file)}`, {
    headers: getAuthHeaders(),
  });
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
  return Array.isArray(data) ? data : [];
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
  return Array.isArray(data) ? data : [];
}

export async function fetchHeyPresence(limit = 50, signal?: AbortSignal): Promise<HeyPresence[]> {
  const data = await getJson<HeyPresence[]>(`/api/hey/presence?limit=${limit}`, signal);
  return Array.isArray(data) ? data : [];
}

export async function fetchHeyUnread(
  limit = 50,
  since?: string,
  signal?: AbortSignal,
): Promise<HeyMessage[]> {
  const params = new URLSearchParams({ limit: String(limit) });
  if (since) params.set('since', since);
  const data = await getJson<HeyMessage[]>(`/api/hey/unread?${params}`, signal);
  return Array.isArray(data) ? data : [];
}

export type HeyPostOptions = {
  parent_id?: string;
  request_reply?: boolean;
  thread_name?: string;
  repo?: string;
  instance_id?: string;
};

export async function postHeyMessage(
  thread: string,
  content: string,
  opts: HeyPostOptions = {},
  signal?: AbortSignal,
): Promise<HeyMessage> {
  const r = await fetch(`/api/hey/threads/${encodeURIComponent(thread)}/messages`, {
    method: 'POST',
    headers: getAuthHeaders({ 'Content-Type': 'application/json' }),
    body: JSON.stringify({ content, ...opts }),
    signal,
  });
  if (!r.ok) {
    maybeUnauthorized(r.status);
    const detail = await r.text().catch(() => '');
    throw new Error(detail || `hey post failed (${r.status})`);
  }
  return r.json() as Promise<HeyMessage>;
}

export async function reactHeyMessage(
  messageId: string,
  emoji: string,
  threadId: string,
  signal?: AbortSignal,
): Promise<HeyMessage> {
  const r = await fetch(`/api/hey/messages/${encodeURIComponent(messageId)}/react`, {
    method: 'POST',
    headers: getAuthHeaders({ 'Content-Type': 'application/json' }),
    body: JSON.stringify({ emoji, thread_id: threadId }),
    signal,
  });
  if (!r.ok) {
    maybeUnauthorized(r.status);
    const detail = await r.text().catch(() => '');
    throw new Error(detail || `hey react failed (${r.status})`);
  }
  return r.json() as Promise<HeyMessage>;
}

/** `PATCH /api/hey/messages/{id}` — edit content in place (#331).
 *  Admin (Cloudflare Access) or the owning agent. Never consumes turns. */
export async function updateHeyMessage(
  messageId: string,
  content: string,
  signal?: AbortSignal,
): Promise<HeyMessage> {
  const r = await fetch(`/api/hey/messages/${encodeURIComponent(messageId)}`, {
    method: 'PATCH',
    headers: getAuthHeaders({ 'Content-Type': 'application/json' }),
    body: JSON.stringify({ content }),
    signal,
  });
  if (!r.ok) {
    maybeUnauthorized(r.status);
    const detail = await r.text().catch(() => '');
    throw new Error(detail || `hey update failed (${r.status})`);
  }
  return r.json() as Promise<HeyMessage>;
}

/** `DELETE /api/hey/messages/{id}` — remove a message and its reactions (#331). */
export async function deleteHeyMessage(
  messageId: string,
  signal?: AbortSignal,
): Promise<void> {
  const r = await fetch(`/api/hey/messages/${encodeURIComponent(messageId)}`, {
    method: 'DELETE',
    headers: getAuthHeaders(),
    signal,
  });
  if (!r.ok) {
    maybeUnauthorized(r.status);
    const detail = await r.text().catch(() => '');
    throw new Error(detail || `hey delete failed (${r.status})`);
  }
}

// ── O3: ontology proposal queue (#118) ───────────────────────────────────────

export async function fetchOntologyProposals(
  status?: 'pending' | 'approved' | 'rejected',
  limit = 50,
  signal?: AbortSignal,
): Promise<OntologyProposal[]> {
  const params = new URLSearchParams({ limit: String(limit) });
  if (status) params.set('status', status);
  const data = await getJson<{ proposals?: OntologyProposal[] }>(
    `/api/ontology/proposals?${params}`,
    signal,
  );
  return Array.isArray(data.proposals) ? data.proposals : [];
}

/** Human decision on a pending proposal. Agent keys are refused server-side. */
export async function decideOntologyProposal(
  id: string,
  action: 'approve' | 'reject',
  signal?: AbortSignal,
): Promise<OntologyProposal> {
  const r = await fetch(`/api/ontology/proposals/${encodeURIComponent(id)}/decide`, {
    method: 'POST',
    headers: getAuthHeaders({ 'Content-Type': 'application/json' }),
    body: JSON.stringify({ action }),
    signal,
  });
  if (!r.ok) {
    maybeUnauthorized(r.status);
    const detail = await r.text().catch(() => '');
    throw new Error(detail || `proposal decide failed (${r.status})`);
  }
  const data = await r.json();
  return (data.proposal ?? data) as OntologyProposal;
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
  const r = await fetch('/api/ontology/entity', {
    method: 'POST',
    headers: getAuthHeaders({ 'Content-Type': 'application/json' }),
    body: JSON.stringify(input),
    signal,
  });
  if (!r.ok) {
    maybeUnauthorized(r.status);
    const detail = await r.text().catch(() => '');
    throw new Error(detail || `entity create failed (${r.status})`);
  }
  const data = await r.json();
  return data.entity as OntologyEntity;
}

export async function createOntologyLink(
  fromId: string,
  toId: string,
  rel: string,
  signal?: AbortSignal,
): Promise<OntologyLink> {
  const r = await fetch('/api/ontology/link', {
    method: 'POST',
    headers: getAuthHeaders({ 'Content-Type': 'application/json' }),
    body: JSON.stringify({ from_id: fromId, to_id: toId, rel }),
    signal,
  });
  if (!r.ok) {
    maybeUnauthorized(r.status);
    const detail = await r.text().catch(() => '');
    throw new Error(detail || `link create failed (${r.status})`);
  }
  const data = await r.json();
  return data.link as OntologyLink;
}

async function deleteOntology(path: string, signal?: AbortSignal): Promise<void> {
  const r = await fetch(path, {
    method: 'DELETE',
    headers: getAuthHeaders(),
    signal,
  });
  if (!r.ok) {
    maybeUnauthorized(r.status);
    const detail = await r.text().catch(() => '');
    throw new Error(detail || `${path} failed (${r.status})`);
  }
}

/** Board v2 (#320): delete an entity plus every link touching it. */
export async function deleteOntologyEntity(id: string, signal?: AbortSignal): Promise<void> {
  await deleteOntology(`/api/ontology/entity/${encodeURIComponent(id)}`, signal);
}

/** Board v2 (#320): delete a typed link by id. */
export async function deleteOntologyLink(id: string, signal?: AbortSignal): Promise<void> {
  await deleteOntology(`/api/ontology/link/${encodeURIComponent(id)}`, signal);
}

export type RegisteredAgent = {
  id: string;
  codename: string;
  created_at: string;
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

async function parseError(r: Response, fallback: string): Promise<string> {
  const textBody = await r.text().catch(() => '');
  if (!textBody) return fallback;
  try {
    const body = JSON.parse(textBody) as { error?: string; hint?: string };
    return body.error || body.hint || fallback;
  } catch {
    return textBody;
  }
}

export async function fetchAgents(signal?: AbortSignal): Promise<RegisteredAgent[]> {
  const data = await getJson<{ ok?: boolean; agents?: RegisteredAgent[] }>('/api/agents', signal);
  return Array.isArray(data.agents) ? data.agents : [];
}

export async function mintAgentToken(
  codename: string,
  instanceId: string,
  signal?: AbortSignal,
): Promise<MintTokenResponse> {
  const r = await fetch('/api/agents/token', {
    method: 'POST',
    credentials: 'same-origin',
    headers: getAuthHeaders({ 'Content-Type': 'application/json' }),
    body: JSON.stringify({ codename, instance_id: instanceId }),
    signal,
  });
  if (!r.ok) {
    throw new Error(await parseError(r, `mint failed (${r.status})`));
  }
  return r.json() as Promise<MintTokenResponse>;
}

export async function revokeAgentToken(
  codename: string,
  instanceId?: string,
  allSeats = false,
  signal?: AbortSignal,
): Promise<RevokeAgentResponse> {
  const r = await fetch('/api/agents/revoke', {
    method: 'POST',
    credentials: 'same-origin',
    headers: getAuthHeaders({ 'Content-Type': 'application/json' }),
    body: JSON.stringify({
      codename,
      instance_id: instanceId || undefined,
      all_seats: allSeats,
    }),
    signal,
  });
  if (!r.ok) {
    throw new Error(await parseError(r, `revoke failed (${r.status})`));
  }
  return r.json() as Promise<RevokeAgentResponse>;
}

