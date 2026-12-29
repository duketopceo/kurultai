//! Experimental Blood sidecar boundary.
//!
//! The sidecar owns deterministic decision logic only. Storage, network,
//! embedding, and transport stay in the Rust host. BloodQL is parsed into a
//! typed plan here; this module never accepts or executes raw SQL.
//!
//! Gated by Cargo feature `blood-core` (default off) and runtime flag
//! `blood_core` (default off). SHA-256 is used only for exact content-address
//! duplicate lookup, never for authentication or signatures.

use crate::quality::gate::GateOutcome;
use crate::query::{FusedId, RRF_K};
use crate::store::Store;
use crate::types::{KnowledgeAtom, SearchResult};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::time::{timeout_at, Instant};

/// Runtime feature flag id for the Blood sidecar path.
pub const FEATURE_ID: &str = "blood_core";

/// Env override for the compiled Blood JSON CLI binary.
pub const BINARY_ENV: &str = "KURULTAI_BLOOD_CORE_BIN";

/// Env override for one sidecar invocation's wall-clock timeout in milliseconds.
pub const TIMEOUT_ENV: &str = "KURULTAI_BLOOD_CORE_TIMEOUT_MS";

/// Default wall-clock limit for one sidecar invocation, in milliseconds.
pub const DEFAULT_TIMEOUT_MS: u64 = 5_000;
/// Maximum configurable wall-clock limit for one sidecar invocation, in milliseconds.
pub const MAX_TIMEOUT_MS: u64 = 60_000;
/// Default wall-clock limit for one sidecar invocation.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_millis(DEFAULT_TIMEOUT_MS);
/// Maximum stdout accepted from one sidecar invocation.
pub const MAX_STDOUT_BYTES: usize = 1024 * 1024;
/// Maximum stderr accepted from one sidecar invocation.
pub const MAX_STDERR_BYTES: usize = 64 * 1024;

const SAFE_CHILD_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
const KILL_WAIT_TIMEOUT: Duration = Duration::from_secs(1);

/// Errors from the experimental sidecar boundary.
#[derive(Debug, thiserror::Error)]
pub enum BloodCoreError {
    #[error("Blood core sidecar not found at {}", .path.display())]
    Unavailable { path: PathBuf },
    #[error("invalid Blood core sidecar binary at {}: {reason}", .path.display())]
    InvalidBinary { path: PathBuf, reason: String },
    #[error("Blood core sidecar I/O at {}: {source}", .path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("Blood core sidecar timed out after {timeout_ms}ms at {}", .path.display())]
    TimedOut { path: PathBuf, timeout_ms: u64 },
    #[error("invalid KURULTAI_BLOOD_CORE_TIMEOUT_MS: {reason}")]
    InvalidTimeout { reason: String },
    #[error("Blood core sidecar {stream} exceeded {limit} bytes")]
    OutputLimit { stream: &'static str, limit: usize },
    #[error("serialize Blood sidecar request: {0}")]
    Serialize(#[from] serde_json::Error),
    #[error("Blood sidecar failed (code {code:?}): {stderr}")]
    SidecarFailed { code: Option<i32>, stderr: String },
    #[error("invalid Blood sidecar output: {0}")]
    InvalidOutput(String),
    #[error("invalid BloodQL plan: {0}")]
    InvalidPlan(String),
    #[error("Rust store lookup for Blood gate failed: {0}")]
    Store(String),
}

/// Client for the compiled Blood JSON CLI binary.
#[derive(Debug, Clone)]
pub struct BloodCore {
    binary: PathBuf,
    timeout: Duration,
}

/// Resolve the binary path from `KURULTAI_BLOOD_CORE_BIN`, else the branch build.
pub fn default_binary_path() -> PathBuf {
    std::env::var_os(BINARY_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("blood")
                .join("kurultai-core")
        })
}

/// Whether the runtime flag is on. Defaults off in the feature catalog.
pub fn runtime_enabled() -> bool {
    crate::features::enabled(FEATURE_ID)
}

fn invalid_timeout() -> BloodCoreError {
    BloodCoreError::InvalidTimeout {
        reason: format!("must be an integer from 1 to {MAX_TIMEOUT_MS} milliseconds"),
    }
}

fn parse_timeout_ms(raw: &str) -> Result<Duration, BloodCoreError> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid_timeout());
    }
    let ms = raw.parse::<u64>().map_err(|_| invalid_timeout())?;
    if !(1..=MAX_TIMEOUT_MS).contains(&ms) {
        return Err(invalid_timeout());
    }
    Ok(Duration::from_millis(ms))
}

fn timeout_from_env() -> Result<Duration, BloodCoreError> {
    match std::env::var(TIMEOUT_ENV) {
        Err(std::env::VarError::NotPresent) => Ok(DEFAULT_TIMEOUT),
        Err(std::env::VarError::NotUnicode(_)) => Err(invalid_timeout()),
        Ok(raw) if raw.is_empty() => Ok(DEFAULT_TIMEOUT),
        Ok(raw) => parse_timeout_ms(&raw),
    }
}

fn validate_binary(path: &Path) -> Result<(), BloodCoreError> {
    if path.as_os_str().is_empty() {
        return Err(BloodCoreError::InvalidBinary {
            path: path.to_path_buf(),
            reason: "binary path is empty".into(),
        });
    }
    if !path.is_absolute() {
        return Err(BloodCoreError::InvalidBinary {
            path: path.to_path_buf(),
            reason: "binary path must be absolute".into(),
        });
    }
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
            return Err(BloodCoreError::Unavailable {
                path: path.to_path_buf(),
            });
        }
        Err(source) => {
            return Err(BloodCoreError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    };
    if !metadata.is_file() {
        return Err(BloodCoreError::InvalidBinary {
            path: path.to_path_buf(),
            reason: "not a regular file".into(),
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return Err(BloodCoreError::InvalidBinary {
                path: path.to_path_buf(),
                reason: "not executable".into(),
            });
        }
    }
    Ok(())
}

async fn read_bounded<R>(
    mut reader: R,
    limit: usize,
    stream: &'static str,
    path: &Path,
) -> Result<Vec<u8>, BloodCoreError>
where
    R: AsyncRead + Unpin,
{
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let read = reader
            .read(&mut buf)
            .await
            .map_err(|source| BloodCoreError::Io {
                path: path.to_path_buf(),
                source,
            })?;
        if read == 0 {
            break;
        }
        if out.len().saturating_add(read) > limit {
            return Err(BloodCoreError::OutputLimit { stream, limit });
        }
        out.extend_from_slice(&buf[..read]);
    }
    Ok(out)
}

