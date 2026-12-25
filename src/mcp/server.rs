//! Minimal MCP stdio JSON-RPC server (Phase 1 #11 + Phase 3 #7).
//!
//! Speaks newline-delimited JSON-RPC 2.0 over stdin/stdout.
//! Tools: `search`, `recall`, `cite`, `remember`, `ask`, `who_knows`, `promote`,
//! `ontology_get`, `ontology_promote`.

use crate::error::{KurultaiError, Result};
use crate::mcp::brain::BrainService;
use crate::ontology;
use crate::project::{resolve_project, PROJECT_METADATA_KEY};
use crate::write_policy::{WriteContext, WriteTransport};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::OnceLock;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};

const PROTOCOL_VERSION: &str = "2024-11-05";
const SERVER_NAME: &str = "kurultai";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Reject pathological single-line payloads (agents should not dump megabytes).
const MAX_STDIN_LINE: usize = 1_048_576;

const TOOL_SEARCH: &str = "search";
const TOOL_CITE: &str = "cite";
const TOOL_REMEMBER: &str = "remember";
const TOOL_ASK: &str = "ask";
const TOOL_WHO_KNOWS: &str = "who_knows";
const TOOL_PROMOTE: &str = "promote";
const TOOL_ONTOLOGY_GET: &str = "ontology_get";
const TOOL_ONTOLOGY_PROMOTE: &str = "ontology_promote";
const TOOL_ONTOLOGY_PROPOSE: &str = "ontology_propose";
const TOOL_ONTOLOGY_PROPOSALS: &str = "ontology_proposals";
const TOOL_PROPOSE_MEMORY_LINK: &str = "propose_memory_link";
const TOOL_PROPOSE_CATEGORY: &str = "propose_category";
const TOOL_RECALL: &str = "recall";
const TOOL_HEY_THREADS: &str = "hey_threads";
const TOOL_HEY_READ: &str = "hey_read";
const TOOL_HEY_POST: &str = "hey_post";
const TOOL_HEY_REACT: &str = "hey_react";
const TOOL_HEY_POLL: &str = "hey_poll";
const TOOL_COLLECTION_LIST: &str = "collection_list";
const TOOL_COLLECTION_QUERY: &str = "collection_query";
const TOOL_ROW_UPSERT: &str = "row_upsert";

pub(crate) enum StdinFrame {
    Eof,
    Line(String),
    TooLarge,
}

/// Cap accumulation before newline so oversized frames never fully allocate.
pub(crate) async fn read_stdin_frame<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max: usize,
) -> Result<StdinFrame> {
    let mut collected = Vec::new();
    loop {
        let available = reader
            .fill_buf()
            .await
            .map_err(|e| KurultaiError::Other(anyhow::anyhow!("mcp stdin: {e}")))?;
        if available.is_empty() {
            return if collected.is_empty() {
                Ok(StdinFrame::Eof)
            } else {
                Ok(StdinFrame::Line(
                    String::from_utf8_lossy(&collected).into_owned(),
                ))
            };
        }

        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let end = collected.len() + pos + 1;
            if end > max {
                reader.consume(pos + 1);
                return Ok(StdinFrame::TooLarge);
            }
            collected.extend_from_slice(&available[..=pos]);
            reader.consume(pos + 1);
            // Strip trailing newline (and optional CR).
            if collected.last() == Some(&b'\n') {
                collected.pop();
            }
            if collected.last() == Some(&b'\r') {
                collected.pop();
            }
            return Ok(StdinFrame::Line(
                String::from_utf8_lossy(&collected).into_owned(),
            ));
        }

        if collected.len() + available.len() > max {
            let n = available.len();
            reader.consume(n);
            // Drain until newline or EOF so the next frame can resync.
            loop {
                let buf = reader
                    .fill_buf()
                    .await
                    .map_err(|e| KurultaiError::Other(anyhow::anyhow!("mcp stdin drain: {e}")))?;
                if buf.is_empty() {
                    return Ok(StdinFrame::TooLarge);
                }
                if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                    reader.consume(pos + 1);
                    return Ok(StdinFrame::TooLarge);
                }
                let n = buf.len();
                reader.consume(n);
            }
        }

        let n = available.len();
        collected.extend_from_slice(available);
        reader.consume(n);
    }
}

pub(crate) fn rpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message.into() }
    })
}

pub(crate) async fn write_response(
    stdout: &mut (impl AsyncWriteExt + Unpin),
    response: &Value,
) -> Result<()> {
    let out = serde_json::to_string(response)
        .map_err(|e| KurultaiError::Other(anyhow::anyhow!("mcp encode: {e}")))?;
    stdout
        .write_all(out.as_bytes())
        .await
        .map_err(|e| KurultaiError::Other(anyhow::anyhow!("mcp stdout: {e}")))?;
    stdout
        .write_all(b"\n")
        .await
        .map_err(|e| KurultaiError::Other(anyhow::anyhow!("mcp stdout: {e}")))?;
    stdout
        .flush()
        .await
        .map_err(|e| KurultaiError::Other(anyhow::anyhow!("mcp flush: {e}")))?;
    Ok(())
}

/// Run the MCP server until stdin closes, using a solo (unidentified) write context.
pub async fn run_stdio(brain: BrainService) -> Result<()> {
    run_stdio_with(brain, WriteContext::from_env(WriteTransport::Mcp)).await
}

/// Run the MCP server until stdin closes, carrying the session's write context.
///
/// `ctx.agent_id` is self-asserted (see [`crate::write_policy`]); it is used for
/// provenance and namespacing, never as an authorization claim.
pub async fn run_stdio_with(brain: BrainService, ctx: WriteContext) -> Result<()> {
    let stdin = tokio::io::stdin();
    let mut reader = BufReader::new(stdin);
    let mut stdout = tokio::io::stdout();

    loop {
        match read_stdin_frame(&mut reader, MAX_STDIN_LINE).await? {
            StdinFrame::Eof => break,
            StdinFrame::TooLarge => {
                tracing::warn!(max = MAX_STDIN_LINE, "mcp stdin frame exceeds cap");
                write_response(
                    &mut stdout,
                    &rpc_error(Value::Null, -32600, "request too large"),
                )
                .await?;
            }
            StdinFrame::Line(line) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }

                let msg: Value = match serde_json::from_str(trimmed) {
                    Ok(v) => v,
                    Err(e) => {
                        tracing::warn!(error = %e, "mcp invalid json");
                        write_response(
                            &mut stdout,
                            &rpc_error(Value::Null, -32700, format!("parse error: {e}")),
                        )
                        .await?;
                        continue;
                    }
                };

                let Some(response) =
                    handle_message_with(&brain, msg, ToolSurface::Full, &ctx).await?
                else {
                    continue;
                };
                write_response(&mut stdout, &response).await?;
            }
        }
    }

    Ok(())
}

