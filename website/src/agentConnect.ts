/** Text the "Connect an agent" dialog shows. Pure. */

/** The server's configured agent URL, else the page's own origin. */
export function resolveApiOrigin(apiUrl: string | null | undefined, origin: string): string {
  return (apiUrl || origin).replace(/\/+$/, '');
}

export function urlSnippets(name: string, mcpUrl: string) {
  return {
    claude: `claude mcp add --transport http ${name} ${mcpUrl}`,
    json: JSON.stringify({ url: mcpUrl }, null, 2),
  };
}

/** Run first: the token is typed at a silent prompt, so it stays out of shell history. */
export const READ_TOKEN = 'read -rs KURULTAI_TOKEN && export KURULTAI_TOKEN';

/** Shell lines that take the token from `$KURULTAI_TOKEN`, never as a literal. */
export function tokenSnippets(opts: { lane: string; codename: string; seat: string; mcpUrl: string }) {
  const { lane, codename, seat, mcpUrl } = opts;
  return {
    omaseal: `printf '%s' "$KURULTAI_TOKEN" | omaseal set kurultai ${lane}-${codename}-agent-token`,
    claude: `claude mcp add --transport http kurultai-${lane} ${mcpUrl} --header "Authorization: Bearer $KURULTAI_TOKEN" --header "X-Kurultai-Chat: ${seat}"`,
  };
}

/** One `owner/repo` per line or comma, as the settings API takes it. */
export function parseRepoList(raw: string): string[] {
  return raw.split(/[\n,]/).map((s) => s.trim()).filter(Boolean);
}

/** Whether revoking `codename` (one `seat`, or all) kills this freshly minted token. */
export function revokes(minted: { codename: string; instance_id: string }, codename: string, seat?: string): boolean {
  return minted.codename === codename && (seat === undefined || minted.instance_id === seat);
}