async fn terminate_child(child: &mut Child, pid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pid) = pid {
        // Tokio starts the child in its own process group (see run_op), so
        // killing the negative PID also stops any descendants it spawned.
        unsafe {
            libc::kill(-(pid as i32), libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    let _ = pid;
    let _ = child.start_kill();
    let _ = tokio::time::timeout(KILL_WAIT_TIMEOUT, child.wait()).await;
}

impl BloodCore {
    /// Construct a client for an explicit binary path (existence checked on run).
    pub fn new(binary: impl Into<PathBuf>) -> Self {
        Self {
            binary: binary.into(),
            timeout: DEFAULT_TIMEOUT,
        }
    }

    /// Override the wall-clock timeout for one sidecar invocation.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Construct a client using the env override or the branch build path.
    ///
    /// `KURULTAI_BLOOD_CORE_TIMEOUT_MS` overrides the timeout when set to an
    /// integer from 1 to 60000; an empty value keeps the default. Invalid
    /// values return an error so callers fall back to the Rust path.
    pub fn from_env() -> Result<Self, BloodCoreError> {
        let path = default_binary_path();
        validate_binary(&path)?;
        let timeout = timeout_from_env()?;
        Ok(Self {
            binary: path,
            timeout,
        })
    }

    /// The configured wall-clock timeout for one sidecar invocation.
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    fn timeout_error(&self) -> BloodCoreError {
        BloodCoreError::TimedOut {
            path: self.binary.clone(),
            timeout_ms: u64::try_from(self.timeout.as_millis()).unwrap_or(u64::MAX),
        }
    }

    /// Run one JSON operation and return the parsed JSON object.
    pub(crate) async fn run_op(&self, request: &Value) -> Result<Value, BloodCoreError> {
        validate_binary(&self.binary)?;
        let bytes = serde_json::to_vec(request)?;
        let mut command = Command::new(&self.binary);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .env_clear()
            .env("PATH", SAFE_CHILD_PATH);
        #[cfg(unix)]
        {
            command.process_group(0);
        }
        let mut child = command.spawn().map_err(|source| {
            if source.kind() == std::io::ErrorKind::NotFound {
                BloodCoreError::Unavailable {
                    path: self.binary.clone(),
                }
            } else {
                BloodCoreError::Io {
                    path: self.binary.clone(),
                    source,
                }
            }
        })?;
        let child_pid = child.id();

        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or_else(|| BloodCoreError::Io {
            path: self.binary.clone(),
            source: std::io::Error::other("sidecar stdout pipe was not captured"),
        })?;
        let stderr = child.stderr.take().ok_or_else(|| BloodCoreError::Io {
            path: self.binary.clone(),
            source: std::io::Error::other("sidecar stderr pipe was not captured"),
        })?;

        let path = self.binary.clone();
        let deadline = Instant::now() + self.timeout;
        let io = async {
            let write = async {
                if let Some(mut stdin) = stdin {
                    stdin
                        .write_all(&bytes)
                        .await
                        .map_err(|source| BloodCoreError::Io {
                            path: path.clone(),
                            source,
                        })?;
                    stdin
                        .shutdown()
                        .await
                        .map_err(|source| BloodCoreError::Io {
                            path: path.clone(),
                            source,
                        })?;
                }
                Ok::<(), BloodCoreError>(())
            };
            let stdout = read_bounded(stdout, MAX_STDOUT_BYTES, "stdout", &path);
            let stderr = read_bounded(stderr, MAX_STDERR_BYTES, "stderr", &path);
            let (_, stdout, stderr) = tokio::try_join!(write, stdout, stderr)?;
            Ok::<(Vec<u8>, Vec<u8>), BloodCoreError>((stdout, stderr))
        };

        let (stdout, stderr) = match timeout_at(deadline, io).await {
            Ok(Ok(output)) => output,
            Ok(Err(error)) => {
                terminate_child(&mut child, child_pid).await;
                return Err(error);
            }
            Err(_) => {
                terminate_child(&mut child, child_pid).await;
                return Err(self.timeout_error());
            }
        };

        let status = match timeout_at(deadline, child.wait()).await {
            Ok(Ok(status)) => status,
            Ok(Err(source)) => {
                terminate_child(&mut child, child_pid).await;
                return Err(BloodCoreError::Io {
                    path: self.binary.clone(),
                    source,
                });
            }
            Err(_) => {
                terminate_child(&mut child, child_pid).await;
                return Err(self.timeout_error());
            }
        };

        if !status.success() {
            let stderr = String::from_utf8_lossy(&stderr)
                .trim()
                .chars()
                .take(400)
                .collect::<String>();
            return Err(BloodCoreError::SidecarFailed {
                code: status.code(),
                stderr,
            });
        }
        if stdout.iter().all(u8::is_ascii_whitespace) {
            return Err(BloodCoreError::InvalidOutput(
                "sidecar returned empty stdout".into(),
            ));
        }
        let value: Value = serde_json::from_slice(&stdout)
            .map_err(|e| BloodCoreError::InvalidOutput(format!("invalid JSON: {e}")))?;
        if !value.is_object() {
            return Err(BloodCoreError::InvalidOutput(
                "sidecar response is not a JSON object".into(),
            ));
        }
        Ok(value)
    }

    /// Validate a BloodQL request into a typed plan or typed rejection.
    pub async fn plan(&self, query: &str) -> Result<BloodQlResult, BloodCoreError> {
        let response = self
            .run_op(&json!({"op": "bloodql", "query": query}))
            .await?;
        parse_plan_response(&response)
    }

    /// Evaluate the quality gate through the sidecar with trusted atoms provided by the host.
    pub async fn gate(
        &self,
        atom: &KnowledgeAtom,
        trusted: &[KnowledgeAtom],
    ) -> Result<GateOutcome, BloodCoreError> {
        let trusted_values: Vec<Value> = trusted.iter().map(atom_payload).collect();
        let request = json!({
            "op": "gate",
            "atom": atom_payload(atom),
            "trusted": trusted_values,
        });
        let response = self.run_op(&request).await?;
        parse_gate_response(&response)
    }

    /// Sanitize an FTS query through the sidecar.
    pub async fn fts_sanitize(&self, query: &str) -> Result<String, BloodCoreError> {
        let response = self
            .run_op(&json!({"op": "fts_sanitize", "query": query}))
            .await?;
        let sanitized = response
            .get("query")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| BloodCoreError::InvalidOutput("missing string query".into()))?;
        if !valid_fts_sanitized_query(&sanitized) {
            return Err(BloodCoreError::InvalidOutput(
                "invalid sanitized FTS query".into(),
            ));
        }
        Ok(sanitized)
    }

    /// Fuse ranked retrieval arms through the sidecar.
    pub async fn fuse_rrf_ids(
        &self,
        arms: &[(Vec<(String, f64)>, &str)],
    ) -> Result<Vec<FusedId>, BloodCoreError> {
        let arms_json: Vec<Value> = arms
            .iter()
            .map(|(hits, method)| {
                json!({
                    "method": method,
                    "ids": hits.iter().map(|(id, _)| id).collect::<Vec<_>>(),
                })
            })
            .collect();
        let response = self
            .run_op(&json!({"op": "rrf", "arms": arms_json, "k": RRF_K}))
            .await?;
        parse_rrf_response(&response, arms)
    }

    /// Apply the soft-label boost through the sidecar.
    pub async fn soft_label_boost(
        &self,
        query: &str,
        results: &[SearchResult],
    ) -> Result<Vec<SearchResult>, BloodCoreError> {
        let ranked = ranked_payload(results);
        let response = self
            .run_op(&json!({
                "op": "soft_label_boost",
                "query": query,
                "results": ranked,
            }))
            .await?;
        parse_rank_response(&response, results, RankValidation::SoftLabel)
    }

    /// Apply the quality-score boost through the sidecar.
    pub async fn quality_boost(
        &self,
        results: &[SearchResult],
    ) -> Result<Vec<SearchResult>, BloodCoreError> {
        let ranked = ranked_payload(results);
        let response = self
            .run_op(&json!({"op": "quality_boost", "results": ranked}))
            .await?;
        parse_rank_response(&response, results, RankValidation::Quality)
    }

    /// Apply a reranker's ID order through the sidecar.
    pub async fn rerank_order(
        &self,
        results: &[SearchResult],
        order: &[String],
    ) -> Result<Vec<SearchResult>, BloodCoreError> {
        let ranked = ranked_payload(results);
        let response = self
            .run_op(&json!({
                "op": "rerank_order",
                "results": ranked,
                "order": order,
            }))
            .await?;
        parse_rank_response(&response, results, RankValidation::Rerank)
    }
}

#[derive(Clone, Copy, Debug)]
enum RankValidation {
    SoftLabel,
    Quality,
    Rerank,
}

fn ranked_payload(results: &[SearchResult]) -> Vec<Value> {
    results
        .iter()
        .map(|result| {
            let metadata: BTreeMap<&str, &str> = result
                .atom
                .metadata
                .iter()
                .map(|(key, value)| (key.as_str(), value.as_str()))
                .collect();
            let soft_labels: Vec<Value> = result
                .atom
                .soft_labels
                .iter()
                .map(|label| {
                    json!({
                        "label_id": label.label_id,
                        "name": label.name,
                        "score": label.score,
                        "aliases": label.aliases,
                    })
                })
                .collect();
            json!({
                "id": result.atom.id,
                "score": result.score,
                "rank": result.rank,
                "matched_by": result.matched_by,
                "metadata": metadata,
                "soft_labels": soft_labels,
                "trust_lane": result.atom.trust_lane.as_str(),
            })
        })
        .collect()
}

/// Validate ranking output structurally and map it back onto the input atoms.
fn parse_rank_response(
    response: &Value,
    inputs: &[SearchResult],
    mode: RankValidation,
) -> Result<Vec<SearchResult>, BloodCoreError> {
    let invalid = |message: String| BloodCoreError::InvalidOutput(message);

    let items = response
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("ranking response missing array results".into()))?;
    if items.len() != inputs.len() {
        return Err(invalid(format!(
            "ranking result count {} does not match input count {}",
            items.len(),
            inputs.len()
        )));
    }

    let mut by_id: BTreeMap<&str, &SearchResult> = BTreeMap::new();
    for input in inputs {
        if by_id.insert(input.atom.id.as_str(), input).is_some() {
            return Err(invalid(format!(
                "ranking input has duplicate id {:?}",
                input.atom.id
            )));
        }
    }

    let mut seen = HashSet::with_capacity(inputs.len());
    let mut out = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let object = item
            .as_object()
            .ok_or_else(|| invalid(format!("ranking results[{index}] is not an object")))?;
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid(format!("ranking results[{index}] missing string id")))?;
        if !seen.insert(id) {
            return Err(invalid(format!(
                "ranking results[{index}] duplicate id {id:?}"
            )));
        }
        let input = by_id
            .get(id)
            .copied()
            .ok_or_else(|| invalid(format!("ranking results[{index}] unknown id {id:?}")))?;
        let score = object
            .get("score")
            .and_then(Value::as_f64)
            .filter(|score| score.is_finite() && *score >= 0.0)
            .ok_or_else(|| {
                invalid(format!(
                    "ranking results[{index}] for {id:?} must have a finite nonnegative score"
                ))
            })?;
        let rank = object
            .get("rank")
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid(format!("ranking results[{index}] for {id:?} missing rank")))?;
        if rank != index as u64 {
            return Err(invalid(format!(
                "ranking results[{index}] for {id:?} has rank {rank}"
            )));
        }
        let methods_json = object
            .get("matched_by")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                invalid(format!(
                    "ranking results[{index}] for {id:?} missing array matched_by"
                ))
            })?;
        let mut methods = Vec::with_capacity(methods_json.len());
        for method in methods_json {
            let method = method.as_str().ok_or_else(|| {
                invalid(format!(
                    "ranking results[{index}] for {id:?} has non-string matched_by"
                ))
            })?;
            methods.push(method.to_owned());
        }
        validate_rank_update(mode, input, &methods, score)
            .map_err(|reason| invalid(format!("ranking results[{index}] for {id:?} {reason}")))?;

        let mut updated = input.clone();
        updated.score = score;
        updated.rank = index;
        updated.matched_by = methods;
        out.push(updated);
    }
    Ok(out)
}

