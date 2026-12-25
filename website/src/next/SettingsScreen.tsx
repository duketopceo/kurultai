/** Full-canvas Settings: everything the instance runs with, and the safe edits. */
import { useCallback, useEffect, useState, type FormEvent, type ReactNode } from 'react';
import * as api from '../api';
import { envNote, parseRepoList, revokes } from '../agentConnect';
import type { SettingRow, SettingsResponse, SettingsSource } from '../types';
import { AgentRoster } from './AgentRoster';

type Save = (changes: Record<string, string | boolean | null>) => Promise<void>;

const SOURCE_LABEL: Record<SettingRow['source'], string> = {
  db: 'set here',
  env: 'from environment',
  config: 'from config',
  default: 'default',
};

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="v2-settings-section" aria-label={title}>
      <h2>{title}</h2>
      {children}
    </section>
  );
}

function SettingLine({ row, save, busy }: { row: SettingRow; save: Save; busy: boolean }) {
  const current = row.value === null ? '' : String(row.value);
  const [draft, setDraft] = useState(current);
  useEffect(() => setDraft(current), [current]);
  const toggle = typeof row.value === 'boolean';
  const note = envNote(row);
  return (
    <div className="v2-setting">
      <div>
        <strong>{row.label}</strong>
        <span className="v2-meta"> · {SOURCE_LABEL[row.source]}{row.editable ? '' : ' · read-only'}</span>
        <p className="v2-meta">{row.hint}</p>
        {note && <p className="v2-meta v2-warn-text">{note}</p>}
      </div>
      <div className="v2-setting-control">
        {!row.editable ? (
          <code className="v2-wrap">{current === '' ? '—' : current}</code>
        ) : toggle ? (
          <label className="v2-switch">
            <input type="checkbox" checked={row.value === true} disabled={busy || row.env === false} onChange={(e) => void save({ [row.key]: e.target.checked })} />
            <span>{row.value ? 'on' : 'off'}</span>
          </label>
        ) : (
          <form onSubmit={(e) => { e.preventDefault(); void save({ [row.key]: draft.trim() }); }}>
            <input aria-label={row.label} value={draft} placeholder="off" maxLength={128} onChange={(e) => setDraft(e.target.value)} />
            <button type="submit" disabled={busy || draft.trim() === current || !draft.trim()}>save</button>
          </form>
        )}
        {row.editable && (row.source === 'db' || row.stored != null) && (
          <button type="button" disabled={busy} onClick={() => void save({ [row.key]: null })}>reset</button>
        )}
      </div>
    </div>
  );
}

function SourceCard({ source, save, busy }: { source: SettingsSource; save: Save; busy: boolean }) {
  const current = (source.repos ?? []).join('\n');
  const [draft, setDraft] = useState(current);
  useEffect(() => setDraft(current), [current]);
  const key = source.repos_key;
  return (
    <div className="v2-setting v2-setting--stack">
      <div>
        <strong>{source.name}</strong>
        <span className="v2-meta"> · {source.kind} · {source.enabled ? 'enabled' : 'disabled'} · every {source.poll_interval_secs}s</span>
        {source.root && <p className="v2-meta v2-wrap">{source.root}</p>}
        <p className="v2-meta">Add or remove sources in [sources] in config.toml.</p>
      </div>
      {key && (
        <form onSubmit={(e) => { e.preventDefault(); void save({ [key]: parseRepoList(draft).join(',') }); }}>
          <label className="v2-meta">
            Repositories to sync (owner/repo, one per line{source.repos?.length ? '' : '; empty means every checkout'})
            <textarea rows={Math.min(10, Math.max(3, (source.repos?.length ?? 0) + 1))} value={draft} onChange={(e) => setDraft(e.target.value)} />
          </label>
          <div className="v2-actions">
            <button type="submit" disabled={busy || draft === current || parseRepoList(draft).length === 0}>save list</button>
            {source.repos_source === 'db' && (
              <button type="button" disabled={busy} onClick={() => void save({ [key]: null })}>reset to config</button>
            )}
          </div>
          <p className="v2-meta">Added repos index on the next poll. Removed ones leave at the next full sync.</p>
        </form>
      )}
    </div>
  );
}

