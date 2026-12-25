//! `GET /api/atoms/{id}` — one full atom for the UI.

use super::auth::{HubCallerContext, MaybeHubPrincipal};
use super::{json_error, AppState};
use crate::mcp::brain::BrainService;
use crate::types::{KnowledgeAtom, VisibilityScope};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use uuid::Uuid;

/// The hub store's search rule applied to one loaded atom: a team principal sees
/// `company` atoms and its own `team` atoms. No principal means no restriction.
fn visible_to_team(atom: &KnowledgeAtom, team_id: Option<&str>) -> bool {
    let Some(team) = team_id else { return true };
    match atom.visibility {
        VisibilityScope::Company => true,
        VisibilityScope::Team => atom.metadata.get("team_id").is_some_and(|t| t == team),
        VisibilityScope::Personal => false,
    }
}

/// The atom's own fields, minus the embedding, plus `memory_tier`. A read: it
/// does not refresh `last_accessed_at` (the UI calls `/api/touch` for focus).
pub(super) async fn get_atom(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("api_atom", request_id=%request_id);
    state.status.touch_client_activity();
    let internal = |e: String| {
        tracing::warn!(error = %e, request_id = %request_id, "atom read failed");
        json_error(StatusCode::INTERNAL_SERVER_ERROR, e, &request_id)
    };
    let atom = state
        .brain
        .store()
        .get(&id)
        .await
        .map_err(|e| internal(e.to_string()))?;
    let filter = BrainService::caller_read_filter(principal.team_id(), Some(&caller_ctx));
    let visible =
        atom.filter(|a| visible_to_team(a, principal.team_id()) && filter.atom_visible(a));
    let Some(mut atom) = visible else {
        return Err(json_error(
            StatusCode::NOT_FOUND,
            "atom not found",
            &request_id,
        ));
    };
    atom.embedding = None;
    let tier = state.brain.memory_tier(&atom);
    let mut body = serde_json::to_value(&atom).map_err(|e| internal(e.to_string()))?;
    if let Some(fields) = body.as_object_mut() {
        fields.remove("embedding");
        fields.insert("memory_tier".into(), serde_json::json!(tier));
    }
    Ok(Json(body))
}

#[cfg(test)]
mod tests {
    use crate::daemon::DaemonStatus;
    use crate::embed::{Embedder, NullEmbedder};
    use crate::http::{app_state, router, HubGate};
    use crate::mcp::brain::BrainService;
    use crate::metrics::MetricsRegistry;
    use crate::rerank::NullReranker;
    use crate::store::{SqliteVecStore, Store};
    use crate::synthesize::ExtractiveSynthesizer;
    use crate::types::{KnowledgeAtom, TrustLane, VisibilityScope};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::Router;
    use std::sync::Arc;
    use tower::ServiceExt;

    fn atom(id: &str) -> KnowledgeAtom {
        let now = chrono::Utc::now();
        KnowledgeAtom {
            id: id.into(),
            source: "markdown".into(),
            source_id: format!("{id}.md"),
            title: format!("Title {id}"),
            content: format!("Full body of {id}: deploy checklist"),
            tags: vec!["ops".into()],
            source_updated_at: now,
            indexed_at: now,
            last_accessed_at: now,
            embedding: Some(vec![0.1, 0.2, 0.3, 0.4]),
            trust_lane: TrustLane::Trusted,
            ..Default::default()
        }
    }

    async fn app_with(atoms: &[KnowledgeAtom]) -> (Router, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
        for a in atoms {
            store.upsert(a).await.unwrap();
        }
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let brain = BrainService::new(
            store,
            embedder,
            Arc::new(NullReranker::new()),
            Arc::new(ExtractiveSynthesizer::new()),
        );
        let app = router(app_state(
            Arc::new(brain),
            Arc::new(DaemonStatus::default()),
            MetricsRegistry::shared(),
            HubGate::default(),
        ));
        (app, dir)
    }