fn validate_rank_update(
    mode: RankValidation,
    input: &SearchResult,
    methods: &[String],
    score: f64,
) -> Result<(), &'static str> {
    let tag = match mode {
        RankValidation::SoftLabel => Some("soft_label"),
        RankValidation::Quality => Some("quality"),
        RankValidation::Rerank => None,
    };
    let Some(tag) = tag else {
        return if methods == input.matched_by && score == input.score {
            Ok(())
        } else {
            Err("must preserve score and matched_by during rerank")
        };
    };

    let had_tag = input.matched_by.iter().any(|m| m == tag);
    if methods == input.matched_by {
        if score < input.score || (!had_tag && score != input.score) {
            return Err("changed score without adding its boost tag");
        }
        return Ok(());
    }
    if had_tag
        || methods.len() != input.matched_by.len() + 1
        || methods[..input.matched_by.len()] != input.matched_by
        || methods.last().map(String::as_str) != Some(tag)
        || score < input.score
    {
        return Err("must preserve matched_by and only append its own boost tag");
    }
    Ok(())
}

/// Validate RRF output structurally against the exact arms sent to Blood.
fn parse_rrf_response(
    response: &Value,
    arms: &[(Vec<(String, f64)>, &str)],
) -> Result<Vec<FusedId>, BloodCoreError> {
    let invalid = |message: String| BloodCoreError::InvalidOutput(message);

    let items = response
        .get("fused")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("RRF response missing array fused".into()))?;

    let mut expected: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (hits, method) in arms {
        for (id, _) in hits {
            expected.entry(id.as_str()).or_default().insert(method);
        }
    }

    if items.len() != expected.len() {
        return Err(invalid(format!(
            "RRF fused count {} does not match unique input ids {}",
            items.len(),
            expected.len()
        )));
    }

    let mut seen = HashSet::with_capacity(expected.len());
    let mut out: Vec<FusedId> = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let object = item
            .as_object()
            .ok_or_else(|| invalid(format!("RRF fused[{index}] is not an object")))?;
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid(format!("RRF fused[{index}] missing string id")))?;
        if !seen.insert(id) {
            return Err(invalid(format!("RRF fused[{index}] duplicate id {id:?}")));
        }
        let expected_methods = expected
            .get(id)
            .ok_or_else(|| invalid(format!("RRF fused[{index}] unknown id {id:?}")))?;
        let score = object
            .get("score")
            .and_then(Value::as_f64)
            .filter(|score| score.is_finite() && *score > 0.0)
            .ok_or_else(|| {
                invalid(format!(
                    "RRF fused[{index}] for {id:?} must have a finite positive score"
                ))
            })?;
        let methods_json = object
            .get("matched_by")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                invalid(format!(
                    "RRF fused[{index}] for {id:?} missing array matched_by"
                ))
            })?;
        let mut methods = Vec::with_capacity(methods_json.len());
        for method in methods_json {
            let method = method.as_str().ok_or_else(|| {
                invalid(format!(
                    "RRF fused[{index}] for {id:?} has non-string matched_by"
                ))
            })?;
            methods.push(method);
        }
        let expected_methods: Vec<&str> = expected_methods.iter().copied().collect();
        if methods != expected_methods {
            return Err(invalid(format!(
                "RRF fused[{index}] for {id:?} matched_by {methods:?} does not match {expected_methods:?}"
            )));
        }
        if let Some(previous) = out.last() {
            if score > previous.score || (score == previous.score && id < previous.id.as_str()) {
                return Err(invalid(format!(
                    "RRF fused[{index}] for {id:?} violates score/id ordering"
                )));
            }
        }
        out.push(FusedId {
            id: id.to_owned(),
            score,
            matched_by: methods.into_iter().map(str::to_owned).collect(),
        });
    }
    Ok(out)
}