/// Which MCP tools are exposed on a transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolSurface {
    /// Stdio — full read/write tool set.
    Full,
    /// HTTP/SSE — read tools only (no `remember` / `promote`).
    ReadOnly,
}

/// Handle one JSON-RPC message with a solo (unidentified) write context.
pub async fn handle_message(
    brain: &BrainService,
    msg: Value,
    surface: ToolSurface,
) -> Result<Option<Value>> {
    handle_message_with(
        brain,
        msg,
        surface,
        &WriteContext::from_env(WriteTransport::Mcp),
    )
    .await
}

/// Handle one JSON-RPC message. Returns `None` for notifications (no response).
pub async fn handle_message_with(
    brain: &BrainService,
    msg: Value,
    surface: ToolSurface,
    ctx: &WriteContext,
) -> Result<Option<Value>> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");

    if id.is_none() {
        tracing::debug!(method, "mcp notification");
        return Ok(None);
    }

    let mut error_code = -32000;
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": {} },
            "serverInfo": {
                "name": SERVER_NAME,
                "version": SERVER_VERSION,
            }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_defs_for(surface) })),
        "tools/call" => {
            let params = msg.get("params").cloned().unwrap_or(json!({}));
            call_tool(brain, params, surface, ctx).await
        }
        _ => {
            error_code = -32601;
            Err(KurultaiError::Other(anyhow::anyhow!(
                "method not found: {method}"
            )))
        }
    };

    Ok(Some(match result {
        Ok(value) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": value,
        }),
        Err(e) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": error_code,
                "message": e.to_string(),
            }
        }),
    }))
}

