//! `kurultai connect <instance-url>` — RFC 8628 device-authorization onboarding.
//!
//! One browser login replaces manual `agent add` key minting: the CLI requests a
//! device code, the human approves at `/connect`, the daemon mints a seat key
//! for `(codename, instance_id)`, and the CLI stores it via `omaseal` (or a 0600
//! key file under `~/.config/kurultai/agent-keys/`) and wires MCP agents to the
//! connected instance through the stdio relay. Configs carry the saved key name,
//! not the key itself; keys never land in `config.toml` or stdout.

use crate::error::KurultaiError;
use crate::mcp::AgentTarget;
use crate::Result;
use serde::Deserialize;
use std::io::{IsTerminal, Write};
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct ConnectOptions {
    /// Instance base URL, e.g. `https://knowledge.shippedit.dev` or `http://127.0.0.1:8421`.
    pub url: String,
    /// Codename for the agent row (product family). Server default: "anonymous".
    pub codename: Option<String>,
    /// Seat id distinguishing concurrent machines under one codename.
    pub instance_id: Option<String>,
    /// MCP clients to wire to the connected instance after the key lands.
    pub agent: AgentTarget,
    /// Never open a browser.
    pub no_open: bool,
    /// Lane (`dev`/`staging`/`prod`) namespaced into the credential name.
    pub lane: String,
}

#[derive(Debug, Deserialize)]
struct DeviceCodeResponse {
    code: String,
    user_code: String,
    verify_url: String,
    expires_in: u64,
    interval: u64,
}

#[derive(Debug, Deserialize)]
struct DeviceTokenResponse {
    agent_key: String,
    codename: String,
    instance_id: String,
}

/// Default seat id: `KURULTAI_INSTANCE_ID` → persistent `<config-dir>/seat-id`
/// → `$HOSTNAME` → `hostname` → "default". The seat file mints
/// `{hostname}-{rand}` once and is reused across sessions, so each
/// machine/profile keeps a stable, unique seat instead of every agent on one
/// host collapsing into `devin@<hostname>` and rotating each other's key.
fn default_instance_id() -> String {
    if let Ok(v) = std::env::var("KURULTAI_INSTANCE_ID") {
        let v = v.trim();
        if !v.is_empty() {
            return v.to_string();
        }
    }
    if let Some(id) = persistent_seat_id() {
        return id;
    }
    hostname().unwrap_or_else(|| "default".to_string())
}

fn hostname() -> Option<String> {
    if let Ok(v) = std::env::var("HOSTNAME") {
        let v = v.trim();
        if !v.is_empty() {
            return Some(v.to_string());
        }
    }
    if let Ok(out) = Command::new("hostname").output() {
        let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !v.is_empty() {
            return Some(v);
        }
    }
    None
}

/// Read `<config-dir>/seat-id`, minting `{hostname}-{6hex}` on first use.
/// Returns None when the config dir is unavailable so callers fall back to
/// the hostname default.
fn persistent_seat_id() -> Option<String> {
    let path = crate::config::config_path().ok()?.with_file_name("seat-id");
    persistent_seat_id_at(&path)
}

fn persistent_seat_id_at(path: &std::path::Path) -> Option<String> {
    if let Ok(v) = std::fs::read_to_string(path) {
        let v = v.trim();
        if !v.is_empty() {
            return Some(v.to_string());
        }
    }
    let rand = uuid::Uuid::new_v4().to_string().replace('-', "");
    let id = format!(
        "{}-{}",
        hostname().unwrap_or_else(|| "seat".into()),
        &rand[..6]
    );
    std::fs::create_dir_all(path.parent()?).ok()?;
    std::fs::write(path, format!("{id}\n")).ok()?;
    Some(id)
}

/// Sanitize a seat id for use inside a credential name (`devin@host` → `devin-host`).
pub(crate) fn seat_slug(instance_id: &str) -> String {
    instance_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

fn binary_available(name: &str) -> bool {
    Command::new(name)
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

/// True for a Cloudflare Access login URL (team domain or `/cdn-cgi/access/login`).
fn is_access_login(url: &reqwest::Url) -> bool {
    url.host_str()
        .is_some_and(|h| h.ends_with(".cloudflareaccess.com"))
        || url.path().contains("/cdn-cgi/access/login")
}

/// HTTP client for the device flow. Redirects behave as usual, except that an
/// Access login redirect is returned as-is so the caller can name the problem.
fn device_flow_client() -> Result<reqwest::Client> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if is_access_login(attempt.url()) {
            attempt.stop()
        } else {
            reqwest::redirect::Policy::default().redirect(attempt)
        }
    });
    reqwest::Client::builder()
        .redirect(policy)
        .build()
        .map_err(|e| KurultaiError::Other(anyhow::anyhow!("HTTP client setup failed: {e}")))
}

