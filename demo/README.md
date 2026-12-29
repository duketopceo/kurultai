# Kurultai demo instance

`kurultai daemon --demo` boots an isolated, fixture-only instance for
visitors — a live knowledge brain without real data.

## What it is

- `config.toml` — isolated SQLite store
  (`~/.local/share/kurultai/demo/store.db`), one markdown source pointed at
  `demo/corpus/`, 30s poll.
- `corpus/` — hand-curated, public-safe atoms. Six product explainers
  plus nine "Project Meridian" atoms (fictional fleet-telemetry project)
  so search/who-knows/graph have real material. Every file needs YAML
  frontmatter `tags:` or it lands in quarantine.
- `seed.sh` / `entrypoint.sh` — container boot seed. After the daemon is
  healthy it registers two throwaway agents (`scout`, `wright`), posts a
  Hey thread, and writes ontology entities/links plus a pending
  `promote_atom` proposal — so the Brain UI, Hey board, and Ontology tab
  all show content. Best-effort and restart-safe (skips when already
  seeded).
- `--demo` forces loopback bind and ignores `--bind` — the only public
  path is a Cloudflare Tunnel.

Run it:

```bash
# from repo root — root_path in demo/config.toml is cwd-relative
kurultai daemon --demo --port 8429
# or containerized
docker compose -f docker-compose.demo.yml up --build
```

`KURULTAI_DEMO_CONFIG` overrides the config path.

## Public exposure — operator runbook

Pick a public hostname (below: `demo.example.com`) and put Cloudflare
Access in front of it:

- Access app (self-hosted) for `demo.example.com`; note its audience tag
  `<aud-tag>`.
- Policies: an allow rule for the owner's emails and a service-token policy
  for agents.
- Keep the service token's client ID and secret in a secrets manager.

On the target host:

1. **Tunnel** — route `demo.example.com` → `http://localhost:8429` on
   whatever host runs the demo container (named-tunnel ingress entry or
   dashboard → Networks → Tunnels).
2. **DNS** — creating the tunnel route creates the CNAME automatically.
3. **Daemon env** — set on the service:
   `KURULTAI_CF_ACCESS_TEAM=<team>.cloudflareaccess.com` and
   `KURULTAI_CF_ACCESS_AUDS=<aud-tag>`
   — `src/http/cf_access.rs` then verifies `Cf-Access-Jwt-Assertion`.
4. **Portfolio link** — point any demo link at the hostname once DNS
   resolves.

## Deferred

Unauthenticated public tier, auto-provisioning, `kurultai connect`
device flow (kurultai#332).