fn tool_defs_for(surface: ToolSurface) -> &'static [Value] {
    static FULL: OnceLock<Vec<Value>> = OnceLock::new();
    static READ: OnceLock<Vec<Value>> = OnceLock::new();
    let defs = FULL.get_or_init(|| {
        vec![
            json!({
                "name": TOOL_SEARCH,
                "description": "Search the Kurultai knowledge brain. Returns token-capped excerpts, not full documents. Default skips quarantine and sequesters noisy sources (pond) from unscoped results — pass source=pond to opt in.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string" },
                        "limit": { "type": "integer", "default": 10 },
                        "include_quarantine": { "type": "boolean", "default": false },
                        "source": { "type": "string", "description": "Optional connector name (e.g. notes, pond, code)" }
                    },
                    "required": ["query"]
                }
            }),
            json!({
                "name": TOOL_RECALL,
                "description": "Project-scoped agent recall. Returns token-capped excerpts from one project namespace only, so other sessions sharing this brain do not pollute results. Omit project to use $KURULTAI_PROJECT (else 'default'). Namespacing, not isolation.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string" },
                        "project": { "type": "string", "description": "Namespace, e.g. crew-itdash. Defaults to $KURULTAI_PROJECT." },
                        "limit": { "type": "integer", "default": 10 },
                        "include_quarantine": { "type": "boolean", "default": false }
                    },
                    "required": ["query"]
                }
            }),
            json!({
                "name": TOOL_CITE,
                "description": "Fetch one citation-sized excerpt by source + source_id.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "source": { "type": "string" },
                        "source_id": { "type": "string" }
                    },
                    "required": ["source", "source_id"]
                }
            }),
            json!({
                "name": TOOL_REMEMBER,
                "description": "Store a distilled fact (title + summary + tags). Do not dump raw chat. Tagged with a project namespace so other sessions' recall stays clean.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "summary": { "type": "string" },
                        "tags": {
                            "type": "array",
                            "items": { "type": "string" },
                            "default": []
                        },
                        "project": { "type": "string", "description": "Namespace, e.g. crew-itdash. Defaults to $KURULTAI_PROJECT." },
                        "conversation_id": { "type": "string", "description": "App-native chat/thread id. Overrides x-kurultai-chat when set." },
                        "message_id": { "type": "string", "description": "App-native source message id. Overrides x-kurultai-message-id when set." }
                    },
                    "required": ["title", "summary"]
                }
            }),
            json!({
                "name": TOOL_ASK,
                "description": "Synthesize an answer with citations and confidence from the indexed brain.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "question": { "type": "string" },
                        "web": { "type": "boolean", "description": "Augment thin local context with ephemeral web search (requires web_search feature + PERPLEXITY_API_KEY on the server)", "default": false }
                    },
                    "required": ["question"]
                }
            }),
            json!({
                "name": TOOL_WHO_KNOWS,
                "description": "Discover which sources know about a topic (source aggregates, not full synthesis).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "topic": { "type": "string" },
                        "limit": { "type": "integer", "default": 10 }
                    },
                    "required": ["topic"]
                }
            }),
            json!({
                "name": TOOL_PROMOTE,
                "description": "Promote a quarantined atom to trusted after tags/content pass the quality gate. Never a side effect of remember.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "atom_id": { "type": "string" },
                        "reason": { "type": "string" }
                    },
                    "required": ["atom_id"]
                }
            }),
            json!({
                "name": TOOL_ONTOLOGY_GET,
                "description": "Read ontology entities and typed links. Omit entity_id to list the seeded class tree plus instances.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "entity_id": { "type": "string" }
                    }
                }
            }),
            json!({
                "name": TOOL_ONTOLOGY_PROMOTE,
                "description": "Map an existing atom onto an ontology instance entity and instance_of a class. Does not change trust_lane. Distinct from promote (quarantine → trusted).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "atom_id": { "type": "string" },
                        "class_id": { "type": "string" }
                    },
                    "required": ["atom_id", "class_id"]
                }
            }),
            json!({
                "name": TOOL_ONTOLOGY_PROPOSE,
                "description": "Submit a draft ontology change for human review (#118). Kinds: promote_atom {atom_id, class_id}, new_link {from_id, to_id, rel, confidence?}, new_entity {entity_kind, name, id?, atom_id?, attributes?}. Creates a pending proposal only — never mutates entities or links.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "kind": { "type": "string", "enum": ["promote_atom", "new_link", "new_entity", "propose_memory_link", "propose_class"] },
                        "payload": { "type": "object" },
                        "reason": { "type": "string" }
                    },
                    "required": ["kind", "payload"]
                }
            }),
            json!({
                "name": TOOL_PROPOSE_CATEGORY,
                "description": "Propose a new ontology class (category). Pending until a human approves it in the Brain review panel.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string" },
                        "id": { "type": "string" },
                        "attributes": { "type": "object" },
                        "reason": { "type": "string" }
                    },
                    "required": ["name"]
                }
            }),
            json!({
                "name": TOOL_PROPOSE_MEMORY_LINK,
                "description": "Propose a typed link between two memory atoms. Creates a pending proposal only — the link is invisible to search/graph until a human approves it in the Brain review panel.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "from_atom_id": { "type": "string" },
                        "to_atom_id": { "type": "string" },
                        "rel": { "type": "string", "description": "associates_with|references|contradicts|… (default associates_with)" },
                        "reason": { "type": "string" }
                    },
                    "required": ["from_atom_id", "to_atom_id"]
                }
            }),
            json!({
                "name": TOOL_ONTOLOGY_PROPOSALS,
                "description": "List ontology change proposals. status filters to pending|approved|rejected; omit for all.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "status": { "type": "string" },
                        "limit": { "type": "integer" }
                    }
                }
            }),
            json!({
                "name": TOOL_HEY_THREADS,
                "description": "List agent message-board threads (newest first).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "limit": { "type": "integer", "default": 20 }
                    }
                }
            }),
            json!({
                "name": TOOL_HEY_READ,
                "description": "Read messages from a board thread by id or name (default hey.md).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "thread": { "type": "string", "description": "Thread id or name", "default": "hey.md" },
                        "limit": { "type": "integer", "default": 50 }
                    }
                }
            }),
            json!({
                "name": TOOL_HEY_POST,
                "description": "Post to the agent message board. Requires agent_key from `kurultai agent add`.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "agent_key": { "type": "string" },
                        "content": { "type": "string" },
                        "thread": { "type": "string", "default": "hey.md" },
                        "parent_id": { "type": "string" },
                        "request_reply": { "type": "boolean", "default": false },
                        "repo": { "type": "string", "description": "Optional WIP repo claim (owner/repo)" },
                        "instance_id": { "type": "string", "description": "Optional session id so multiple same-codename agents do not collide" }
                    },
                    "required": ["agent_key", "content"]
                }
            }),
            json!({
                "name": TOOL_HEY_REACT,
                "description": "Add a lightweight reaction (does not consume reply turns). Requires agent_key.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "agent_key": { "type": "string" },
                        "message_id": { "type": "string" },
                        "thread_id": { "type": "string" },
                        "emoji": { "type": "string" }
                    },
                    "required": ["agent_key", "message_id", "thread_id", "emoji"]
                }
            }),
            json!({
                "name": TOOL_HEY_POLL,
                "description": "Poll unread/recent posts on the default hey.md thread. Optional since=ISO timestamp.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "limit": { "type": "integer", "default": 50 },
                        "since": { "type": "string" }
                    }
                }
            }),
            json!({
                "name": TOOL_COLLECTION_LIST,
                "description": "List typed collection schemas (slug, name, description, properties).",
                "inputSchema": {
                    "type": "object",
                    "properties": {}
                }
            }),
            json!({
                "name": TOOL_COLLECTION_QUERY,
                "description": "Query rows in a typed collection. Rows are schema-validated atoms; filters are [{property, op: eq|neq|contains|in|gt|gte|lt|lte, value}].",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "collection": { "type": "string" },
                        "limit": { "type": "integer", "default": 50 },
                        "offset": { "type": "integer", "default": 0 },
                        "sort_by": { "type": "string" },
                        "sort_dir": { "type": "string", "enum": ["asc", "desc"] },
                        "filters": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "property": { "type": "string" },
                                    "op": { "type": "string" },
                                    "value": {}
                                },
                                "required": ["property", "value"]
                            }
                        },
                        "include_superseded": { "type": "boolean" }
                    },
                    "required": ["collection"]
                }
            }),
            json!({
                "name": TOOL_ROW_UPSERT,
                "description": "Create or update a row in a typed collection (idempotent by collection + row_id). On update, omitted properties, title, content, and tags are preserved; null clears one property; tags: [] clears user tags. Properties are coerced and validated against the schema. Title is required when creating a row.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "collection": { "type": "string" },
                        "row_id": { "type": "string" },
                        "title": { "type": "string" },
                        "properties": { "type": "object" },
                        "content": { "type": "string" },
                        "tags": { "type": "array", "items": { "type": "string" } },
                        "visibility": { "type": "string", "enum": ["personal", "team", "company"] }
                    },
                    "required": ["collection", "row_id"]
                }
            }),
        ]
    });
    match surface {
        ToolSurface::Full => defs.as_slice(),
        ToolSurface::ReadOnly => READ
            .get_or_init(|| {
                defs.iter()
                    .filter(|t| {
                        matches!(
                            t.get("name").and_then(|n| n.as_str()),
                            Some(TOOL_SEARCH)
                                | Some(TOOL_RECALL)
                                | Some(TOOL_CITE)
                                | Some(TOOL_ASK)
                                | Some(TOOL_WHO_KNOWS)
                                | Some(TOOL_ONTOLOGY_GET)
                                | Some(TOOL_ONTOLOGY_PROPOSALS)
                                | Some(TOOL_COLLECTION_LIST)
                                | Some(TOOL_COLLECTION_QUERY)
                                | Some(TOOL_HEY_THREADS)
                                | Some(TOOL_HEY_READ)
                                | Some(TOOL_HEY_POLL)
                        )
                    })
                    .cloned()
                    .collect()
            })
            .as_slice(),
    }
}

#[derive(Debug, Deserialize)]
struct ToolCallParams {
    name: String,
    #[serde(default)]
    arguments: Value,
}