/// Error out when `res` is a redirect to a Cloudflare Access login.
fn reject_access_redirect(base: &str, res: &reqwest::Response) -> Result<()> {
    let to_access = res.status().is_redirection()
        && res
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| res.url().join(v).ok())
            .is_some_and(|u| is_access_login(&u));
    if to_access {
        return Err(KurultaiError::Other(anyhow::anyhow!(
            "{base} is behind Cloudflare Access: {} redirected to a login page. \
             Run `kurultai connect` against the API host instead (the direct host \
             without Access, often an `api-` hostname). Access service \
             tokens only help clients that send CF-Access-Client-Id/Secret headers; \
             `connect` does not.",
            res.url().path()
        )));
    }
    Ok(())
}

/// Store the minted agent key: `omaseal` when on PATH, else a 0600 key file.
/// Returns a one-line, secret-free description of where it landed.
fn store_agent_key(name: &str, key: &str) -> Result<String> {
    if binary_available("omaseal") {
        let mut child = Command::new("omaseal")
            .args(["set", "kurultai", name])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .map_err(|e| KurultaiError::Other(anyhow::anyhow!("omaseal spawn: {e}")))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(key.as_bytes());
        }
        let status = child
            .wait()
            .map_err(|e| KurultaiError::Other(anyhow::anyhow!("omaseal wait: {e}")))?;
        if status.success() {
            return Ok(format!("omaseal `kurultai/{name}`"));
        }
        eprintln!("warning: omaseal set failed — falling back to key file");
    }
    let path = crate::security::write_agent_key_file(name, key)?;
    Ok(format!("{} (0600)", path.display()))
}

