/** Matches Hey WIP claims to a repo. Claim rows come from agents, so any field may be missing. */

export interface Claim {
  repo?: string | null;
  agent_id?: string | null;
  agent_codename?: string | null;
  instance_id?: string | null;
}

export function claimsForRepo<T extends Claim>(repo: string, presence: T[]): T[] {
  const needle = repo.toLowerCase();
  return presence.filter((p) => {
    const r = (p.repo ?? '').toLowerCase();
    if (!r) return false;
    return r === needle || r.endsWith(`/${needle}`) || needle.endsWith(`/${r}`);
  });
}

export function formatClaim(p: Claim): string {
  const name = p.agent_codename || (p.agent_id ?? '').slice(0, 8) || 'agent';
  return p.instance_id ? `${name}@${p.instance_id}` : name;
}