function OpenRouterKey({ set, adminToken, reload }: { set: boolean; adminToken: string; reload: () => Promise<void> }) {
  const [key, setKey] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirm, setConfirm] = useState(false);
  const run = async (action: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      const result = await action();
      setKey('');
      await reload();
      if ((result as { still_set?: boolean }).still_set) setError('Key file removed. An environment key is still active.');
    } catch (e) {
      setError(api.errorText(e));
    } finally {
      setBusy(false);
      setConfirm(false);
    }
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    void run(() => api.replaceOpenRouterKey(key.trim(), adminToken));
  };
  return (
    <form onSubmit={submit} className="v2-setting-control">
      <input type="password" autoComplete="off" aria-label="New OpenRouter key" placeholder={set ? 'replace key' : 'set key'} value={key} onChange={(e) => setKey(e.target.value)} />
      <button type="submit" disabled={busy || !key.trim()}>{set ? 'replace' : 'set'}</button>
      {set && (
        <button type="button" disabled={busy} onClick={() => { if (!confirm) setConfirm(true); else void run(() => api.clearOpenRouterKey(adminToken)); }}>
          {confirm ? 'confirm disconnect' : 'disconnect'}
        </button>
      )}
      {error && <span className="v2-meta v2-err" role="alert">{error}</span>}
    </form>
  );
}