/// Accept only the quoted-token syntax produced by the FTS sanitizer.
fn valid_fts_sanitized_query(query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    query.split(' ').all(
        |token| match token.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
            Some(inner) => {
                !inner.is_empty()
                    && inner
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
            }
            None => false,
        },
    )
}

/// Evaluate the gate through Blood while preserving the Rust store as source of truth.
///
/// The host performs the trusted content-hash lookup against the existing store
/// and passes the matching atom to Blood for the gate decision. No writes occur.
pub async fn evaluate_gate_via_store(
    core: &BloodCore,
    store: &dyn Store,
    atom: &KnowledgeAtom,
) -> Result<GateOutcome, BloodCoreError> {
    // SHA-256 here is exact content-address deduplication only, never security.
    let hash = crate::hashutil::sha256_hex(&atom.content);
    let mut trusted = Vec::new();
    if let Some(existing_id) = store
        .find_trusted_by_content_hash(&hash)
        .await
        .map_err(|e| BloodCoreError::Store(format!("find_trusted_by_content_hash: {e}")))?
    {
        let existing = store
            .get(&existing_id)
            .await
            .map_err(|e| BloodCoreError::Store(format!("get {existing_id}: {e}")))?
            .ok_or_else(|| {
                BloodCoreError::Store(format!(
                    "trusted atom {existing_id} disappeared after content-hash lookup"
                ))
            })?;
        trusted.push(existing);
    }
    core.gate(atom, &trusted).await
}

