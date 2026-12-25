import { useEffect, useState, type FormEvent } from 'react';
import * as api from '../api';
import { READ_TOKEN, resolveApiOrigin, tokenSnippets, urlSnippets } from '../agentConnect';
import type { MintTokenResponse } from '../api';
import { AgentRoster } from './AgentRoster';
import { revokes } from '../agentConnect';

export interface AgentConnectModalProps {
  mcpPath: string;
  /** `null` while unknown. */
  mcpEnabled: boolean | null;
  mcpError?: string | null;
  instanceName?: string | null;
  initialTab?: 'url' | 'mint' | 'oauth';
  onClose: () => void;
}

const PRESET_CODENAMES = [
  'claude',
  'codex',
  'cursor',
  'hermes',
  'antigravity',
] as const;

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
  initialTab = 'url',
  onClose,
}: AgentConnectModalProps) {
  const [tab, setTab] = useState<'url' | 'mint' | 'oauth'>(initialTab);
  const [codename, setCodename] = useState('claude');
  const [instanceId, setInstanceId] = useState('laptop-a');
  const [minting, setMinting] = useState(false);
  const [minted, setMinted] = useState<MintTokenResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [rosterKey, setRosterKey] = useState(0);
  // Server-configured agent URL and whether OAuth is on; `null` while unknown.
  const [server, setServer] = useState<{ apiUrl: string | null; oauth: boolean } | null>(null);
  const [copied, setCopied] = useState<string | null>(null);

  const hostname = typeof window !== 'undefined' ? window.location.hostname : '';
  const origin = typeof window !== 'undefined' ? window.location.origin : '';
  const apiOrigin = resolveApiOrigin(server?.apiUrl, origin);
  const mcpUrl = `${apiOrigin}${mcpPath || '/mcp'}`;
  const lane = resolveLaneName(hostname, instanceName);

  useEffect(() => {
    const ac = new AbortController();
    api.fetchStatus(ac.signal).then(
      (s) => setServer({ apiUrl: s.api_url ?? null, oauth: s.auth?.oauth === true }),
      () => { if (!ac.signal.aborted) setError('Could not read the server URL. Showing this page address.'); },
    );
    return () => ac.abort();
  }, []);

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
      setRosterKey((n) => n + 1);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Token mint failed');
    } finally {
      setMinting(false);
    }
  };

  const previewCodename = codename.trim().toLowerCase() || 'claude';
  const previewSeat = instanceId.trim() || 'default';
  const connectCmd = `kurultai connect ${apiOrigin} --codename ${previewCodename} --instance-id ${previewSeat}`;
  const byUrl = urlSnippets(`kurultai-${lane}`, mcpUrl);
  const shell = minted && tokenSnippets({ lane, codename: minted.codename, seat: minted.instance_id, mcpUrl });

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
            aria-selected={tab === 'url'}
            className={tab === 'url' ? 'on' : ''}
            onClick={() => setTab('url')}
          >
            Connect by URL
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'mint'}
            className={tab === 'mint' ? 'on' : ''}
            onClick={() => setTab('mint')}
          >
            Advanced: mint token
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'oauth'}
            className={tab === 'oauth' ? 'on' : ''}
            onClick={() => setTab('oauth')}
          >
            Device code (/connect)
          </button>
        </div>

        {mcpError && <p className="v2-meta v2-err" role="alert">Could not check whether MCP HTTP is on: {mcpError}</p>}
        {mcpEnabled === false && (
          <p className="v2-meta v2-err">
            MCP HTTP is off (no KURULTAI_MCP_HTTP_SECRET and OAuth is not enabled). REST API tokens still work on /api/*.
          </p>
        )}

        {tab === 'url' ? (
          <div className="v2-modal-body">
            <p className="v2-sum">
              Give an MCP client only the URL. It opens a sign-in page where you approve it and name its seat.
              No token to copy.
            </p>
            {server && !server.oauth && (
              <p className="v2-meta v2-err">
                OAuth is off on this server (set KURULTAI_OAUTH_ISSUER and KURULTAI_PUBLIC_URL). Use a minted token instead.
              </p>
            )}
            <CopyBlock label="MCP URL" value={mcpUrl} copyKey="url" copied={copied} onCopy={handleCopy} />
            <CopyBlock label="Claude Code" value={byUrl.claude} copyKey="url-claude" copied={copied} onCopy={handleCopy} />
            <CopyBlock label="Other MCP clients" value={byUrl.json} copyKey="url-json" copied={copied} onCopy={handleCopy} />
            <AgentRoster reloadKey={rosterKey} onMinted={(m) => { setMinted(m); setTab('mint'); }} onRevoked={(c, seat) => setMinted((m) => (m && revokes(m, c, seat) ? null : m))} />
          </div>
        ) : tab === 'mint' ? (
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
                  label="1. In your shell, then paste the token at the silent prompt"
                  value={READ_TOKEN}
                  copyKey="read-token"
                  copied={copied}
                  onCopy={handleCopy}
                />
                {shell && (
                  <>
                    <CopyBlock label="Save to OmaSeal" value={shell.omaseal} copyKey="omaseal" copied={copied} onCopy={handleCopy} />
                    <CopyBlock label="Claude Code MCP" value={shell.claude} copyKey="claude-cmd" copied={copied} onCopy={handleCopy} />
                  </>
                )}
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

            <AgentRoster
              reloadKey={rosterKey}
              onMinted={setMinted}
              onRevoked={(c, seat) => setMinted((m) => (m && revokes(m, c, seat) ? null : m))}
            />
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
