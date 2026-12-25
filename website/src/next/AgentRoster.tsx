/** Registered agents with their seats: per-seat revoke, revoke all, and re-grant. */
import { useCallback, useEffect, useRef, useState } from 'react';
import * as api from '../api';
import { agentSummary, regrantSeat } from '../agents';
import type { MintTokenResponse, RegisteredAgent } from '../api';

/** A fully revoked agent's button. The seat is never guessed. */
function RegrantAll({ agent, busy, onRegrant }: {
  agent: RegisteredAgent;
  busy: boolean;
  onRegrant: (seat: string) => void;
}) {
  const seat = regrantSeat(agent);
  if (seat !== null) {
    return <button type="button" disabled={busy} onClick={() => onRegrant(seat)}>re-grant</button>;
  }
  if (agent.seats?.length) return <span className="v2-meta">re-grant a seat below</span>;
  return <span className="v2-meta">no seat on record: mint a token and name the seat</span>;
}

export function AgentRoster({ reloadKey, adminToken, onMinted, onRevoked }: {
  /** Changes when something outside the list changed it. */
  reloadKey?: unknown;
  adminToken?: string;
  /** A re-granted seat's new token, shown once by the caller. */
  onMinted: (minted: MintTokenResponse) => void;
  /** `seat` is absent when every seat was revoked. */
  onRevoked?: (codename: string, seat?: string) => void;
}) {
  // `null` until a load succeeds.
  const [agents, setAgents] = useState<RegisteredAgent[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const latest = useRef(0);
  const load = useCallback(async () => {
    // An older response must not overwrite a newer one.
    const seq = ++latest.current;
    try {
      setLoadError(null);
      const list = await api.fetchAgents(undefined, adminToken);
      if (seq === latest.current) setAgents(list);
    } catch (e) {
      if (seq === latest.current) setLoadError(api.loadErrorText(e, 'The agent list'));
    }
  }, [adminToken]);
  useEffect(() => { void load(); }, [load, reloadKey]);

  const run = async (id: string, action: () => Promise<void>) => {
    setBusy(id);
    setError(null);
    try {
      await action();
      await load();
    } catch (e) {
      setError(api.errorText(e));
    } finally {
      setBusy(null);
    }
  };

  /** Two clicks: the first arms, the second revokes. */
  const revoke = (codename: string, seat?: string) => {
    const id = `${codename}/${seat ?? '*'}`;
    if (confirm !== id) {
      setConfirm(id);
      return;
    }
    setConfirm(null);
    void run(id, async () => {
      await api.revokeAgentToken(codename, seat, seat === undefined, adminToken);
      onRevoked?.(codename, seat);
    });
  };

  const regrant = (codename: string, seat: string) =>
    void run(`${codename}/${seat}`, async () => onMinted(await api.mintAgentToken(codename, seat, adminToken)));

  const label = (id: string, idle: string) => (busy === id ? 'working...' : confirm === id ? `confirm ${idle}` : idle);

  return (
    <section className="v2-agent-roster">
      <div className="v2-copy-head">
        <span className="v2-meta">Registered agent identities{agents ? ` (${agents.length})` : ''}</span>
        <button type="button" onClick={() => void load()}>refresh</button>
      </div>
      {loadError && <p className="v2-meta v2-err" role="alert">Could not load agents: {loadError}</p>}
      {error && <p className="v2-meta v2-err" role="alert">{error}</p>}
      {!agents ? (
        !loadError && <p className="v2-meta" role="status">loading agents</p>
      ) : agents.length === 0 ? (
        <p className="v2-meta">No agents registered yet.</p>
      ) : (
        <ul className="v2-agent-list">
          {agents.map((a) => (
            <li key={a.id} className="v2-agent-entry">
              <div className="v2-agent-row">
                <span>
                  <strong>{a.codename}</strong>
                  <span className="v2-meta"> · {a.created_at.slice(0, 10)}</span>
                  <span className="v2-meta"> · {a.revoked ? 'revoked' : agentSummary(a)}</span>
                </span>
                {a.reserved ? (
                  <span className="v2-meta">reserved</span>
                ) : a.revoked ? (
                  <RegrantAll agent={a} busy={busy !== null} onRegrant={(seat) => regrant(a.codename, seat)} />
                ) : (
                  <button type="button" disabled={busy !== null} onClick={() => revoke(a.codename)}>
                    {label(`${a.codename}/*`, 'revoke all')}
                  </button>
                )}
              </div>
              {!a.reserved && (a.seats ?? []).map((s) => (
                <div key={s.instance_id} className="v2-agent-seat">
                  <span className="v2-meta">
                    seat {s.instance_id} · {s.revoked ? 'revoked' : `since ${s.created_at.slice(0, 10)}`}
                  </span>
                  {s.revoked ? (
                    <button type="button" disabled={busy !== null} onClick={() => regrant(a.codename, s.instance_id)}>re-grant</button>
                  ) : (
                    <button type="button" disabled={busy !== null} onClick={() => revoke(a.codename, s.instance_id)}>
                      {label(`${a.codename}/${s.instance_id}`, 'revoke')}
                    </button>
                  )}
                </div>
              ))}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