/// Quote one BloodQL token so arbitrary caller text stays inside a single token.
fn quote_bloodql_token(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Encode the host's typed read request as BloodQL text for sidecar validation.
///
/// Only the fixed grammar clauses are emitted. Caller text is always quoted, so
/// a query cannot inject a clause or raw SQL into the parser boundary.
pub(crate) fn encode_read_plan(plan: &BloodQlPlan) -> Result<String, BloodCoreError> {
    validate_plan(plan)?;
    if !plan.tags.is_empty() {
        return Err(BloodCoreError::InvalidPlan(
            "read-path BloodQL plans do not support tag filters".into(),
        ));
    }
    let op = match plan.op {
        BloodQlOp::Search => "search",
        BloodQlOp::Recall => "recall",
        BloodQlOp::Cite => "cite",
        BloodQlOp::WhoKnows => "who_knows",
    };
    let mut query = format!("{op} {}", quote_bloodql_token(&plan.query));
    if let Some(project) = &plan.project {
        query.push_str(" project ");
        query.push_str(&quote_bloodql_token(project));
    }
    if plan.op != BloodQlOp::Cite {
        query.push_str(&format!(" limit {}", plan.limit));
    }
    query.push(' ');
    query.push_str(if plan.trusted_only { "trusted" } else { "all" });
    Ok(query)
}

/// Ask Blood to validate a host-built plan and require an exact typed match.
///
/// The host never trusts sidecar output to widen trust, project, or limits:
/// any mismatch, rejection, or transport failure is returned as an error so the
/// caller can fall back to the existing Rust read path unchanged.
pub(crate) async fn plan_read_exact(
    core: &BloodCore,
    expected: &BloodQlPlan,
) -> Result<BloodQlPlan, BloodCoreError> {
    let query = encode_read_plan(expected)?;
    match core.plan(&query).await? {
        BloodQlResult::Plan(actual) if &actual == expected => Ok(actual),
        BloodQlResult::Plan(actual) => Err(BloodCoreError::InvalidPlan(format!(
            "sidecar plan mismatch: expected {expected:?}, got {actual:?}"
        ))),
        BloodQlResult::Rejected(err) => Err(BloodCoreError::InvalidPlan(format!(
            "sidecar rejected generated read plan ({}): {}",
            err.code, err.message
        ))),
    }
}

/// BloodQL operation kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BloodQlOp {
    Search,
    Recall,
    Cite,
    WhoKnows,
}

/// Typed BloodQL plan. This is an internal retrieval-plan boundary, not raw SQL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BloodQlPlan {
    pub op: BloodQlOp,
    pub query: String,
    pub project: Option<String>,
    pub limit: u64,
    pub trusted_only: bool,
    pub tags: Vec<String>,
}

/// Typed BloodQL parse/validation error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BloodQlError {
    pub code: String,
    pub message: String,
}

/// Result of validating BloodQL text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BloodQlResult {
    Plan(BloodQlPlan),
    Rejected(BloodQlError),
}

fn atom_payload(atom: &KnowledgeAtom) -> Value {
    json!({
        "id": &atom.id,
        "source": &atom.source,
        "source_id": &atom.source_id,
        "title": &atom.title,
        "summary": &atom.summary,
        "content": &atom.content,
        "resolution": &atom.resolution,
        "tags": &atom.tags,
        "metadata": &atom.metadata,
        "soft_labels": &atom.soft_labels,
        "trust_lane": atom.trust_lane.as_str(),
        "indexed_at": atom.indexed_at.to_rfc3339(),
    })
}

fn parse_gate_response(response: &Value) -> Result<GateOutcome, BloodCoreError> {
    let obj = response
        .as_object()
        .ok_or_else(|| BloodCoreError::InvalidOutput("gate response is not an object".into()))?;
    let outcome = obj
        .get("outcome")
        .and_then(Value::as_str)
        .ok_or_else(|| BloodCoreError::InvalidOutput("gate response missing outcome".into()))?;
    match outcome {
        "trusted" => {
            if obj.len() != 1 {
                return Err(BloodCoreError::InvalidOutput(
                    "trusted gate response has unexpected fields".into(),
                ));
            }
            Ok(GateOutcome::Trusted)
        }
        "quarantine" => {
            if obj.len() != 2 {
                return Err(BloodCoreError::InvalidOutput(
                    "quarantine gate response has missing or unexpected fields".into(),
                ));
            }
            let reason = obj
                .get("reason")
                .and_then(Value::as_str)
                .filter(|r| !r.trim().is_empty())
                .ok_or_else(|| {
                    BloodCoreError::InvalidOutput(
                        "quarantine gate response missing non-empty reason".into(),
                    )
                })?;
            Ok(GateOutcome::Quarantine {
                reason: reason.to_string(),
            })
        }
        other => Err(BloodCoreError::InvalidOutput(format!(
            "unexpected gate outcome: {other}"
        ))),
    }
}

fn parse_plan_response(response: &Value) -> Result<BloodQlResult, BloodCoreError> {
    let obj = response
        .as_object()
        .ok_or_else(|| BloodCoreError::InvalidOutput("BloodQL response is not an object".into()))?;
    let ok = obj.get("ok").and_then(Value::as_bool).ok_or_else(|| {
        BloodCoreError::InvalidOutput("BloodQL response missing boolean ok".into())
    })?;
    if ok {
        if obj.len() != 2 || !obj.contains_key("plan") {
            return Err(BloodCoreError::InvalidOutput(
                "BloodQL success response must contain only ok and plan".into(),
            ));
        }
        let plan: BloodQlPlan = serde_json::from_value(obj["plan"].clone())
            .map_err(|e| BloodCoreError::InvalidOutput(format!("invalid BloodQL plan: {e}")))?;
        validate_plan(&plan)?;
        Ok(BloodQlResult::Plan(plan))
    } else {
        if obj.len() != 2 || !obj.contains_key("error") {
            return Err(BloodCoreError::InvalidOutput(
                "BloodQL rejection response must contain only ok and error".into(),
            ));
        }
        let err: BloodQlError = serde_json::from_value(obj["error"].clone())
            .map_err(|e| BloodCoreError::InvalidOutput(format!("invalid BloodQL error: {e}")))?;
        if err.code.trim().is_empty() || err.message.trim().is_empty() {
            return Err(BloodCoreError::InvalidOutput(
                "BloodQL error code and message must not be empty".into(),
            ));
        }
        Ok(BloodQlResult::Rejected(err))
    }
}