export function SettingsScreen() {
  const [data, setData] = useState<SettingsResponse | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [adminToken, setAdminToken] = useState('');
  const [tokenDraft, setTokenDraft] = useState('');
  const [confirmClient, setConfirmClient] = useState<string | null>(null);
  const [regranted, setRegranted] = useState<api.MintTokenResponse | null>(null);
  const [attempt, setAttempt] = useState(0);

  const load = useCallback(async () => {
    try {
      setData(await api.fetchSettings(adminToken));
      setLoadError(null);
    } catch (e) {
      // Keep what is on screen: drafts and a once-shown token live in it.
      setLoadError(api.loadErrorText(e, 'Settings'));
    }
  }, [adminToken]);
  useEffect(() => { void load(); }, [load, attempt]);

  const save: Save = async (changes) => {
    setBusy(true);
    setSaveError(null);
    try {
      setData(await api.patchSettings(changes, adminToken));
    } catch (e) {
      setSaveError(api.errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const removeClient = async (id: string) => {
    if (confirmClient !== id) {
      setConfirmClient(id);
      return;
    }
    setConfirmClient(null);
    setSaveError(null);
    try {
      await api.removeOAuthClient(id, adminToken);
      await load();
    } catch (e) {
      setSaveError(api.errorText(e));
    }
  };

  if (!data) {
    return (
      <div className="v2-settings">
        {!loadError && <p className="v2-meta" role="status">loading settings</p>}
        {loadError && (
          <>
            <p className="v2-err" role="alert">{loadError}</p>
            <form className="v2-setting-control" onSubmit={(e) => { e.preventDefault(); setAdminToken(tokenDraft.trim()); setAttempt((n) => n + 1); }}>
              <input type="password" autoComplete="off" aria-label="Admin token" placeholder="admin token" value={tokenDraft} onChange={(e) => setTokenDraft(e.target.value)} />
              <button type="submit" disabled={!tokenDraft.trim()}>unlock</button>
              <button type="button" onClick={() => void load()}>retry</button>
            </form>
            <p className="v2-meta">The token is kept for this page only.</p>
          </>
        )}
      </div>
    );
  }

  const rows = (group: SettingRow['group']) =>
    data.settings.filter((r) => r.group === group).map((r) => <SettingLine key={r.key} row={r} save={save} busy={busy} />);
  const { instance, auth } = data;
  const fact = (k: string, v: ReactNode) => (
    <div className="v2-setting"><strong>{k}</strong><span className="v2-meta v2-wrap">{v ?? '—'}</span></div>
  );

  return (
    <div className="v2-settings">
      <h1>Settings</h1>
      <p className="v2-meta">Saved values override the environment, which overrides config.toml. A feature switched off in the environment stays off.</p>
      {saveError && <p className="v2-err" role="alert">{saveError}</p>}
      {loadError && <p className="v2-err" role="alert">Could not refresh: {loadError}</p>}
      {!instance.config_loaded && <p className="v2-meta">This daemon did not share its config, so only live state is shown.</p>}

      <Section title="Instance">
        {fact('name', instance.name)}
        {fact('version', instance.version)}
        {fact('uptime', `${Math.floor(instance.uptime_secs / 3600)}h ${Math.floor((instance.uptime_secs % 3600) / 60)}m`)}
        {fact('public URL (KURULTAI_PUBLIC_URL)', instance.public_url)}
        {fact('agent URL (KURULTAI_API_URL)', instance.api_url)}
      </Section>
      <Section title="Access">
        {fact('sign-in mode', auth.mode)}
        {fact('OAuth for agents', auth.oauth ? 'on' : 'off (set KURULTAI_OAUTH_ISSUER and KURULTAI_PUBLIC_URL)')}
        {fact('write policy', auth.write_policy)}
        {fact('admin emails (KURULTAI_ADMIN_EMAILS)', auth.admin_emails)}
      </Section>
      <Section title="Models">{rows('models')}</Section>
      <Section title="Features">{rows('features')}</Section>
      <Section title="Sources and repositories">
        {data.sources.length === 0 && <p className="v2-meta">No sources configured.</p>}
        {data.sources.map((s) => <SourceCard key={s.name} source={s} save={save} busy={busy} />)}
      </Section>
      <Section title="API keys">
        {data.secrets.map((s) => (
          <div key={s.id} className="v2-setting">
            <div>
              <strong>{s.id}</strong>
              <span className="v2-meta"> · {s.set ? 'set' : 'not set'}</span>
              <p className="v2-meta">{s.hint}</p>
            </div>
            {s.editable && s.id === 'openrouter' && <OpenRouterKey set={s.set} adminToken={adminToken} reload={load} />}
          </div>
        ))}
      </Section>
      <Section title="OAuth clients">
        {data.oauth_clients.length === 0 && <p className="v2-meta">No clients have registered.</p>}
        {data.oauth_clients.map((c) => (
          <div key={c.client_id} className="v2-setting">
            <div>
              <strong>{c.client_name}</strong>
              <span className="v2-meta"> · {c.kind} · {c.approved_at ? `approved ${c.approved_at.slice(0, 10)}` : 'never approved'}</span>
              <p className="v2-meta v2-wrap">{c.redirect_uris.join(' ')}</p>
            </div>
            <button type="button" aria-label={`remove ${c.client_name}`} onClick={() => void removeClient(c.client_id)} onBlur={() => setConfirmClient(null)}>
              {confirmClient === c.client_id ? 'confirm remove' : 'remove'}
            </button>
          </div>
        ))}
      </Section>
      <Section title="Agents and seats">
        {regranted && (
          <div className="v2-token-reveal" aria-live="polite">
            <strong>{regranted.codename}@{regranted.instance_id}</strong>
            <span className="v2-meta v2-warn-text"> new token, shown once</span>
            <pre className="v2-meta v2-wrap">{regranted.token}</pre>
            <button type="button" onClick={() => void navigator.clipboard?.writeText(regranted.token)}>copy</button>
            <button type="button" onClick={() => setRegranted(null)}>done</button>
          </div>
        )}
        <AgentRoster
          adminToken={adminToken}
          onMinted={setRegranted}
          onRevoked={(c, seat) => setRegranted((m) => (m && revokes(m, c, seat) ? null : m))}
        />
      </Section>
      <Section title="Config">{rows('config')}</Section>
    </div>
  );
}
