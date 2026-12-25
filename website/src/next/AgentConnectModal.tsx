import { useCallback, useEffect, useState, type FormEvent } from 'react';
import * as api from '../api';
import { agentSummary, visibleAgents } from '../agents';
import type { MintTokenResponse, RegisteredAgent } from '../api';

export interface AgentConnectModalProps {
  mcpPath: string;
  /** `null` while unknown. */
  mcpEnabled: boolean | null;
  mcpError?: string | null;
  instanceName?: string | null;
  initialTab?: 'mint' | 'oauth';
  onClose: () => void;
}

const PRESET_CODENAMES = [
  'claude',
  'codex',
  'cursor',
  'hermes',
  'antigravity',
] as const;

export function resolveApiOrigin(hostname: string, origin: string): string {
  if (hostname === 'work.shippedit.dev') return 'https://api-work.shippedit.dev';
  if (hostname === 'knowledge.shippedit.dev') return 'https://api-knowledge.shippedit.dev';
  return origin;
}

export function resolveLaneName(hostname: string, instanceName?: string | null): 'work' | 'personal' {
  if (hostname.startsWith('work.') || instanceName?.trim().toLowerCase() === 'work') {
    return 'work';
  }
  return 'personal';
}

function CopyBlock({
  label,
  value,
  copyKey,
  copied,
  onCopy,
}: {
  label: string;
  value: string;
  copyKey: string;
  copied: string | null;
  onCopy: (key: string, text: string) => void;
}) {
  return (
    <div className="v2-copy-block">
      <div className="v2-copy-head">
        <span className="v2-meta">{label}</span>
        <button type="button" onClick={() => onCopy(copyKey, value)}>
          {copied === copyKey ? 'copied' : 'copy'}
        </button>
      </div>
      <pre className="v2-meta">{value}</pre>
    </div>
  );
}