pub async fn run(opts: ConnectOptions) -> Result<()> {
    let client = device_flow_client()?;
    let base = opts.url.trim_end_matches('/').to_string();
    let instance_id = opts.instance_id.clone().unwrap_or_else(default_instance_id);

    let code_resp = client
        .post(format!("{base}/api/device/code"))
        .json(&serde_json::json!({
            "client_id": "kurultai-cli",
            "codename": opts.codename.as_deref().unwrap_or(""),
            "instance_id": &instance_id,
        }))
        .send()
        .await
        .map_err(|e| {
            KurultaiError::Other(anyhow::anyhow!("device code request to {base} failed: {e}"))
        })?;
    reject_access_redirect(&base, &code_resp)?;
    if !code_resp.status().is_success() {
        let status = code_resp.status();
        let text = code_resp.text().await.unwrap_or_default();
        return Err(KurultaiError::Other(anyhow::anyhow!(
            "device code request failed: {status} {text}"
        )));
    }
    let code_resp = code_resp.json::<DeviceCodeResponse>().await.map_err(|e| {
        KurultaiError::Other(anyhow::anyhow!("device code response parse failed: {e}"))
    })?;

    println!("Code:     {}", code_resp.user_code);
    println!("Approve:  {}", code_resp.verify_url);

    // Browser only on an interactive TTY — SSH/piped sessions just poll.
    if !opts.no_open && std::io::stdout().is_terminal() {
        crate::webui::open_browser(&code_resp.verify_url);
    }

    let interval = std::cmp::max(code_resp.interval, 2);
    let deadline = Instant::now() + Duration::from_secs(code_resp.expires_in);

    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_secs(interval)).await;

        let res = client
            .post(format!("{base}/api/device/token"))
            .json(&serde_json::json!({ "code": &code_resp.code }))
            .send()
            .await
            .map_err(|e| KurultaiError::Other(anyhow::anyhow!("token poll failed: {e}")))?;

        reject_access_redirect(&base, &res)?;

        match res.status().as_u16() {
            200 => {
                let token = res.json::<DeviceTokenResponse>().await.map_err(|e| {
                    KurultaiError::Other(anyhow::anyhow!("token response parse failed: {e}"))
                })?;
                // Seat-scoped name: two seats under one codename+lane on the
                // same machine must not overwrite each other's stored key.
                let name = format!(
                    "{}-{}-{}-agent-token",
                    opts.lane,
                    token.codename,
                    seat_slug(&token.instance_id)
                );
                let where_stored = store_agent_key(&name, &token.agent_key)?;
                println!();
                println!(
                    "Connected as '{}' (seat '{}').",
                    token.codename, token.instance_id
                );
                println!("Agent key stored in {where_stored}.");
                let wired = crate::mcp::wire_agent_remote(
                    opts.agent,
                    &base,
                    &name,
                    Some(&token.instance_id),
                )?;
                for p in &wired {
                    println!("MCP wired: {}", p.display());
                }
                println!("Done. If this key is ever revoked, run `kurultai connect` again.");
                return Ok(());
            }
            // 428 PRECONDITION_REQUIRED — still waiting on the human.
            428 => {
                eprint!(".");
                continue;
            }
            410 => {
                return Err(KurultaiError::Other(anyhow::anyhow!(
                    "code expired — run `kurultai connect` again"
                )));
            }
            403 => {
                return Err(KurultaiError::Other(anyhow::anyhow!(
                    "connection request was denied"
                )));
            }
            status => {
                let text = res.text().await.unwrap_or_default();
                return Err(KurultaiError::Other(anyhow::anyhow!(
                    "token poll returned {status}: {text}"
                )));
            }
        }
    }

    Err(KurultaiError::Other(anyhow::anyhow!(
        "code expired before approval — run `kurultai connect` again"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_id_prefers_env() {
        unsafe {
            std::env::set_var("KURULTAI_INSTANCE_ID", "ci-seat-7");
        }
        assert_eq!(default_instance_id(), "ci-seat-7");
        unsafe {
            std::env::remove_var("KURULTAI_INSTANCE_ID");
        }
    }

    #[test]
    fn instance_id_never_empty() {
        assert!(!default_instance_id().is_empty());
    }

    #[test]
    fn seat_id_persists_across_calls() {
        // Seat file must be stable: same profile → same id on every call.
        // Uses a tempdir — the real config path races with parallel tests
        // that mint seats via default_instance_id.
        let dir = std::env::temp_dir().join(format!("kurultai-seat-test-{}", uuid::Uuid::new_v4()));
        let path = dir.join("seat-id");
        let a = persistent_seat_id_at(&path).expect("tempdir seat mints");
        let b = persistent_seat_id_at(&path).expect("tempdir seat reloads");
        assert_eq!(a, b);
        assert!(!a.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Serve `router` on an ephemeral loopback port; returns its base URL.
    async fn serve(router: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router).await });
        format!("http://{addr}")
    }

    async fn connect_error(base: String) -> String {
        run(ConnectOptions {
            url: base,
            codename: Some("test".into()),
            instance_id: Some("test-seat".into()),
            agent: AgentTarget::None,
            no_open: true,
            lane: "dev".into(),
        })
        .await
        .expect_err("connect must fail")
        .to_string()
    }

    fn redirect(status: u16, to: &'static str) -> axum::routing::MethodRouter {
        axum::routing::any(move || async move {
            (
                axum::http::StatusCode::from_u16(status).unwrap(),
                [(axum::http::header::LOCATION, to)],
            )
        })
    }

    const LOGIN: &str = "/cdn-cgi/access/login/knowledge.example";

    #[tokio::test]
    async fn access_redirect_on_device_code_names_the_problem() {
        for status in [302, 303] {
            let router = axum::Router::new()
                .route("/api/device/code", redirect(status, LOGIN))
                .route(LOGIN, axum::routing::any(|| async { "<html>login</html>" }));
            let err = connect_error(serve(router).await).await;
            assert!(err.contains("behind Cloudflare Access"), "{err}");
            assert!(err.contains("API host"), "{err}");
            assert!(err.contains("service tokens"), "{err}");
        }
    }

    #[tokio::test]
    async fn access_redirect_on_token_poll_names_the_problem() {
        let router = axum::Router::new()
            .route(
                "/api/device/code",
                axum::routing::post(|| async {
                    axum::Json(serde_json::json!({
                        "code": "c", "user_code": "u", "verify_url": "http://localhost/v",
                        "expires_in": 30, "interval": 2
                    }))
                }),
            )
            .route("/api/device/token", redirect(302, LOGIN))
            .route(LOGIN, axum::routing::any(|| async { "<html>login</html>" }));
        let err = connect_error(serve(router).await).await;
        assert!(err.contains("behind Cloudflare Access"), "{err}");
    }

    #[tokio::test]
    async fn other_redirects_are_still_followed() {
        let router = axum::Router::new()
            .route("/api/device/code", redirect(307, "/moved"))
            .route(
                "/moved",
                axum::routing::post(|| async { (axum::http::StatusCode::IM_A_TEAPOT, "moved") }),
            );
        let err = connect_error(serve(router).await).await;
        assert!(err.contains("418"), "{err}");
    }

    #[test]
    fn access_login_urls_are_recognised() {
        let is = |u: &str| is_access_login(&reqwest::Url::parse(u).unwrap());
        assert!(is("https://team.cloudflareaccess.com/anything"));
        assert!(is("https://app.example.com/cdn-cgi/access/login/app"));
        assert!(!is("https://evilcloudflareaccess.com/"));
        assert!(!is("https://app.example.com/login"));
    }

    #[test]
    fn seat_slug_replaces_unsafe_chars() {
        assert_eq!(seat_slug("devin@pace-server"), "devin-pace-server");
        assert_eq!(seat_slug("omarchy"), "omarchy");
        assert_eq!(seat_slug("my seat/1"), "my-seat-1");
    }

    #[test]
    fn key_name_is_lane_and_seat_scoped() {
        // Mirrors the store_agent_key naming used on success — two seats of
        // the same codename+lane must produce different credential names.
        let name = |seat: &str| format!("{}-{}-{}-agent-token", "dev", "cursor", seat_slug(seat));
        assert_eq!(name("omarchy"), "dev-cursor-omarchy-agent-token");
        assert_ne!(name("omarchy"), name("pace-server"));
    }
}