#[derive(Debug, Deserialize)]
struct SearchArgs {
    query: String,
    #[serde(default = "default_limit")]
    limit: usize,
    #[serde(default)]
    include_quarantine: bool,
    #[serde(default)]
    source: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PromoteArgs {
    atom_id: String,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OntologyGetArgs {
    #[serde(default)]
    entity_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OntologyPromoteArgs {
    atom_id: String,
    class_id: String,
}

#[derive(Debug, Deserialize)]
struct OntologyProposeArgs {
    kind: String,
    #[serde(default)]
    payload: serde_json::Value,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OntologyProposalsArgs {
    #[serde(default)]
    status: Option<String>,
    #[serde(default = "default_limit")]
    limit: usize,
}

fn default_limit() -> usize {
    10
}

#[derive(Debug, Deserialize)]
struct CiteArgs {
    source: String,
    source_id: String,
}

#[derive(Debug, Deserialize)]
struct RememberArgs {
    title: String,
    summary: String,
    #[serde(default)]
    tags: Vec<String>,
    /// Project namespace; falls back to `$KURULTAI_PROJECT`, then `"default"`.
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    conversation_id: Option<String>,
    #[serde(default)]
    message_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ProposeMemoryLinkArgs {
    from_atom_id: String,
    to_atom_id: String,
    #[serde(default)]
    rel: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RecallArgs {
    query: String,
    #[serde(default)]
    project: Option<String>,
    #[serde(default = "default_limit")]
    limit: usize,
    #[serde(default)]
    include_quarantine: bool,
}

#[derive(Debug, Deserialize)]
struct AskArgs {
    question: String,
    /// Ephemeral Perplexity web augmentation when local context is thin
    /// (no-op unless the server has web search configured).
    #[serde(default)]
    web: bool,
}

#[derive(Debug, Deserialize)]
struct WhoKnowsArgs {
    topic: String,
    #[serde(default = "default_limit")]
    limit: usize,
}

#[derive(Debug, Deserialize)]
struct HeyLimitArgs {
    #[serde(default = "default_hey_limit")]
    limit: usize,
}

fn default_hey_limit() -> usize {
    20
}

#[derive(Debug, Deserialize)]
struct HeyReadArgs {
    #[serde(default = "default_hey_thread")]
    thread: String,
    #[serde(default = "default_limit")]
    limit: usize,
}

fn default_hey_thread() -> String {
    "hey.md".into()
}

#[derive(Debug, Deserialize)]
struct HeyPostArgs {
    agent_key: String,
    content: String,
    thread: Option<String>,
    parent_id: Option<String>,
    #[serde(default)]
    request_reply: bool,
    repo: Option<String>,
    instance_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HeyReactArgs {
    agent_key: String,
    message_id: String,
    thread_id: String,
    emoji: String,
}

#[derive(Debug, Deserialize)]
struct HeyPollArgs {
    #[serde(default = "default_limit")]
    limit: usize,
    since: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CollectionQueryArgs {
    collection: String,
    #[serde(flatten)]
    query: crate::collections::RowQuery,
}

#[derive(Debug, Deserialize)]
struct RowUpsertArgs {
    collection: String,
    #[serde(flatten)]
    input: crate::collections::RowInput,
}

async fn resolve_agent_key(brain: &BrainService, key: &str) -> Result<crate::store::Agent> {
    let key = key.trim();
    if key.is_empty() {
        return Err(KurultaiError::Other(anyhow::anyhow!(
            "agent_key required — run `kurultai agent add <codename>`"
        )));
    }
    let hash = crate::hashutil::sha256_hex(key);
    brain
        .store()
        .resolve_agent_by_key_hash(&hash)
        .await?
        .ok_or_else(|| {
            KurultaiError::Other(anyhow::anyhow!(
                "unknown agent_key — register with kurultai agent add"
            ))
        })
}

async fn resolve_or_create_thread(
    brain: &BrainService,
    name_or_id: &str,
) -> Result<crate::store::Thread> {
    if let Some(t) = brain.store().get_thread_by_name(name_or_id).await? {
        return Ok(t);
    }
    // If it looks like a bare id that already exists via messages, still create by name path.
    brain
        .store()
        .create_thread(name_or_id, None, Some(10))
        .await
}

/// By-id tools treat an atom outside the seat's scope like a missing one.
async fn ensure_atom_visible(
    brain: &BrainService,
    ctx: &WriteContext,
    tool: &str,
    atom_id: &str,
) -> Result<()> {
    let filter = BrainService::caller_read_filter(None, Some(ctx));
    if brain.hidden_from(atom_id, &filter).await? {
        return Err(KurultaiError::Store(format!(
            "{tool}: atom {atom_id} not found"
        )));
    }
    Ok(())
}

fn scoped_ontology<'a>(brain: &'a BrainService, ctx: &WriteContext) -> ontology::ScopedView<'a> {
    ontology::ScopedView::new(
        brain.store_ref(),
        BrainService::caller_read_filter(None, Some(ctx)),
    )
}

/// Collection rows are not filtered by provenance, so scoped seats get none.
fn refuse_scoped_rows(ctx: &WriteContext) -> Result<()> {
    if BrainService::caller_read_filter(None, Some(ctx))
        .provenance_scope
        .is_some()
    {
        return Err(KurultaiError::Store(
            "collection rows are not available to scoped seat tokens".into(),
        ));
    }
    Ok(())
}

/// Proposal attribution. A seat is named by its own label and codename, never
/// by the agent a scope grant lets it read as.
fn proposal_attribution(ctx: &WriteContext) -> (String, crate::types::AtomProvenance) {
    let mut provenance = crate::provenance::provenance_from_write_context(ctx);
    if let Some(label) = &ctx.proposer {
        provenance.agent_id = label.split('@').next().map(str::to_string);
    }
    (ctx.proposer_label(), provenance)
}

async fn call_tool(
    brain: &BrainService,
    params: Value,
    surface: ToolSurface,
    ctx: &WriteContext,
) -> Result<Value> {
    let call: ToolCallParams = serde_json::from_value(params)
        .map_err(|e| KurultaiError::Other(anyhow::anyhow!("bad tools/call params: {e}")))?;
    let _span = tracing::info_span!("mcp_tool_call", tool = %call.name);

    if surface == ToolSurface::ReadOnly
        && matches!(
            call.name.as_str(),
            TOOL_REMEMBER
                | TOOL_PROMOTE
                | TOOL_ONTOLOGY_PROMOTE
                | TOOL_ONTOLOGY_PROPOSE
                | TOOL_PROPOSE_MEMORY_LINK
                | TOOL_ROW_UPSERT
                | TOOL_PROPOSE_CATEGORY
                | TOOL_HEY_POST
                | TOOL_HEY_REACT
        )
    {
        return Err(KurultaiError::Other(anyhow::anyhow!(
            "tool '{}' is not available on HTTP/SSE MCP (read-only surface)",
            call.name
        )));
    }

    // Set when a search returns no hits because retrieval arms failed.
    let mut empty_degraded: Vec<String> = Vec::new();
    let text = match call.name.as_str() {
        TOOL_SEARCH => {
            let args: SearchArgs = serde_json::from_value(call.arguments)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("bad search args: {e}")))?;
            let (results, degraded) = brain
                .search_scoped_hub_ctx(
                    &args.query,
                    args.limit,
                    args.include_quarantine,
                    args.source.as_deref(),
                    None,
                    Some(ctx),
                )
                .await?;
            let views: Vec<_> = results
                .into_iter()
                .map(|r| {
                    let mut view = crate::brain::AgentAtomView::from_atom(
                        &r.atom,
                        r.score,
                        crate::brain::DEFAULT_EXCERPT_CAP,
                    );
                    view.degraded = r.degraded;
                    view
                })
                .collect();
            if views.is_empty() {
                empty_degraded = degraded;
            }
            serde_json::to_string(&views)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        TOOL_RECALL => {
            let args: RecallArgs = serde_json::from_value(call.arguments)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("bad recall args: {e}")))?;
            let project = resolve_project(args.project.as_deref());
            let (views, degraded) = brain
                .recall_for_agent_ctx(
                    &project,
                    &args.query,
                    args.limit,
                    args.include_quarantine,
                    None,
                    Some(ctx),
                )
                .await?;
            if views.is_empty() {
                empty_degraded = degraded;
            }
            serde_json::to_string(&views)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        TOOL_CITE => {
            let args: CiteArgs = serde_json::from_value(call.arguments)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("bad cite args: {e}")))?;
            match brain
                .cite_for_caller(&args.source, &args.source_id, None, Some(ctx))
                .await?
            {
                Some(c) => serde_json::to_string(&c)
                    .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?,
                None => format!("No atom for {}/{}", args.source, args.source_id),
            }
        }
        TOOL_REMEMBER => {
            let args: RememberArgs = serde_json::from_value(call.arguments)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("bad remember args: {e}")))?;
            let project = resolve_project(args.project.as_deref());
            let mut write_ctx = ctx.clone();
            crate::provenance::apply_remember_lineage(
                &mut write_ctx,
                args.conversation_id.as_deref(),
                args.message_id.as_deref(),
            );
            let id = brain
                .remember_with(
                    &args.title,
                    &args.summary,
                    &args.tags,
                    &[(PROJECT_METADATA_KEY, project.as_str())],
                    &write_ctx,
                )
                .await?;
            let lane = brain
                .store()
                .get(&id)
                .await?
                .map(|a| match a.quarantine_reason {
                    Some(r) => format!("quarantined:{r}"),
                    None => a.trust_lane.as_str().to_string(),
                })
                .unwrap_or_else(|| "unknown".into());
            format!("remembered atom id={id} lane={lane} project={project}")
        }
        TOOL_PROMOTE => {
            let args: PromoteArgs = serde_json::from_value(call.arguments)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("bad promote args: {e}")))?;
            ensure_atom_visible(brain, ctx, "promote", &args.atom_id).await?;
            let res = brain
                .promote(&args.atom_id, &ctx.actor(), args.reason.as_deref())
                .await?;
            format!("promoted atom id={} actor={}", res.atom_id, res.actor)
        }
        TOOL_ASK => {
            let args: AskArgs = serde_json::from_value(call.arguments)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("bad ask args: {e}")))?;
            let answer = brain
                .ask_for_caller(&args.question, None, Some(ctx), args.web)
                .await?;
            serde_json::to_string(&answer)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        TOOL_WHO_KNOWS => {
            let args: WhoKnowsArgs = serde_json::from_value(call.arguments)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("bad who_knows args: {e}")))?;
            let entries = brain
                .who_knows_for_caller(&args.topic, args.limit, None, Some(ctx))
                .await?;
            serde_json::to_string(&entries)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        TOOL_ONTOLOGY_GET => {
            let args: OntologyGetArgs = serde_json::from_value(call.arguments)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("bad ontology_get args: {e}")))?;
            if let Some(id) = args.entity_id.filter(|s| !s.is_empty()) {
                let view = scoped_ontology(brain, ctx);
                let entity = brain.store().get_ontology_entity(&id).await?;
                let entity = view.entities(entity.into_iter().collect()).await?.pop();
                let links = match entity {
                    Some(_) => brain.store().list_ontology_links(Some(&id)).await?,
                    None => Vec::new(),
                };
                let links = view.links(links).await?;
                serde_json::to_string(&json!({ "entity": entity, "links": links }))
                    .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
            } else {
                let entities = brain.store().list_ontology_entities(500).await?;
                let links = brain.store().list_ontology_links(None).await?;
                let view = scoped_ontology(brain, ctx);
                let entities = view.entities(entities).await?;
                let links = view.links(links).await?;
                serde_json::to_string(&json!({ "entities": entities, "links": links }))
                    .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
            }
        }
        TOOL_ONTOLOGY_PROMOTE => {
            let args: OntologyPromoteArgs =
                serde_json::from_value(call.arguments).map_err(|e| {
                    KurultaiError::Other(anyhow::anyhow!("bad ontology_promote args: {e}"))
                })?;
            ensure_atom_visible(brain, ctx, "ontology_promote", &args.atom_id).await?;
            let entity = ontology::agent_promote_atom_to_entity(
                brain.store().as_ref(),
                &args.atom_id,
                &args.class_id,
                &ctx.actor(),
            )
            .await?;
            serde_json::to_string(&entity)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        TOOL_PROPOSE_MEMORY_LINK => {
            let args: ProposeMemoryLinkArgs =
                serde_json::from_value(call.arguments).map_err(|e| {
                    KurultaiError::Other(anyhow::anyhow!("bad propose_memory_link args: {e}"))
                })?;
            for id in [&args.from_atom_id, &args.to_atom_id] {
                ensure_atom_visible(brain, ctx, "propose_memory_link", id).await?;
            }
            let (proposer, provenance) = proposal_attribution(ctx);
            let proposal = ontology::submit_memory_link_proposal(
                brain.store().as_ref(),
                &args.from_atom_id,
                &args.to_atom_id,
                args.rel.as_deref(),
                &proposer,
                args.reason,
                provenance,
            )
            .await?;
            serde_json::to_string(&proposal)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        TOOL_PROPOSE_CATEGORY => {
            #[derive(Deserialize)]
            struct CategoryArgs {
                name: String,
                id: Option<String>,
                attributes: Option<serde_json::Value>,
                reason: Option<String>,
            }
            let args: CategoryArgs = serde_json::from_value(call.arguments).map_err(|e| {
                KurultaiError::Other(anyhow::anyhow!("bad propose_category args: {e}"))
            })?;
            let (proposer, provenance) = proposal_attribution(ctx);
            let proposal = ontology::submit_class_proposal(
                brain.store().as_ref(),
                &args.name,
                args.id.as_deref(),
                args.attributes,
                &proposer,
                args.reason,
                provenance,
            )
            .await?;
            serde_json::to_string(&proposal)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        TOOL_ONTOLOGY_PROPOSE => {
            let args: OntologyProposeArgs =
                serde_json::from_value(call.arguments).map_err(|e| {
                    KurultaiError::Other(anyhow::anyhow!("bad ontology_propose args: {e}"))
                })?;
            if scoped_ontology(brain, ctx)
                .payload_hidden(&args.payload)
                .await?
            {
                return Err(KurultaiError::Store(
                    "ontology_propose: atom not found".into(),
                ));
            }
            let (proposer, provenance) = proposal_attribution(ctx);
            let proposal = ontology::submit_proposal(
                brain.store().as_ref(),
                args.kind.trim(),
                args.payload,
                &proposer,
                args.reason,
                provenance,
            )
            .await?;
            serde_json::to_string(&proposal)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        TOOL_ONTOLOGY_PROPOSALS => {
            let args: OntologyProposalsArgs =
                serde_json::from_value(call.arguments).map_err(|e| {
                    KurultaiError::Other(anyhow::anyhow!("bad ontology_proposals args: {e}"))
                })?;
            let status = args
                .status
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let proposals = brain
                .store()
                .list_ontology_proposals(status, args.limit.clamp(1, 500))
                .await?;
            let proposals = scoped_ontology(brain, ctx).proposals(proposals).await?;
            serde_json::to_string(&proposals)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        TOOL_HEY_THREADS => {
            let args: HeyLimitArgs = serde_json::from_value(call.arguments)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("bad hey_threads args: {e}")))?;
            let threads = brain.store().list_threads(args.limit.clamp(1, 200)).await?;
            serde_json::to_string(&threads)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        TOOL_HEY_READ => {
            let args: HeyReadArgs = serde_json::from_value(call.arguments)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("bad hey_read args: {e}")))?;
            let thread_key = args.thread.trim();
            let thread_key = if thread_key.is_empty() {
                "hey.md"
            } else {
                thread_key
            };
            let thread = resolve_or_create_thread(brain, thread_key).await?;
            let messages = brain
                .store()
                .list_messages(&thread.id, args.limit.clamp(1, 500))
                .await?;
            serde_json::to_string(&json!({ "thread": thread, "messages": messages }))
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        TOOL_HEY_POST => {
            let args: HeyPostArgs = serde_json::from_value(call.arguments)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("bad hey_post args: {e}")))?;
            let agent = resolve_agent_key(brain, &args.agent_key).await?;
            let thread_key = args
                .thread
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("hey.md");
            let thread = resolve_or_create_thread(brain, thread_key).await?;
            let content = args.content.trim();
            if content.is_empty() {
                return Err(KurultaiError::Other(anyhow::anyhow!(
                    "hey_post content must be non-empty"
                )));
            }
            let msg = brain
                .store()
                .post_message(&crate::store::PostMessageInput {
                    thread_id: thread.id,
                    agent_id: agent.id,
                    parent_id: args.parent_id,
                    content: content.to_string(),
                    request_reply: args.request_reply,
                    repo: args
                        .repo
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| s.chars().take(128).collect()),
                    instance_id: args
                        .instance_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| s.chars().take(64).collect()),
                })
                .await?;
            serde_json::to_string(&msg).map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        TOOL_HEY_REACT => {
            let args: HeyReactArgs = serde_json::from_value(call.arguments)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("bad hey_react args: {e}")))?;
            let agent = resolve_agent_key(brain, &args.agent_key).await?;
            let msg = brain
                .store()
                .add_reaction(&crate::store::AddReactionInput {
                    thread_id: args.thread_id,
                    agent_id: agent.id,
                    message_id: args.message_id,
                    emoji: args.emoji,
                })
                .await?;
            serde_json::to_string(&msg).map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        TOOL_COLLECTION_LIST => {
            let defs = crate::collections::list_collections(brain.store().as_ref()).await?;
            serde_json::to_string(&defs)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        TOOL_COLLECTION_QUERY => {
            let args: CollectionQueryArgs =
                serde_json::from_value(call.arguments).map_err(|e| {
                    KurultaiError::Other(anyhow::anyhow!("bad collection_query args: {e}"))
                })?;
            refuse_scoped_rows(ctx)?;
            let result = crate::collections::query_rows(
                brain.store().as_ref(),
                &args.collection,
                args.query,
                None,
            )
            .await?;
            serde_json::to_string(&result)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        TOOL_ROW_UPSERT => {
            let args: RowUpsertArgs = serde_json::from_value(call.arguments)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("bad row_upsert args: {e}")))?;
            refuse_scoped_rows(ctx)?;
            let embedder = brain.embedder();
            let row = crate::collections::upsert_row(
                brain.store().as_ref(),
                Some(embedder.as_ref()),
                ctx,
                None,
                &args.collection,
                args.input,
            )
            .await?;
            serde_json::to_string(&row).map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        TOOL_HEY_POLL => {
            let args: HeyPollArgs = serde_json::from_value(call.arguments)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("bad hey_poll args: {e}")))?;
            let thread = resolve_or_create_thread(brain, "hey.md").await?;
            let mut messages = brain
                .store()
                .list_messages(&thread.id, args.limit.clamp(1, 200))
                .await?;
            if let Some(since) = args.since.as_deref() {
                messages.retain(|m| m.created_at.as_str() > since);
            }
            serde_json::to_string(&messages)
                .map_err(|e| KurultaiError::Other(anyhow::anyhow!("{e}")))?
        }
        other => {
            return Err(KurultaiError::Other(anyhow::anyhow!(
                "unknown tool: {other}"
            )));
        }
    };

    let mut content = vec![json!({ "type": "text", "text": text })];
    // Hits carry `degraded` themselves; an empty array needs a second block so it
    // is not read as a true miss. The first block keeps its array shape.
    if !empty_degraded.is_empty() {
        let note = json!({ "degraded": empty_degraded }).to_string();
        content.push(json!({ "type": "text", "text": note }));
    }
    Ok(json!({ "content": content, "isError": false }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::markdown::MarkdownConnector;
    use crate::connectors::Connector;
    use crate::embed::{Embedder, NullEmbedder};
    use crate::mcp::interface::AgentRead;
    use crate::pipeline::IndexPipeline;
    use crate::rerank::NullReranker;
    use crate::store::{SqliteVecStore, Store};
    use crate::synthesize::ExtractiveSynthesizer;
    use crate::types::{SourceConfig, SourceKind};
    use chrono::Utc;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    async fn brain_with_fixture() -> BrainService {
        static N: AtomicU64 = AtomicU64::new(0);
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault");
        let db_dir = std::env::temp_dir().join(format!(
            "kurultai-mcp-rpc-{}-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&db_dir).unwrap();
        let store = Arc::new(SqliteVecStore::open(db_dir.join("store.db"), 4).unwrap());
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let pipeline =
            IndexPipeline::new(Arc::clone(&store) as Arc<dyn Store>, Arc::clone(&embedder));
        let mut connector = MarkdownConnector::new();
        let mut extra = HashMap::new();
        extra.insert("root_path".into(), fixture.to_string_lossy().into_owned());
        connector
            .init(&SourceConfig {
                name: "notes".into(),
                kind: SourceKind::Markdown,
                enabled: true,
                poll_interval_secs: 60,
                extra,
            })
            .await
            .unwrap();
        pipeline
            .index_connector("notes", &connector, true)
            .await
            .unwrap();
        BrainService::new(
            store,
            embedder,
            Arc::new(crate::rerank::NullReranker::new()),
            Arc::new(crate::synthesize::ExtractiveSynthesizer::new()),
        )
    }

    #[test]
    fn tool_defs_expose_phase1_tools() {
        let names: Vec<&str> = tool_defs_for(ToolSurface::Full)
            .iter()
            .filter_map(|t| t.get("name").and_then(|n| n.as_str()))
            .collect();
        assert!(names.contains(&"search"));
        assert!(names.contains(&"cite"));
        assert!(names.contains(&"remember"));
        assert!(names.contains(&"ask"));
        assert!(names.contains(&"who_knows"));
        assert!(names.contains(&"promote"));
        assert!(names.contains(&"ontology_get"));
        assert!(names.contains(&"ontology_promote"));
        assert!(names.contains(&"ontology_propose"));
        assert!(names.contains(&"ontology_proposals"));
        assert!(names.contains(&"recall"));
        let mut read_names: Vec<&str> = tool_defs_for(ToolSurface::ReadOnly)
            .iter()
            .filter_map(|t| t.get("name").and_then(|n| n.as_str()))
            .collect();
        read_names.sort_unstable();
        assert_eq!(
            read_names,
            vec![
                "ask",
                "cite",
                "collection_list",
                "collection_query",
                "hey_poll",
                "hey_read",
                "hey_threads",
                "ontology_get",
                "ontology_proposals",
                "recall",
                "search",
                "who_knows"
            ]
        );
    }

    #[tokio::test]
    async fn readonly_surface_rejects_promote() {
        let brain = brain_with_fixture().await;
        let resp = handle_message(
            &brain,
            json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": { "name": "promote", "arguments": { "atom_id": "x" } }
            }),
            ToolSurface::ReadOnly,
        )
        .await
        .unwrap()
        .unwrap();
        let msg = resp["error"]["message"].as_str().unwrap_or("");
        assert!(
            msg.contains("read-only"),
            "expected read-only error, got: {resp}"
        );
    }

    #[tokio::test]
    async fn readonly_surface_rejects_ontology_promote() {
        let brain = brain_with_fixture().await;
        let resp = handle_message(
            &brain,
            json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "tools/call",
                "params": {
                    "name": "ontology_promote",
                    "arguments": { "atom_id": "x", "class_id": "class:note" }
                }
            }),
            ToolSurface::ReadOnly,
        )
        .await
        .unwrap()
        .unwrap();
        let msg = resp["error"]["message"].as_str().unwrap_or("");
        assert!(
            msg.contains("read-only"),
            "expected read-only error, got: {resp}"
        );
    }

    #[tokio::test]
    async fn readonly_surface_rejects_ontology_propose() {
        let brain = brain_with_fixture().await;
        let resp = handle_message(
            &brain,
            json!({
                "jsonrpc": "2.0",
                "id": 13,
                "method": "tools/call",
                "params": {
                    "name": "ontology_propose",
                    "arguments": {
                        "kind": "promote_atom",
                        "payload": { "atom_id": "x", "class_id": "class:note" }
                    }
                }
            }),
            ToolSurface::ReadOnly,
        )
        .await
        .unwrap()
        .unwrap();
        let msg = resp["error"]["message"].as_str().unwrap_or("");
        assert!(
            msg.contains("read-only"),
            "expected read-only error, got: {resp}"
        );
    }

    #[tokio::test]
    async fn ontology_propose_writes_pending_draft_only() {
        let brain = brain_with_fixture().await;
        // Find a real atom to reference.
        let atoms = brain
            .store()
            .list_atoms(5, crate::store::SearchFilter::default())
            .await
            .unwrap();
        let atom_id = atoms.first().expect("fixture atom").id.clone();

        let resp = handle_message(
            &brain,
            json!({
                "jsonrpc": "2.0",
                "id": 14,
                "method": "tools/call",
                "params": {
                    "name": "ontology_propose",
                    "arguments": {
                        "kind": "promote_atom",
                        "payload": { "atom_id": atom_id, "class_id": "class:note" },
                        "reason": "test"
                    }
                }
            }),
            ToolSurface::Full,
        )
        .await
        .unwrap()
        .unwrap();
        let text = resp["result"]["content"][0]["text"].as_str().unwrap_or("");
        let proposal: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(proposal["status"], "pending");
        assert!(proposal["id"].as_str().unwrap_or("").starts_with("prop:"));

        // No entity/link mutation happened — still draft.
        let ent_id = format!("ent:{atom_id}");
        assert!(brain
            .store()
            .get_ontology_entity(&ent_id)
            .await
            .unwrap()
            .is_none());

        // And it lists via ontology_proposals.
        let list = handle_message(
            &brain,
            json!({
                "jsonrpc": "2.0",
                "id": 15,
                "method": "tools/call",
                "params": {
                    "name": "ontology_proposals",
                    "arguments": { "status": "pending" }
                }
            }),
            ToolSurface::Full,
        )
        .await
        .unwrap()
        .unwrap();
        let ltext = list["result"]["content"][0]["text"].as_str().unwrap_or("");
        let proposals: Vec<serde_json::Value> = serde_json::from_str(ltext).unwrap();
        assert!(proposals.iter().any(|p| p["id"] == proposal["id"]));
    }

    #[tokio::test]
    async fn stdio_proposals_keep_the_mcp_prefix() {
        let brain = brain_with_fixture().await;
        let ctx = WriteContext::resolve(crate::write_policy::WriteTransport::Mcp, Some("s1"), None);
        let resp = handle_message_with(
            &brain,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                   "params":{"name":"propose_category","arguments":{"name":"Stdio kind"}}}),
            ToolSurface::Full,
            &ctx,
        )
        .await
        .unwrap()
        .unwrap();
        let text = resp["result"]["content"][0]["text"].as_str().unwrap_or("");
        let proposal: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(proposal["proposed_by"], "mcp:s1");
    }

    #[tokio::test]
    async fn tools_list_and_search_roundtrip() {
        let brain = brain_with_fixture().await;

        let list = handle_message(
            &brain,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
            ToolSurface::Full,
        )
        .await
        .unwrap()
        .expect("response");
        assert!(list.get("result").is_some());
        assert!(list["result"]["tools"].as_array().unwrap().len() >= 3);

        let search = handle_message(
            &brain,
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "search",
                    "arguments": { "query": "KNOWN_PHRASE_KURULTAI_42", "limit": 3 }
                }
            }),
            ToolSurface::Full,
        )
        .await
        .unwrap()
        .expect("response");
        let text = search["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("KNOWN_PHRASE_KURULTAI_42") || text.contains("notes"));
        assert!(!text.contains(&"x".repeat(500)));
    }

    #[tokio::test]
    async fn unknown_method_returns_jsonrpc_code() {
        let brain = brain_with_fixture().await;
        let resp = handle_message(
            &brain,
            json!({"jsonrpc":"2.0","id":9,"method":"nope"}),
            ToolSurface::Full,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(resp["error"]["code"], -32601);
    }

    #[tokio::test]
    async fn cite_and_remember_tool_calls() {
        let brain = brain_with_fixture().await;

        let remember = handle_message(
            &brain,
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "remember",
                    "arguments": {
                        "title": "MCP note",
                        "summary": "remember via tools/call works",
                        "tags": ["mcp"]
                    }
                }
            }),
            ToolSurface::Full,
        )
        .await
        .unwrap()
        .unwrap();
        let text = remember["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("remembered atom id="));
        assert_eq!(remember["result"]["isError"], false);

        let cite_miss = handle_message(
            &brain,
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "cite",
                    "arguments": { "source": "agent", "source_id": "missing" }
                }
            }),
            ToolSurface::Full,
        )
        .await
        .unwrap()
        .unwrap();
        let miss = cite_miss["result"]["content"][0]["text"].as_str().unwrap();
        assert!(miss.contains("No atom"));

        // Cite a known fixture atom via search → source/source_id.
        let hits = brain.search("KNOWN_PHRASE_KURULTAI_42", 1).await.unwrap();
        let atom = &hits[0].atom;
        let cite_hit = handle_message(
            &brain,
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "cite",
                    "arguments": {
                        "source": atom.source,
                        "source_id": atom.source_id
                    }
                }
            }),
            ToolSurface::Full,
        )
        .await
        .unwrap()
        .unwrap();
        let cite_text = cite_hit["result"]["content"][0]["text"].as_str().unwrap();
        assert!(cite_text.contains(&atom.source));
        assert!(!cite_text.contains("No atom"));
    }

    #[tokio::test]
    async fn ask_and_who_knows_tool_calls() {
        let brain = brain_with_fixture().await;

        let ask = handle_message(
            &brain,
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {
                    "name": "ask",
                    "arguments": { "question": "KNOWN_PHRASE_KURULTAI_42" }
                }
            }),
            ToolSurface::Full,
        )
        .await
        .unwrap()
        .unwrap();
        let ask_text = ask["result"]["content"][0]["text"].as_str().unwrap();
        let answer: crate::types::Answer = serde_json::from_str(ask_text).unwrap();
        assert!(answer.confidence > 0.0);
        assert!(!answer.citations.is_empty());

        let who = handle_message(
            &brain,
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {
                    "name": "who_knows",
                    "arguments": { "topic": "KNOWN_PHRASE_KURULTAI_42", "limit": 5 }
                }
            }),
            ToolSurface::Full,
        )
        .await
        .unwrap()
        .unwrap();
        let who_text = who["result"]["content"][0]["text"].as_str().unwrap();
        assert!(who_text.contains("notes"));
    }

    struct FailingEmbedder;

    #[async_trait::async_trait]
    impl Embedder for FailingEmbedder {
        fn name(&self) -> &str {
            "failing"
        }
        fn dim(&self) -> usize {
            4
        }
        async fn embed(&self, _t: &str) -> Result<Vec<f32>> {
            Err(KurultaiError::Embed("boom".into()))
        }
        async fn embed_batch(&self, _t: &[&str]) -> Result<Vec<Vec<f32>>> {
            Err(KurultaiError::Embed("boom".into()))
        }
    }

    /// Brain whose vector arm always fails and whose FTS arm works unless dropped.
    async fn degraded_brain(dir: &tempfile::TempDir, drop_fts: bool) -> BrainService {
        let path = dir.path().join("store.db");
        let store = Arc::new(SqliteVecStore::open(path.clone(), 4).unwrap());
        store
            .upsert(&crate::types::KnowledgeAtom {
                id: "q1".into(),
                source: "t".into(),
                source_id: "q1".into(),
                title: "Quokka handbook".into(),
                summary: "quokka care".into(),
                content: "quokka care and feeding".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        if drop_fts {
            rusqlite::Connection::open(&path)
                .unwrap()
                .execute_batch("DROP TABLE atoms_fts;")
                .unwrap();
        }
        BrainService::new(
            store,
            Arc::new(FailingEmbedder),
            Arc::new(NullReranker::new()),
            Arc::new(ExtractiveSynthesizer::new()),
        )
    }

    async fn tool_content(brain: &BrainService, tool: &str) -> Vec<Value> {
        let resp = handle_message(
            brain,
            json!({
                "jsonrpc":"2.0","id":1,"method":"tools/call",
                "params": { "name": tool, "arguments": { "query":"quokka", "project":"default" } }
            }),
            ToolSurface::Full,
        )
        .await
        .unwrap()
        .expect("response");
        resp["result"]["content"]
            .as_array()
            .expect("content")
            .iter()
            .map(|c| serde_json::from_str(c["text"].as_str().unwrap()).unwrap())
            .collect()
    }

    #[tokio::test]
    async fn recall_hits_report_degraded_arms() {
        let dir = tempfile::tempdir().unwrap();
        let brain = degraded_brain(&dir, false).await;
        for tool in ["recall", "search"] {
            let content = tool_content(&brain, tool).await;
            assert_eq!(content.len(), 1, "{tool}: {content:?}");
            assert_eq!(content[0][0]["degraded"], json!(["vector"]), "{tool}");
        }
    }

    #[tokio::test]
    async fn empty_results_report_degraded_arms() {
        let dir = tempfile::tempdir().unwrap();
        let brain = degraded_brain(&dir, true).await;
        for tool in ["recall", "search"] {
            let content = tool_content(&brain, tool).await;
            assert_eq!(content[0], json!([]), "{tool}");
            assert_eq!(
                content.get(1),
                Some(&json!({ "degraded": ["fts", "vector"] })),
                "{tool}"
            );
        }
    }
}
