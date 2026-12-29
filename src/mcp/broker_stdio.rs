//! Stdio relays for `kurultai mcp` (`--broker` and `--remote`).
//!
//! Both speak the same newline-delimited JSON-RPC 2.0 as [`super::server`],
//! forwarding each frame to an upstream `POST /mcp`:
//!
//! - **Broker**: authenticates with the caller's `sess_*` key. The broker
//!   attaches the upstream seat credential and `X-Kurultai-*` stamps; this
//!   process never holds upstream credentials (plan 2026-09-28-001 D4/U3).
//! - **Remote**: reads the seat key named in the agent config from OmaSeal (or
//!   the 0600 key file) at spawn and sends it as a Bearer token. The key never
//!   lands in configs or argv.

use super::server::{read_stdin_frame, rpc_error, write_response, StdinFrame};
use crate::error::{KurultaiError, Result};
use serde_json::{json, Value};
use tokio::io::BufReader;

const MAX_STDIN_LINE: usize = 1_048_576;

/// Session key resolution: explicit flag wins, then env. Agent configs written
/// by `init --agent <x> --broker` export `KURULTAI_SESSION_KEY`.
pub fn resolve_session_key(flag: Option<&str>) -> Result<String> {
    if let Some(k) = flag.map(str::trim).filter(|k| !k.is_empty()) {
        return Ok(k.to_string());
    }
    std::env::var("KURULTAI_SESSION_KEY")
        .ok()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .ok_or_else(|| {
            KurultaiError::config(
                "no broker session key — pass `--session-key` or set KURULTAI_SESSION_KEY \
                 (mint one via `POST /board` on the device broker)",
            )
        })
}

enum Target<'a> {
    Broker {
        url: String,
        session_key: &'a str,
    },
    Remote {
        base_url: String,
        key_name: &'a str,
        token: &'a str,
        chat: Option<&'a str>,
    },
}

/// Run the stdio ↔ broker relay until stdin closes.
pub async fn run_broker_stdio(broker_url: &str, session_key: &str) -> Result<()> {
    let target = Target::Broker {
        url: broker_url.trim_end_matches('/').to_string(),
        session_key,
    };
    run_stdio_loop(&reqwest::Client::new(), &target).await
}

/// Run the stdio ↔ instance `/mcp` relay until stdin closes.
pub async fn run_remote_stdio(remote_url: &str, key_name: &str, chat: Option<&str>) -> Result<()> {
    let base_url = remote_url.trim().trim_end_matches('/').to_string();
    if base_url.is_empty() {
        return Err(KurultaiError::config("remote MCP URL is empty"));
    }
    let key_name = key_name.trim();
    if key_name.is_empty() {
        return Err(KurultaiError::config("remote MCP key name is empty"));
    }
    let chat = chat.map(str::trim).filter(|c| !c.is_empty());
    let token = crate::security::read_agent_key(key_name).ok_or_else(|| {
        KurultaiError::config(format!(
            "no agent key named '{key_name}' found in OmaSeal or agent-key files — \
             unlock OmaSeal if locked, or run `kurultai connect` again"
        ))
    })?;
    let target = Target::Remote {
        base_url,
        key_name,
        token: token.expose(),
        chat,
    };
    run_stdio_loop(&reqwest::Client::new(), &target).await
}

async fn run_stdio_loop(client: &reqwest::Client, target: &Target<'_>) -> Result<()> {
    let stdin = tokio::io::stdin();
    let mut reader = BufReader::new(stdin);
    let mut stdout = tokio::io::stdout();

    loop {
        let line = match read_stdin_frame(&mut reader, MAX_STDIN_LINE).await? {
            StdinFrame::Eof => return Ok(()),
            StdinFrame::TooLarge => {
                write_response(
                    &mut stdout,
                    &rpc_error(Value::Null, -32600, "frame too large"),
                )
                .await?;
                continue;
            }
            StdinFrame::Line(l) => l,
        };
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(m) => m,
            Err(_) => {
                write_response(&mut stdout, &rpc_error(Value::Null, -32700, "parse error")).await?;
                continue;
            }
        };
        let id = msg.get("id").cloned().unwrap_or(Value::Null);
        let is_notification = msg.get("id").is_none();

        match relay_once(client, target, &msg).await {
            Ok(Some(response)) => write_response(&mut stdout, &response).await?,
            Ok(None) => {
                // Upstream accepted without a body (notification path).
                if !is_notification {
                    write_response(
                        &mut stdout,
                        &rpc_error(id, -32000, "upstream returned no response"),
                    )
                    .await?;
                }
            }
            Err(e) => {
                if !is_notification {
                    write_response(&mut stdout, &rpc_error(id, -32000, e.to_string())).await?;
                }
            }
        }
    }
}

async fn relay_once(
    client: &reqwest::Client,
    target: &Target<'_>,
    msg: &Value,
) -> Result<Option<Value>> {
    let req = match target {
        Target::Broker { url, session_key } => client
            .post(format!("{url}/mcp"))
            .header("x-kurultai-session", *session_key)
            .json(msg),
        Target::Remote {
            base_url,
            token,
            chat,
            ..
        } => {
            let mut req = client
                .post(format!("{base_url}/mcp"))
                .bearer_auth(*token)
                .json(msg);
            if let Some(chat) = chat {
                req = req.header("x-kurultai-chat", *chat);
            }
            req
        }
    };
    let res = req.send().await.map_err(|e| {
        let label = target.label();
        KurultaiError::Other(anyhow::anyhow!("{label} unreachable: {e}"))
    })?;
    let status = res.status();
    if status == reqwest::StatusCode::ACCEPTED || status == reqwest::StatusCode::NO_CONTENT {
        return Ok(None);
    }
    let body: Value = res.json().await.unwrap_or_else(|_| {
        json!({ "jsonrpc": "2.0", "error": { "code": -32000, "message": target.non_json_message() } })
    });
    if !status.is_success() {
        let msg = body
            .get("error")
            .and_then(|e| e.get("message").or(Some(e)))
            .and_then(Value::as_str)
            .unwrap_or(target.error_fallback());
        return match target {
            Target::Remote { key_name, .. }
                if status == reqwest::StatusCode::UNAUTHORIZED
                    || status == reqwest::StatusCode::FORBIDDEN =>
            {
                Err(KurultaiError::Other(anyhow::anyhow!(
                    "instance rejected saved key '{key_name}' ({status}) — \
                     run `kurultai connect` again"
                )))
            }
            _ => Err(KurultaiError::Other(anyhow::anyhow!(
                "{} {status}: {msg}",
                target.label()
            ))),
        };
    }
    Ok(if body.is_null() { None } else { Some(body) })
}

impl Target<'_> {
    fn label(&self) -> &'static str {
        match self {
            Target::Broker { .. } => "broker",
            Target::Remote { .. } => "instance",
        }
    }

    fn non_json_message(&self) -> &'static str {
        match self {
            Target::Broker { .. } => "broker returned non-JSON",
            Target::Remote { .. } => "instance returned non-JSON",
        }
    }

    fn error_fallback(&self) -> &'static str {
        match self {
            Target::Broker { .. } => "broker error",
            Target::Remote { .. } => "instance error",
        }
    }
}