    async fn send(app: &Router, req: Request<Body>) -> (StatusCode, serde_json::Value) {
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let body = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, body)
    }

    fn get(uri: &str) -> Request<Body> {
        Request::builder().uri(uri).body(Body::empty()).unwrap()
    }

    #[tokio::test]
    async fn returns_the_full_atom_without_its_embedding() {
        let mut quarantined = atom("held");
        quarantined.trust_lane = TrustLane::Quarantine;
        let mut old = atom("old");
        old.indexed_at = chrono::Utc::now() - chrono::Duration::days(400);
        old.last_accessed_at = old.indexed_at;
        let (app, _dir) = app_with(&[atom("a1"), quarantined, old]).await;

        let (status, body) = send(&app, get("/api/atoms/a1")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["id"], "a1");
        assert_eq!(body["content"], "Full body of a1: deploy checklist");
        assert_eq!(body["source"], "markdown");
        assert_eq!(body["tags"], serde_json::json!(["ops"]));
        assert_eq!(body["trust_lane"], "trusted");
        assert_eq!(body["memory_tier"], "hot");
        assert!(body.get("embedding").is_none());

        let (status, body) = send(&app, get("/api/atoms/held")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["trust_lane"], "quarantine");

        let (_, body) = send(&app, get("/api/atoms/old")).await;
        assert_eq!(body["memory_tier"], "cold");
    }

    #[tokio::test]
    async fn unknown_id_is_404_json() {
        let (app, _dir) = app_with(&[]).await;
        let (status, body) = send(&app, get("/api/atoms/nope")).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["ok"], false);
        assert_eq!(body["error"], "atom not found");
        assert!(!body["request_id"].as_str().unwrap().is_empty());
    }

    #[tokio::test]
    async fn ask_reports_synthesizer_and_citation_atom_ids() {
        let (app, _dir) = app_with(&[atom("a1")]).await;
        let (status, body) = send(&app, get("/api/ask?question=deploy%20checklist")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["synthesizer"], "extractive");
        let citations = body["citations"].as_array().unwrap();
        assert!(!citations.is_empty());
        assert!(citations.iter().all(|c| c["atom_id"] == "a1"));
    }

    #[tokio::test]
    async fn status_reports_the_configured_synthesizer() {
        let (app, _dir) = app_with(&[]).await;
        let (status, body) = send(&app, get("/api/status")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["synthesizer"], "extractive");
    }

    /// Hub principals exist only in the Postgres build; the SQLite store stands
    /// in for the hub store because the rule is applied to the loaded atom.
    #[cfg(feature = "postgres")]
    #[tokio::test]
    async fn hub_principal_cannot_read_outside_its_team() {
        let shared = |id: &str, visibility, team: &str| {
            let mut a = atom(id);
            a.visibility = visibility;
            a.metadata.insert("team_id".into(), team.into());
            a
        };
        let (app, _dir) = app_with(&[
            shared("mine", VisibilityScope::Team, "red"),
            shared("theirs", VisibilityScope::Team, "blue"),
            shared("company", VisibilityScope::Company, "blue"),
            shared("personal", VisibilityScope::Personal, "red"),
        ])
        .await;
        for (id, expected) in [
            ("mine", StatusCode::OK),
            ("company", StatusCode::OK),
            ("theirs", StatusCode::NOT_FOUND),
            ("personal", StatusCode::NOT_FOUND),
        ] {
            let mut req = get(&format!("/api/atoms/{id}"));
            req.extensions_mut().insert(crate::http::HubPrincipal {
                key_id: 1,
                agent_id: "agent".into(),
                team_id: "red".into(),
                key_prefix: "kt_test".into(),
                role: crate::hub::HubRole::Viewer,
            });
            let (status, _) = send(&app, req).await;
            assert_eq!(status, expected, "{id}");
        }
    }

    #[test]
    fn team_rule_matches_the_hub_store() {
        let mut a = atom("x");
        assert!(super::visible_to_team(&a, None));
        assert!(!super::visible_to_team(&a, Some("red")));
        a.visibility = VisibilityScope::Company;
        assert!(super::visible_to_team(&a, Some("red")));
        a.visibility = VisibilityScope::Team;
        assert!(!super::visible_to_team(&a, Some("red")));
        a.metadata.insert("team_id".into(), "red".into());
        assert!(super::visible_to_team(&a, Some("red")));
        assert!(!super::visible_to_team(&a, Some("blue")));
    }

    /// The list applies the same team rule as search: it runs in the hub store's
    /// query, so this needs a real Postgres (`KURULTAI_TEST_DATABASE_URL`).
    #[cfg(feature = "postgres")]
    #[tokio::test]
    async fn hub_principal_list_is_scoped_to_its_team() {
        let url = match std::env::var("KURULTAI_TEST_DATABASE_URL") {
            Ok(url) if !url.is_empty() => url,
            _ if std::env::var("CI").is_ok() => {
                panic!(
                    "KURULTAI_TEST_DATABASE_URL must be set in CI for --features postgres tests"
                );
            }
            _ => return,
        };
        let store: Arc<dyn Store> = Arc::new(
            crate::store::postgres::PostgresStore::connect(&url, 4)
                .await
                .expect("connect postgres"),
        );
        // The database is shared across tests: unique ids and teams.
        let run = uuid::Uuid::new_v4();
        let (red, blue) = (format!("red-{run}"), format!("blue-{run}"));
        let scoped = |name: &str, visibility, team: &str| {
            let mut a = atom(&format!("{name}-{run}"));
            a.embedding = None;
            a.visibility = visibility;
            a.metadata.insert("team_id".into(), team.into());
            a
        };
        for a in [
            scoped("mine", VisibilityScope::Team, &red),
            scoped("theirs", VisibilityScope::Team, &blue),
            scoped("company", VisibilityScope::Company, &blue),
        ] {
            store.upsert(&a).await.unwrap();
        }
        let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
        let brain = BrainService::new(
            store,
            embedder,
            Arc::new(NullReranker::new()),
            Arc::new(ExtractiveSynthesizer::new()),
        );
        let app = router(app_state(
            Arc::new(brain),
            Arc::new(DaemonStatus::default()),
            MetricsRegistry::shared(),
            HubGate::default(),
        ));

        for uri in [
            "/api/atoms?limit=20000",
            "/api/atoms?limit=20000&include_quarantine=1",
        ] {
            let mut req = get(uri);
            req.extensions_mut().insert(crate::http::HubPrincipal {
                key_id: 1,
                agent_id: "agent".into(),
                team_id: red.clone(),
                key_prefix: "kt_test".into(),
                role: crate::hub::HubRole::Viewer,
            });
            let (status, body) = send(&app, req).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let ids: Vec<&str> = body
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|row| row["atom"]["id"].as_str())
                .filter(|id| id.ends_with(&run.to_string()))
                .collect();
            assert!(ids.contains(&format!("mine-{run}").as_str()), "{ids:?}");
            assert!(ids.contains(&format!("company-{run}").as_str()), "{ids:?}");
            assert_eq!(ids.len(), 2, "{uri}: {ids:?}");
        }
    }
}
