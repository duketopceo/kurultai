//! Read-only repo index over atoms with `source = "repos"`.
//!
//! `source_id` is `<owner>/<repo>/<path>`, with a `#cN` suffix on multi-chunk
//! files. Aggregation happens here over one light row per chunk, so path
//! matching is exact and never goes through SQL `LIKE` wildcards.
//!
//! - `GET /api/repos` — every repo with file, chunk and quarantine counts.
//! - `GET /api/repos/tree?repo=owner/name` — that repo's folders and files.
//! - `GET /api/repos/file?path=owner/name/dir/file` — chunks in chunk order.

use super::auth::MaybeHubPrincipal;
use super::{json_error, refuse_hub_key_unscoped, AppState};
use crate::store::SourceChunk;
use crate::types::TrustLane;
use crate::KurultaiError;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::Json;
use axum::routing::get;
use axum::Router;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

const REPO_SOURCE: &str = "repos";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/repos", get(list))
        .route("/api/repos/tree", get(tree))
        .route("/api/repos/file", get(file))
}

type ApiResult = Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)>;

/// A chunk's `source_id` split into its repo and file parts.
struct ChunkPath<'a> {
    owner: &'a str,
    name: &'a str,
    path: &'a str,
    chunk: u32,
}

impl<'a> ChunkPath<'a> {
    /// `None` for ids shallower than `<owner>/<repo>/<file>`.
    fn parse(source_id: &'a str) -> Option<Self> {
        let (whole, chunk) = source_id
            .rsplit_once("#c")
            .filter(|(_, n)| n.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|(whole, n)| Some((whole, n.parse().ok()?)))
            .unwrap_or((source_id, 0));
        let mut parts = whole.splitn(3, '/');
        let (owner, name, path) = (parts.next()?, parts.next()?, parts.next()?);
        if owner.is_empty() || name.is_empty() || path.is_empty() {
            return None;
        }
        Some(Self {
            owner,
            name,
            path,
            chunk,
        })
    }

    fn is_in(&self, repo: &str) -> bool {
        repo.split_once('/') == Some((self.owner, self.name))
    }
}

/// Counts shared by the repo, folder and file views.
#[derive(Debug, Default, Serialize)]
struct Totals {
    chunks: u64,
    bytes: u64,
    quarantined: u64,
    last_indexed: Option<String>,
    #[serde(skip)]
    newest: Option<DateTime<Utc>>,
}

impl Totals {
    fn add(&mut self, chunk: &SourceChunk) {
        self.chunks += 1;
        self.bytes += chunk.bytes;
        if chunk.trust_lane == TrustLane::Quarantine {
            self.quarantined += 1;
        }
        if self.newest.is_none_or(|t| chunk.indexed_at > t) {
            self.newest = Some(chunk.indexed_at);
            self.last_indexed = Some(chunk.indexed_at.to_rfc3339());
        }
    }
}

/// Bounds for every `source_id` under `<repo>/`; `0` is the byte after `/`.
fn tree_range(repo: &str) -> (String, String) {
    (format!("{repo}/"), format!("{repo}0"))
}

/// Bounds covering `path` and `path#cN`; `$` is the byte after `#`.
fn file_range(path: &str) -> (String, String) {
    (path.to_string(), format!("{path}$"))
}

async fn repo_chunks(
    state: &AppState,
    id_range: Option<(String, String)>,
    request_id: &str,
) -> Result<Vec<SourceChunk>, (StatusCode, Json<serde_json::Value>)> {
    state.status.touch_client_activity();
    state
        .brain
        .store()
        .source_chunks(
            REPO_SOURCE,
            id_range
                .as_ref()
                .map(|(start, end)| (start.as_str(), end.as_str())),
        )
        .await
        .map_err(|e| match e {
            KurultaiError::Unsupported(msg) => {
                json_error(StatusCode::NOT_IMPLEMENTED, msg, request_id)
            }
            other => {
                tracing::error!(error = %other, %request_id, "repo index read failed");
                json_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "repo index read failed",
                    request_id,
                )
            }
        })
}