export function AgentConnectModal({
  mcpPath,
  mcpEnabled,
  mcpError,
  instanceName,
  initialTab = 'mint',
  onClose,
}: AgentConnectModalProps) {
  const [tab, setTab] = useState<'mint' | 'oauth'>(initialTab);
  const [codename, setCodename] = useState('claude');
  const [instanceId, setInstanceId] = useState('laptop-a');
  const [minting, setMinting] = useState(false);
  const [minted, setMinted] = useState<MintTokenResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  // `null` until a load succeeds.
  const [agents, setAgents] = useState<RegisteredAgent[] | null>(null);
  const [agentsError, setAgentsError] = useState<string | null>(null);
  const [confirmRevoke, setConfirmRevoke] = useState<string | null>(null);
  const [revoking, setRevoking] = useState<string | null>(null);
  const [copied, setCopied] = useState<string | null>(null);

  const hostname = typeof window !== 'undefined' ? window.location.hostname : '';
  const origin = typeof window !== 'undefined' ? window.location.origin : '';
  const apiOrigin = resolveApiOrigin(hostname, origin);
  const mcpUrl = `${apiOrigin}${mcpPath || '/mcp'}`;
  const lane = resolveLaneName(hostname, instanceName);

  const loadAgents = useCallback(async () => {
    try {
      setAgentsError(null);
      setAgents(await api.fetchAgents());
    } catch (e) {
      setAgentsError(api.loadErrorText(e, 'The agent list'));
    }
  }, []);

  useEffect(() => {
    void loadAgents();
  }, [loadAgents]);

  const handleCopy = (key: string, text: string) => {
    navigator.clipboard?.writeText(text).then(
      () => {
        setCopied(key);
        setTimeout(() => setCopied((cur) => (cur === key ? null : cur)), 1800);
      },
      () => setError('Clipboard copy failed — select and copy manually.'),
    );
  };

  const handleMint = async (e: FormEvent) => {
    e.preventDefault();
    const cleanCode = codename.trim().toLowerCase();
    const cleanSeat = instanceId.trim() || 'default';
    if (!cleanCode) {
      setError('Enter an agent codename first.');
      return;
    }
    setMinting(true);
    setError(null);
    try {
      const res = await api.mintAgentToken(cleanCode, cleanSeat);
      setMinted(res);
      await loadAgents();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Token mint failed');
    } finally {
      setMinting(false);
    }
  };

  const handleRevoke = async (targetCodename: string) => {
    if (confirmRevoke !== targetCodename) {
      setConfirmRevoke(targetCodename);
      return;
    }
    setConfirmRevoke(null);
    setRevoking(targetCodename);
    setError(null);
    try {
      await api.revokeAgentToken(targetCodename, undefined, true);
      if (minted?.codename === targetCodename) {
        setMinted(null);
      }
      await loadAgents();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Revoke failed');
    } finally {
      setRevoking(null);
    }
  };

  const roster = agents && visibleAgents(agents);
  const previewCodename = codename.trim().toLowerCase() || 'claude';
  const previewSeat = instanceId.trim() || 'default';
  const connectCmd = `kurultai connect ${apiOrigin} --codename ${previewCodename} --instance-id ${previewSeat}`;

  return (
    <div
      className="v2-scrim"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="v2-palette v2-agent-modal" role="dialog" aria-modal="true" aria-label="Agents & tokens">
        <header className="v2-modal-head">
          <div>
            <strong>Agents &amp; tokens</strong>
            <span className="v2-meta"> · {lane} lane · {apiOrigin}</span>
          </div>
          <button type="button" onClick={onClose}>close</button>
        </header>

        <div className="v2-tabs" role="tablist" aria-label="Agent auth mode">
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'mint'}
            className={tab === 'mint' ? 'on' : ''}
            onClick={() => setTab('mint')}
          >
            Mint token
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'oauth'}
            className={tab === 'oauth' ? 'on' : ''}
            onClick={() => setTab('oauth')}
          >
            Device OAuth (/connect)
          </button>
        </div>

        {mcpError && <p className="v2-meta v2-err" role="alert">Could not check whether MCP HTTP is on: {mcpError}</p>}
        {mcpEnabled === false && (
          <p className="v2-meta v2-err">
            MCP HTTP is off (no KURULTAI_MCP_HTTP_SECRET and OAuth is not enabled). REST API tokens still work on /api/*.
          </p>
        )}

        {tab === 'mint' ? (
          <div className="v2-modal-body">
            <form onSubmit={handleMint} className="v2-agent-form">
              <div className="v2-chip-row" aria-label="Common codenames">
                {PRESET_CODENAMES.map((c) => (
                  <button
                    key={c}
                    type="button"
                    className={codename.trim().toLowerCase() === c ? 'on' : ''}
                    onClick={() => setCodename(c)}
                  >
                    {c}
                  </button>
                ))}
              </div>
              <div className="v2-field-grid">
                <label>
                  <span className="v2-meta">codename</span>
                  <input
                    type="text"
                    value={codename}
                    onChange={(e) => setCodename(e.target.value)}
                    placeholder="claude"
                    maxLength={32}
                    required
                  />
                </label>
                <label>
                  <span className="v2-meta">seat / instance_id</span>
                  <input
                    type="text"
                    value={instanceId}
                    onChange={(e) => setInstanceId(e.target.value)}
                    placeholder="laptop-a"
                    maxLength={64}
                  />
                </label>
              </div>
              <div className="v2-actions">
                <button type="submit" className="v2-primary-btn" disabled={minting || !codename.trim()}>
                  {minting ? 'minting...' : 'Mint seat token'}
                </button>
              </div>
            </form>

            {error && <p className="v2-meta v2-err" role="alert">{error}</p>}

            {minted && (
              <section className="v2-token-reveal" aria-live="polite">
                <div className="v2-copy-head">
                  <strong>
                    {minted.codename}@{minted.instance_id}
                  </strong>
                  <span className="v2-meta v2-warn-text">shown once — save now</span>
                </div>
                <CopyBlock
                  label="Bearer token"
                  value={minted.token}
                  copyKey="raw-token"
                  copied={copied}
                  onCopy={handleCopy}
                />
                <CopyBlock
                  label="Save to OmaSeal (stdin — avoids tty prompt)"
                  value={`printf '%s' '${minted.token}' | omaseal set kurultai ${lane}-${minted.codename}-agent-token`}
                  copyKey="omaseal"
                  copied={copied}
                  onCopy={handleCopy}
                />
                <CopyBlock
                  label="Claude Code MCP"
                  value={`claude mcp add --transport http kurultai-${lane} ${mcpUrl} --header "Authorization: Bearer ${minted.token}" --header "X-Kurultai-Chat: ${minted.instance_id}"`}
                  copyKey="claude-cmd"
                  copied={copied}
                  onCopy={handleCopy}
                />
                <CopyBlock
                  label="Codex / generic MCP JSON"
                  value={JSON.stringify(
                    {
                      url: mcpUrl,
                      headers: {
                        Authorization: `Bearer ${minted.token}`,
                        'X-Kurultai-Chat': minted.instance_id,
                      },
                    },
                    null,
                    2,
                  )}
                  copyKey="mcp-json"
                  copied={copied}
                  onCopy={handleCopy}
                />
              </section>
            )}

            <section className="v2-agent-roster">
              <div className="v2-copy-head">
                <span className="v2-meta">Registered agent identities{roster ? ` (${roster.length})` : ''}</span>
                <button type="button" onClick={() => void loadAgents()}>refresh</button>
              </div>
              {agentsError && <p className="v2-meta v2-err" role="alert">Could not load agents: {agentsError}</p>}
              {!roster ? (
                !agentsError && <p className="v2-meta" role="status">loading agents</p>
              ) : roster.length === 0 ? (
                <p className="v2-meta">No agents registered yet.</p>
              ) : (
                <ul className="v2-agent-list">
                  {roster.map((a) => (
                    <li key={a.id} className="v2-agent-row">
                      <span>
                        <strong>{a.codename}</strong>
                        <span className="v2-meta"> · {a.created_at.slice(0, 10)}</span>
                        <span className="v2-meta"> · {agentSummary(a)}</span>
                      </span>
                      {a.reserved ? (
                        <span className="v2-meta">reserved</span>
                      ) : (
                      <button
                        type="button"
                        disabled={revoking === a.codename}
                        onClick={() => void handleRevoke(a.codename)}
                      >
                        {revoking === a.codename
                          ? 'revoking...'
                          : confirmRevoke === a.codename
                            ? 'confirm revoke all'
                            : 'revoke'}
                      </button>
                      )}
                    </li>
                  ))}
                </ul>
              )}
            </section>
          </div>
        ) : (
          <div className="v2-modal-body">
            <p className="v2-sum">
              Approve agents on remote laptops, servers, or containers using device OAuth (RFC 8628).
              The CLI prints a short user code and polls until you approve it on <code>/connect</code>.
            </p>
            <div className="v2-field-grid">
              <label>
                <span className="v2-meta">codename</span>
                <input
                  type="text"
                  value={codename}
                  onChange={(e) => setCodename(e.target.value)}
                  placeholder="claude"
                  maxLength={32}
                />
              </label>
              <label>
                <span className="v2-meta">seat / instance_id</span>
                <input
                  type="text"
                  value={instanceId}
                  onChange={(e) => setInstanceId(e.target.value)}
                  placeholder="laptop-a"
                  maxLength={64}
                />
              </label>
            </div>
            <CopyBlock
              label="Run on agent machine"
              value={connectCmd}
              copyKey="device-cmd"
              copied={copied}
              onCopy={handleCopy}
            />
            <div className="v2-actions">
              <a className="v2-link-btn" href="/connect" target="_blank" rel="noreferrer">
                Open /connect approval page
              </a>
              <a
                className="v2-link-btn"
                href="https://github.com/duketopceo/kurultai/blob/main/docs/AGENT_CONNECTION_PROMPT.md"
                target="_blank"
                rel="noreferrer"
              >
                Agent setup guide
              </a>
            </div>
            <p className="v2-meta">
              MCP endpoint for bearer-authenticated clients: <code>{mcpUrl}</code>
            </p>
          </div>
        )}
      </div>
    </div>
  );
}