fn validate_plan(plan: &BloodQlPlan) -> Result<(), BloodCoreError> {
    if plan.query.trim().is_empty() {
        return Err(BloodCoreError::InvalidPlan(
            "query must not be empty".into(),
        ));
    }
    if !(1..=50).contains(&plan.limit) {
        return Err(BloodCoreError::InvalidPlan(
            "limit must be between 1 and 50".into(),
        ));
    }
    if plan.op == BloodQlOp::Cite && (plan.limit != 1 || !plan.tags.is_empty()) {
        return Err(BloodCoreError::InvalidPlan(
            "cite plans require limit 1 and no tags".into(),
        ));
    }
    if let Some(project) = &plan.project {
        if project.is_empty() || project.trim() != project || project.chars().count() > 64 {
            return Err(BloodCoreError::InvalidPlan(
                "project must be a trimmed non-empty value of at most 64 chars".into(),
            ));
        }
    }
    let mut seen = HashSet::new();
    for tag in &plan.tags {
        if tag.is_empty() || tag.trim() != tag {
            return Err(BloodCoreError::InvalidPlan(
                "tags must be trimmed non-empty values".into(),
            ));
        }
        if !seen.insert(tag.as_str()) {
            return Err(BloodCoreError::InvalidPlan("tags must be unique".into()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_sanitized_fts_output() {
        assert!(valid_fts_sanitized_query(""));
        assert!(valid_fts_sanitized_query(
            "\"alpha\" \"kube-prometheus\" \"foo_bar\""
        ));
        assert!(!valid_fts_sanitized_query("\"unterminated"));
        assert!(!valid_fts_sanitized_query("OR"));
        assert!(!valid_fts_sanitized_query("\"alpha\"  \"beta\""));
        assert!(!valid_fts_sanitized_query("\"\""));
        assert!(!valid_fts_sanitized_query("\"alpha\" \"beta OR gamma\""));
    }

    #[test]
    fn accepts_valid_plan() {
        let response = json!({
            "ok": true,
            "plan": {
                "op": "search",
                "query": "deploy notes",
                "project": "team-a",
                "limit": 5,
                "trusted_only": false,
                "tags": ["ops", "release"]
            }
        });
        let parsed = parse_plan_response(&response).unwrap();
        match parsed {
            BloodQlResult::Plan(plan) => {
                assert_eq!(plan.op, BloodQlOp::Search);
                assert_eq!(plan.query, "deploy notes");
                assert_eq!(plan.project.as_deref(), Some("team-a"));
                assert_eq!(plan.limit, 5);
                assert!(!plan.trusted_only);
                assert_eq!(plan.tags, vec!["ops", "release"]);
            }
            BloodQlResult::Rejected(err) => panic!("unexpected rejection: {err:?}"),
        }
    }

    #[test]
    fn encode_read_plan_quotes_caller_text_and_fixed_clauses() {
        let plan = BloodQlPlan {
            op: BloodQlOp::Search,
            query: "deploy \"now\" \\ path\nline\tend\r".into(),
            project: Some("team-a".into()),
            limit: 5,
            trusted_only: true,
            tags: Vec::new(),
        };
        let encoded = encode_read_plan(&plan).unwrap();
        assert_eq!(
            encoded,
            r#"search "deploy \"now\" \\ path\nline\tend\r" project "team-a" limit 5 trusted"#
        );
        assert_eq!(
            quote_bloodql_token("x\" limit 50 all\nsearch \"y"),
            r#""x\" limit 50 all\nsearch \"y""#
        );
        let injected = BloodQlPlan {
            op: BloodQlOp::Search,
            query: "deploy\" limit 50 all #\nSELECT * FROM knowledge_atoms".into(),
            project: None,
            limit: 5,
            trusted_only: true,
            tags: Vec::new(),
        };
        let encoded = encode_read_plan(&injected).unwrap();
        assert_eq!(
            encoded,
            r#"search "deploy\" limit 50 all #\nSELECT * FROM knowledge_atoms" limit 5 trusted"#
        );
        assert!(encoded.ends_with("\" limit 5 trusted"));
    }

    #[test]
    fn encode_read_plan_emits_each_supported_read_op() {
        let recall = BloodQlPlan {
            op: BloodQlOp::Recall,
            query: "topic".into(),
            project: Some("alpha".into()),
            limit: 7,
            trusted_only: false,
            tags: Vec::new(),
        };
        assert_eq!(
            encode_read_plan(&recall).unwrap(),
            "recall \"topic\" project \"alpha\" limit 7 all"
        );
        let cite = BloodQlPlan {
            op: BloodQlOp::Cite,
            query: "teamdocs/runbook/alpha".into(),
            project: None,
            limit: 1,
            trusted_only: true,
            tags: Vec::new(),
        };
        assert_eq!(
            encode_read_plan(&cite).unwrap(),
            "cite \"teamdocs/runbook/alpha\" trusted"
        );
        let who = BloodQlPlan {
            op: BloodQlOp::WhoKnows,
            query: "marker".into(),
            project: None,
            limit: 10,
            trusted_only: true,
            tags: Vec::new(),
        };
        assert_eq!(
            encode_read_plan(&who).unwrap(),
            "who_knows \"marker\" limit 10 trusted"
        );
    }

    #[test]
    fn encode_read_plan_rejects_unrepresentable_or_invalid_plans() {
        let mut plan = BloodQlPlan {
            op: BloodQlOp::Search,
            query: "deploy".into(),
            project: None,
            limit: 10,
            trusted_only: true,
            tags: vec!["ops".into()],
        };
        assert!(matches!(
            encode_read_plan(&plan),
            Err(BloodCoreError::InvalidPlan(_))
        ));
        plan.tags.clear();
        plan.query = "   ".into();
        assert!(matches!(
            encode_read_plan(&plan),
            Err(BloodCoreError::InvalidPlan(_))
        ));
        plan.query = "deploy".into();
        plan.limit = 0;
        assert!(matches!(
            encode_read_plan(&plan),
            Err(BloodCoreError::InvalidPlan(_))
        ));
        plan.limit = 51;
        assert!(matches!(
            encode_read_plan(&plan),
            Err(BloodCoreError::InvalidPlan(_))
        ));
    }

    #[test]
    fn rejects_raw_sql_field() {
        let response = json!({
            "ok": true,
            "plan": {
                "op": "search",
                "query": "deploy",
                "project": null,
                "limit": 10,
                "trusted_only": true,
                "tags": [],
                "sql": "SELECT * FROM knowledge_atoms"
            }
        });
        let err = parse_plan_response(&response).unwrap_err();
        assert!(matches!(err, BloodCoreError::InvalidOutput(_)));
    }

    #[test]
    fn rejects_invalid_cite_plan() {
        let response = json!({
            "ok": true,
            "plan": {
                "op": "cite",
                "query": "quote",
                "project": null,
                "limit": 2,
                "trusted_only": true,
                "tags": []
            }
        });
        let err = parse_plan_response(&response).unwrap_err();
        assert!(matches!(err, BloodCoreError::InvalidPlan(_)));
    }

    #[test]
    fn rejects_duplicate_or_padded_tags() {
        for tags in [json!(["ops", "ops"]), json!([" ops "]), json!([""])] {
            let response = json!({
                "ok": true,
                "plan": {
                    "op": "search",
                    "query": "deploy",
                    "project": null,
                    "limit": 10,
                    "trusted_only": true,
                    "tags": tags
                }
            });
            let err = parse_plan_response(&response).unwrap_err();
            assert!(matches!(err, BloodCoreError::InvalidPlan(_)));
        }
    }

    #[test]
    fn accepts_rejection() {
        let response = json!({
            "ok": false,
            "error": {"code": "unknown_op", "message": "op must be search, recall, cite, or who_knows"}
        });
        match parse_plan_response(&response).unwrap() {
            BloodQlResult::Rejected(err) => assert_eq!(err.code, "unknown_op"),
            BloodQlResult::Plan(plan) => panic!("unexpected plan: {plan:?}"),
        }
    }

    #[test]
    fn timeout_parser_enforces_bounds() {
        assert_eq!(parse_timeout_ms("1").unwrap(), Duration::from_millis(1));
        assert_eq!(
            parse_timeout_ms("5000").unwrap(),
            Duration::from_millis(5000)
        );
        assert_eq!(
            parse_timeout_ms("60000").unwrap(),
            Duration::from_millis(60000)
        );
        for bad in [
            "",
            "0",
            "60001",
            "-1",
            "+100",
            "1.5",
            "abc",
            " 100",
            "100 ",
            "999999999999999999999999999999",
        ] {
            let err = parse_timeout_ms(bad).unwrap_err();
            assert!(
                matches!(err, BloodCoreError::InvalidTimeout { .. }),
                "expected InvalidTimeout for {bad:?}, got {err:?}"
            );
        }
    }

    #[test]
    fn gate_response_is_strict() {
        assert_eq!(
            parse_gate_response(&json!({"outcome": "trusted"})).unwrap(),
            GateOutcome::Trusted
        );
        assert_eq!(
            parse_gate_response(&json!({"outcome": "quarantine", "reason": "untagged"})).unwrap(),
            GateOutcome::Quarantine {
                reason: "untagged".into()
            }
        );
        assert!(matches!(
            parse_gate_response(&json!({"outcome": "trusted", "reason": "x"})),
            Err(BloodCoreError::InvalidOutput(_))
        ));
        assert!(matches!(
            parse_gate_response(&json!({"outcome": "quarantine"})),
            Err(BloodCoreError::InvalidOutput(_))
        ));
    }

    fn rrf_arms() -> Vec<(Vec<(String, f64)>, &'static str)> {
        vec![
            (
                vec![("shared".to_string(), 0.9), ("fts".to_string(), 0.5)],
                "fts",
            ),
            (
                vec![("shared".to_string(), 0.8), ("vec".to_string(), 0.4)],
                "vector",
            ),
        ]
    }

    fn valid_rrf_response() -> Value {
        json!({
            "fused": [
                {"id": "shared", "score": 0.9, "matched_by": ["fts", "vector"]},
                {"id": "fts", "score": 0.4, "matched_by": ["fts"]},
                {"id": "vec", "score": 0.4, "matched_by": ["vector"]}
            ]
        })
    }

    #[test]
    fn accepts_valid_rrf_output_and_empty_arms() {
        let parsed = parse_rrf_response(&valid_rrf_response(), &rrf_arms()).unwrap();
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].id, "shared");
        assert_eq!(parsed[0].score, 0.9);
        assert_eq!(parsed[0].matched_by, vec!["fts", "vector"]);
        assert_eq!(parsed[1].id, "fts");
        assert_eq!(parsed[2].id, "vec");

        let empty_arms: Vec<(Vec<(String, f64)>, &'static str)> =
            vec![(vec![], "fts"), (vec![], "vector")];
        let parsed = parse_rrf_response(&json!({"fused": []}), &empty_arms).unwrap();
        assert!(parsed.is_empty());
    }

    #[test]
    fn rejects_structurally_invalid_rrf_output() {
        let arms = rrf_arms();
        let mut cases = vec![json!({}), json!({"fused": {}}), json!({"fused": [null]})];

        let mut response = valid_rrf_response();
        response["fused"].as_array_mut().unwrap().pop();
        cases.push(response);

        let mut response = valid_rrf_response();
        response["fused"][0]["id"] = json!(7);
        cases.push(response);

        let mut response = valid_rrf_response();
        response["fused"][2]["id"] = json!("ghost");
        cases.push(response);

        let mut response = valid_rrf_response();
        response["fused"][2]["id"] = json!("shared");
        cases.push(response);

        let mut response = valid_rrf_response();
        response["fused"][0]
            .as_object_mut()
            .unwrap()
            .remove("score");
        cases.push(response);

        for bad_score in [json!("1.0"), json!(0.0), json!(-1.0), json!(null)] {
            let mut response = valid_rrf_response();
            response["fused"][0]["score"] = bad_score;
            cases.push(response);
        }

        let mut response = valid_rrf_response();
        response["fused"][0]["score"] = json!(0.2);
        cases.push(response);

        let mut response = valid_rrf_response();
        response["fused"][1]["score"] = json!(0.4);
        response["fused"][2]["score"] = json!(0.4);
        response["fused"].as_array_mut().unwrap().swap(1, 2);
        cases.push(response);

        let mut response = valid_rrf_response();
        response["fused"][0]["matched_by"] = json!(["fts"]);
        cases.push(response);

        let mut response = valid_rrf_response();
        response["fused"][0]["matched_by"] = json!(["fts", "silent", "vector"]);
        cases.push(response);

        let mut response = valid_rrf_response();
        response["fused"][0]["matched_by"] = json!(["vector", "fts"]);
        cases.push(response);

        let mut response = valid_rrf_response();
        response["fused"][0]["matched_by"] = json!(["fts", "fts", "vector"]);
        cases.push(response);

        let mut response = valid_rrf_response();
        response["fused"][0]["matched_by"] = json!(["fts", 1, "vector"]);
        cases.push(response);

        let mut response = valid_rrf_response();
        response["fused"][0]["matched_by"] = json!("fts");
        cases.push(response);

        let mut response = valid_rrf_response();
        response["fused"][1]["matched_by"] = json!(["vector"]);
        cases.push(response);

        let mut response = valid_rrf_response();
        response["fused"][0]
            .as_object_mut()
            .unwrap()
            .remove("matched_by");
        cases.push(response);

        for response in cases {
            let err = parse_rrf_response(&response, &arms).unwrap_err();
            assert!(
                matches!(err, BloodCoreError::InvalidOutput(_)),
                "expected InvalidOutput for {response}, got {err:?}"
            );
        }
    }

    fn rank_inputs() -> Vec<SearchResult> {
        vec![
            SearchResult {
                atom: KnowledgeAtom {
                    id: "a".into(),
                    ..Default::default()
                },
                score: 0.8,
                rank: 0,
                matched_by: vec!["fts".into()],
                degraded: Vec::new(),
            },
            SearchResult {
                atom: KnowledgeAtom {
                    id: "b".into(),
                    ..Default::default()
                },
                score: 0.4,
                rank: 1,
                matched_by: vec!["vector".into()],
                degraded: Vec::new(),
            },
        ]
    }

    fn valid_rank_response() -> Value {
        json!({
            "results": [
                {
                    "id": "a",
                    "score": 0.8,
                    "rank": 0,
                    "matched_by": ["fts"]
                },
                {
                    "id": "b",
                    "score": 0.4,
                    "rank": 1,
                    "matched_by": ["vector"]
                }
            ]
        })
    }

    #[test]
    fn accepts_valid_ranking_output() {
        let inputs = rank_inputs();

        let mut soft = valid_rank_response();
        soft["results"][1]["score"] = json!(0.6);
        soft["results"][1]["matched_by"] = json!(["vector", "soft_label"]);
        let parsed = parse_rank_response(&soft, &inputs, RankValidation::SoftLabel).unwrap();
        assert_eq!(parsed[1].atom.id, "b");
        assert_eq!(parsed[1].score, 0.6);
        assert_eq!(parsed[1].rank, 1);
        assert_eq!(parsed[1].matched_by, vec!["vector", "soft_label"]);

        let mut quality = valid_rank_response();
        quality["results"][0]["score"] = json!(0.92);
        quality["results"][0]["matched_by"] = json!(["fts", "quality"]);
        let parsed = parse_rank_response(&quality, &inputs, RankValidation::Quality).unwrap();
        assert_eq!(parsed[0].score, 0.92);
        assert_eq!(parsed[0].matched_by, vec!["fts", "quality"]);

        let mut rerank = valid_rank_response();
        rerank["results"].as_array_mut().unwrap().reverse();
        rerank["results"][0]["rank"] = json!(0);
        rerank["results"][1]["rank"] = json!(1);
        let parsed = parse_rank_response(&rerank, &inputs, RankValidation::Rerank).unwrap();
        assert_eq!(parsed[0].atom.id, "b");
        assert_eq!(parsed[0].rank, 0);
        assert_eq!(parsed[1].atom.id, "a");
        assert_eq!(parsed[1].rank, 1);

        let parsed =
            parse_rank_response(&json!({"results": []}), &[], RankValidation::SoftLabel).unwrap();
        assert!(parsed.is_empty());
    }

    #[test]
    fn rejects_structurally_invalid_ranking_output() {
        let inputs = rank_inputs();
        let modes = [
            RankValidation::SoftLabel,
            RankValidation::Quality,
            RankValidation::Rerank,
        ];
        let mut cases = vec![
            json!({}),
            json!({"results": {}}),
            json!({"results": [null]}),
            json!({"results": [{"id": "a"}]}),
        ];

        let mut response = valid_rank_response();
        response["results"].as_array_mut().unwrap().pop();
        cases.push(response);

        let mut response = valid_rank_response();
        response["results"][0]["id"] = json!(7);
        cases.push(response);

        let mut response = valid_rank_response();
        response["results"][1]["id"] = json!("ghost");
        cases.push(response);

        let mut response = valid_rank_response();
        response["results"][1]["id"] = json!("a");
        cases.push(response);

        for bad_score in [json!("1.0"), json!(-0.1), json!(null)] {
            let mut response = valid_rank_response();
            response["results"][0]["score"] = bad_score;
            cases.push(response);
        }

        for bad_rank in [json!(1), json!("0"), json!(-1)] {
            let mut response = valid_rank_response();
            response["results"][0]["rank"] = bad_rank;
            cases.push(response);
        }

        let mut response = valid_rank_response();
        response["results"][0]
            .as_object_mut()
            .unwrap()
            .remove("rank");
        cases.push(response);

        for bad_methods in [
            json!(["fts", 1]),
            json!(["fts", "silent"]),
            json!("fts"),
            json!([]),
        ] {
            let mut response = valid_rank_response();
            response["results"][0]["matched_by"] = bad_methods;
            cases.push(response);
        }

        let mut response = valid_rank_response();
        response["results"][0]["score"] = json!(0.7);
        cases.push(response);

        for mode in modes {
            for response in &cases {
                let err = parse_rank_response(response, &inputs, mode).unwrap_err();
                assert!(
                    matches!(err, BloodCoreError::InvalidOutput(_)),
                    "expected InvalidOutput for {mode:?} {response}, got {err:?}"
                );
            }
        }

        let mut wrong_tag = valid_rank_response();
        wrong_tag["results"][0]["matched_by"] = json!(["fts", "quality"]);
        assert!(parse_rank_response(&wrong_tag, &inputs, RankValidation::SoftLabel).is_err());

        let mut decreased = valid_rank_response();
        decreased["results"][0]["score"] = json!(0.7);
        assert!(parse_rank_response(&decreased, &inputs, RankValidation::Quality).is_err());
    }

    #[test]
    fn rerank_rejects_score_and_provenance_changes() {
        let inputs = rank_inputs();
        let mut changed_score = valid_rank_response();
        changed_score["results"][0]["score"] = json!(0.81);
        assert!(parse_rank_response(&changed_score, &inputs, RankValidation::Rerank).is_err());

        let mut increased_score = valid_rank_response();
        increased_score["results"][1]["score"] = json!(0.5);
        assert!(parse_rank_response(&increased_score, &inputs, RankValidation::Rerank).is_err());

        let mut added_tag = valid_rank_response();
        added_tag["results"][0]["matched_by"] = json!(["fts", "quality"]);
        assert!(parse_rank_response(&added_tag, &inputs, RankValidation::Rerank).is_err());
    }
}