async fn list(State(state): State<AppState>, principal: MaybeHubPrincipal) -> ApiResult {
    let request_id = Uuid::new_v4().to_string();
    refuse_hub_key_unscoped(&principal, "repo index", &request_id)?;
    let chunks = repo_chunks(&state, None, &request_id).await?;

    #[derive(Default)]
    struct Repo<'a> {
        files: std::collections::BTreeSet<&'a str>,
        totals: Totals,
    }
    let mut repos: BTreeMap<(&str, &str), Repo> = BTreeMap::new();
    let mut all = Totals::default();
    for chunk in &chunks {
        let Some(at) = ChunkPath::parse(&chunk.source_id) else {
            continue;
        };
        let repo = repos.entry((at.owner, at.name)).or_default();
        repo.files.insert(at.path);
        repo.totals.add(chunk);
        all.add(chunk);
    }
    let repos: Vec<_> = repos
        .into_iter()
        .map(|((owner, name), repo)| {
            serde_json::json!({
                "repo": format!("{owner}/{name}"),
                "owner": owner,
                "name": name,
                "files": repo.files.len(),
                "chunks": repo.totals.chunks,
                "quarantined": repo.totals.quarantined,
                "last_indexed": repo.totals.last_indexed,
            })
        })
        .collect();
    Ok(Json(serde_json::json!({
        "ok": true,
        "request_id": request_id,
        "repos": repos,
        "last_indexed": all.last_indexed,
    })))
}

#[derive(Deserialize)]
struct TreeQuery {
    #[serde(default)]
    repo: String,
}

async fn tree(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    Query(q): Query<TreeQuery>,
) -> ApiResult {
    let request_id = Uuid::new_v4().to_string();
    refuse_hub_key_unscoped(&principal, "repo index", &request_id)?;
    if q.repo.is_empty() {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "missing `repo` (owner/name)",
            &request_id,
        ));
    }
    let chunks = repo_chunks(&state, Some(tree_range(&q.repo)), &request_id).await?;
    let mut files: BTreeMap<&str, Totals> = BTreeMap::new();
    for chunk in &chunks {
        if let Some(at) = ChunkPath::parse(&chunk.source_id).filter(|at| at.is_in(&q.repo)) {
            files.entry(at.path).or_default().add(chunk);
        }
    }
    if files.is_empty() {
        return Err(json_error(
            StatusCode::NOT_FOUND,
            "repo not indexed",
            &request_id,
        ));
    }
    // Every ancestor folder, with the number of files anywhere beneath it.
    let mut folders: BTreeMap<&str, u64> = BTreeMap::new();
    for path in files.keys() {
        for (slash, _) in path.match_indices('/') {
            *folders.entry(&path[..slash]).or_default() += 1;
        }
    }
    let folders: Vec<_> = folders
        .into_iter()
        .map(|(path, files)| serde_json::json!({ "path": path, "files": files }))
        .collect();
    let files: Vec<_> = files
        .into_iter()
        .map(|(path, totals)| {
            serde_json::json!({
                "path": path,
                "chunks": totals.chunks,
                "bytes": totals.bytes,
                "quarantined": totals.quarantined,
                "last_indexed": totals.last_indexed,
            })
        })
        .collect();
    Ok(Json(serde_json::json!({
        "ok": true,
        "request_id": request_id,
        "repo": q.repo,
        "folders": folders,
        "files": files,
    })))
}

#[derive(Deserialize)]
struct FileQuery {
    #[serde(default)]
    path: String,
}

async fn file(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    Query(q): Query<FileQuery>,
) -> ApiResult {
    let request_id = Uuid::new_v4().to_string();
    refuse_hub_key_unscoped(&principal, "repo index", &request_id)?;
    if q.path.is_empty() {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "missing `path` (owner/name/file)",
            &request_id,
        ));
    }
    let chunks = repo_chunks(&state, Some(file_range(&q.path)), &request_id).await?;
    let mut parts = q.path.splitn(3, '/');
    let wanted = (parts.next(), parts.next(), parts.next());
    let (Some(owner), Some(name), Some(path)) = wanted else {
        return Err(json_error(
            StatusCode::NOT_FOUND,
            "file not indexed",
            &request_id,
        ));
    };
    let mut found: Vec<(u32, &SourceChunk)> = chunks
        .iter()
        .filter_map(|chunk| {
            let at = ChunkPath::parse(&chunk.source_id)?;
            let matches = (at.owner, at.name, at.path) == (owner, name, path);
            matches.then_some((at.chunk, chunk))
        })
        .collect();
    if found.is_empty() {
        return Err(json_error(
            StatusCode::NOT_FOUND,
            "file not indexed",
            &request_id,
        ));
    }
    found.sort_by(|a, b| (a.0, &a.1.id).cmp(&(b.0, &b.1.id)));
    let chunks: Vec<_> = found
        .iter()
        .map(|(number, chunk)| {
            serde_json::json!({
                "id": chunk.id,
                "source_id": chunk.source_id,
                "title": chunk.title,
                "chunk": number,
                "bytes": chunk.bytes,
                "trust_lane": chunk.trust_lane.as_str(),
                "indexed_at": chunk.indexed_at.to_rfc3339(),
            })
        })
        .collect();
    Ok(Json(serde_json::json!({
        "ok": true,
        "request_id": request_id,
        "repo": format!("{owner}/{name}"),
        "path": q.path,
        "chunks": chunks,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embed::NullEmbedder;
    use crate::http::auth::HubGate;
    use crate::mcp::brain::BrainService;
    use crate::metrics::MetricsRegistry;
    use crate::rerank::NullReranker;
    use crate::store::{SqliteVecStore, Store};
    use crate::synthesize::ExtractiveSynthesizer;
    use crate::types::{KnowledgeAtom, TrustLane};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use chrono::{Duration, TimeZone, Utc};
    use std::sync::Arc;
    use tower::ServiceExt;

    fn chunk(source: &str, source_id: &str, minutes: i64) -> KnowledgeAtom {
        let at = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap() + Duration::minutes(minutes);
        KnowledgeAtom {
            id: format!("{source}:{source_id}"),
            source: source.into(),
            source_id: source_id.into(),
            title: source_id.into(),
            content: "body".into(),
            source_updated_at: at,
            indexed_at: at,
            last_accessed_at: at,
            ..Default::default()
        }
    }

    async fn app(atoms: &[KnowledgeAtom]) -> (Router, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
        store.upsert_batch(atoms).await.unwrap();
        let brain = Arc::new(BrainService::new(
            store,
            Arc::new(NullEmbedder::new(4)),
            Arc::new(NullReranker::new()),
            Arc::new(ExtractiveSynthesizer::new()),
        ));
        let state = super::super::app_state(
            brain,
            Arc::new(crate::daemon::DaemonStatus::default()),
            MetricsRegistry::shared(),
            HubGate::default(),
        );
        (super::super::router(state), dir)
    }

    async fn get_json(app: &Router, uri: &str) -> (StatusCode, serde_json::Value) {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    fn field<'a>(body: &'a serde_json::Value, list: &str, key: &str) -> Vec<&'a str> {
        body[list]
            .as_array()
            .unwrap_or_else(|| panic!("no `{list}` in {body}"))
            .iter()
            .map(|v| v[key].as_str().unwrap())
            .collect()
    }

    #[tokio::test]
    async fn lists_repos_from_first_two_segments_with_counts() {
        let mut bad = chunk("repos", "Bartlett-Roofs/yam/dbt/b.sql", 9);
        bad.trust_lane = TrustLane::Quarantine;
        let (app, _dir) = app(&[
            chunk("repos", "Bartlett-Roofs/yam/dbt/a.sql#c0", 1),
            chunk("repos", "Bartlett-Roofs/yam/dbt/a.sql#c1", 2),
            bad,
            chunk("repos", "Bartlett-Roofs/middleman/x.rs", 3),
            chunk("repos", "duketopceo/.github/ci.yml", 4),
            chunk("repos", "duketopceo/a/b.rs", 5),
            chunk("repos", "stray.md", 30),
            chunk("repos", "owner/loose.md", 31),
            chunk("notes", "Other/repo/n.md", 32),
        ])
        .await;

        let (status, body) = get_json(&app, "/api/repos").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            field(&body, "repos", "repo"),
            [
                "Bartlett-Roofs/middleman",
                "Bartlett-Roofs/yam",
                "duketopceo/.github",
                "duketopceo/a"
            ]
        );
        let yam = &body["repos"][1];
        assert_eq!(yam["owner"], "Bartlett-Roofs");
        assert_eq!(yam["name"], "yam");
        assert_eq!(yam["files"], 2);
        assert_eq!(yam["chunks"], 3);
        assert_eq!(yam["quarantined"], 1);
        assert_eq!(yam["last_indexed"], "2026-12-01T00:09:00+00:00");
        assert_eq!(body["last_indexed"], "2026-12-01T00:09:00+00:00");
    }

    #[tokio::test]
    async fn empty_source_lists_no_repos() {
        let (app, _dir) = app(&[chunk("notes", "a/b/c.md", 1)]).await;
        let (status, body) = get_json(&app, "/api/repos").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["repos"], serde_json::json!([]));
        assert!(body["last_indexed"].is_null());
    }

    #[tokio::test]
    async fn tree_returns_every_file_and_folder_with_counts() {
        let mut atoms: Vec<_> = (0..600)
            .map(|i| chunk("repos", &format!("o/r/wide/f{i:03}.rs"), 1))
            .collect();
        atoms.push(chunk("repos", "o/r/wide/sub/deep.rs#c0", 2));
        atoms.push(chunk("repos", "o/r/wide/sub/deep.rs#c1", 2));
        atoms.push(chunk("repos", "o/r/README.md", 3));
        atoms.push(chunk("repos", "o/r2/other.md", 4));
        let (app, _dir) = app(&atoms).await;

        let (status, body) = get_json(&app, "/api/repos/tree?repo=o/r").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["repo"], "o/r");
        assert_eq!(body["files"].as_array().unwrap().len(), 602);
        assert_eq!(field(&body, "folders", "path"), ["wide", "wide/sub"]);
        assert_eq!(body["folders"][0]["files"], 601);
        assert_eq!(body["folders"][1]["files"], 1);
        assert_eq!(body["files"][0]["path"], "README.md");
        let deep = body["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == "wide/sub/deep.rs")
            .unwrap();
        assert_eq!(deep["chunks"], 2);
        assert_eq!(deep["bytes"], 8);
        assert_eq!(deep["quarantined"], 0);
    }

    #[tokio::test]
    async fn file_orders_chunks_numerically_and_matches_exactly() {
        let (app, _dir) = app(&[
            chunk("repos", "o/r/a_b.rs#c10", 1),
            chunk("repos", "o/r/a_b.rs#c2", 1),
            chunk("repos", "o/r/axb.rs", 1),
            chunk("repos", "o/r/a_b.rs.bak", 1),
            chunk("repos", "o/r/100%.md", 1),
            chunk("repos", "o/r/c#.md", 1),
            chunk("notes", "o/r/a_b.rs", 1),
        ])
        .await;

        let (status, body) = get_json(&app, "/api/repos/file?path=o/r/a_b.rs").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["repo"], "o/r");
        assert_eq!(
            field(&body, "chunks", "id"),
            ["repos:o/r/a_b.rs#c2", "repos:o/r/a_b.rs#c10"]
        );
        assert_eq!(body["chunks"][0]["chunk"], 2);

        let (_, body) = get_json(&app, "/api/repos/file?path=o/r/100%25.md").await;
        assert_eq!(field(&body, "chunks", "id"), ["repos:o/r/100%.md"]);
        let (_, body) = get_json(&app, "/api/repos/file?path=o/r/c%23.md").await;
        assert_eq!(field(&body, "chunks", "id"), ["repos:o/r/c#.md"]);
    }

    #[tokio::test]
    async fn source_id_range_drops_siblings_and_keeps_chunk_suffixes() {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap();
        store
            .upsert_batch(&[
                chunk("repos", "o/r/a.rs", 1),
                chunk("repos", "o/r/a.rs#c0", 1),
                chunk("repos", "o/r/a.rs#c11", 1),
                chunk("repos", "o/r/a.rs.bak", 1),
                chunk("repos", "o/r/a.rs/nested.rs", 1),
                chunk("repos", "o/r/a.rt", 1),
                chunk("repos", "o/r2/a.rs", 1),
                chunk("repos", "o/r.x/a.rs", 1),
                chunk("notes", "o/r/a.rs", 1),
            ])
            .await
            .unwrap();
        fn as_strs(range: &(String, String)) -> (&str, &str) {
            (&range.0, &range.1)
        }
        async fn ids(store: &SqliteVecStore, range: Option<(&str, &str)>) -> Vec<String> {
            let mut ids: Vec<_> = store
                .source_chunks("repos", range)
                .await
                .unwrap()
                .into_iter()
                .map(|c| c.source_id)
                .collect();
            ids.sort();
            ids
        }

        assert_eq!(
            ids(&store, Some(as_strs(&tree_range("o/r")))).await,
            [
                "o/r/a.rs",
                "o/r/a.rs#c0",
                "o/r/a.rs#c11",
                "o/r/a.rs.bak",
                "o/r/a.rs/nested.rs",
                "o/r/a.rt",
            ]
        );
        assert_eq!(
            ids(&store, Some(as_strs(&file_range("o/r/a.rs")))).await,
            ["o/r/a.rs", "o/r/a.rs#c0", "o/r/a.rs#c11"]
        );
        assert_eq!(ids(&store, None).await.len(), 8);
    }

    #[tokio::test]
    async fn missing_parameters_and_unknown_targets_are_errors() {
        let (app, _dir) = app(&[chunk("repos", "o/r/a.rs", 1)]).await;
        for (uri, want) in [
            ("/api/repos/tree", StatusCode::BAD_REQUEST),
            ("/api/repos/file?path=", StatusCode::BAD_REQUEST),
            ("/api/repos/tree?repo=o/nope", StatusCode::NOT_FOUND),
            ("/api/repos/file?path=o/r/nope.rs", StatusCode::NOT_FOUND),
            ("/api/repos/file?path=o/r", StatusCode::NOT_FOUND),
        ] {
            let (status, body) = get_json(&app, uri).await;
            assert_eq!(status, want, "{uri}");
            assert!(body["error"].is_string(), "{uri}: {body}");
        }
    }
}
