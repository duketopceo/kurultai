#![cfg(feature = "postgres")]
#![allow(clippy::field_reassign_with_default)]
//! Acceptance tests — hub RBAC on search/ask (#115, slice 1).
//!
//! Drives the real axum router over a SQLite-backed brain and injects a
//! [`HubPrincipal`] the way `hub_api_auth` does for an issued key. Team
//! isolation is therefore proven by the Rust-side lane enforcement, not by
//! Postgres, so these tests need no database.
//!
//! Corpus: an `eng` team atom, a `sales` team atom, a `company` atom and a
//! `personal` atom. The sales atom is reachable from the eng atom only through
//! the shared tag `runbook` (an ask multi-hop), never by the query text.

use axum::body::Body;
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::Router;
use chrono::Utc;
use kurultai::daemon::DaemonStatus;
use kurultai::embed::NullEmbedder;
use kurultai::hashutil::sha256_hex;
use kurultai::http::{build_app, build_app_with_mcp, HubAuth, HubGate, OAuthConfig};
use kurultai::hub::{HubKeyStore, HubPrincipal, HubRole};
use kurultai::mcp::brain::BrainService;
use kurultai::rerank::NullReranker;
use kurultai::store::postgres::PostgresStore;
use kurultai::store::{SqliteVecStore, Store};
use kurultai::synthesize::ExtractiveSynthesizer;
use kurultai::types::{
    KnowledgeAtom, OntologyEntity, OntologyLink, OntologyLinkType, OntologyProposal,
    VisibilityScope,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

const ENG_ID: &str = "eng-1";
const SALES_ID: &str = "sales-1";
const CO_ID: &str = "co-1";
const PERSONAL_ID: &str = "personal-1";

fn atom(
    id: &str,
    vis: VisibilityScope,
    team: Option<&str>,
    tags: &[&str],
    body: &str,
) -> KnowledgeAtom {
    let mut a = KnowledgeAtom {
        id: id.into(),
        source: "hubtest".into(),
        source_id: format!("/{id}"),
        title: format!("Title {id}"),
        summary: body.into(),
        content: body.into(),
        tags: tags.iter().map(|t| t.to_string()).collect(),
        source_updated_at: Utc::now(),
        indexed_at: Utc::now(),
        visibility: vis,
        ..Default::default()
    };
    if let Some(t) = team {
        a.metadata.insert("team_id".into(), t.into());
    }
    a
}

async fn brain() -> BrainService {
    brain_with(Vec::new()).await
}

/// The base corpus plus `extra` atoms.
async fn brain_with(extra: Vec<KnowledgeAtom>) -> BrainService {
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "hub-rbac-{}-{}-{}",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or(0),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let store = Arc::new(SqliteVecStore::open(dir.join("store.db"), 4).unwrap());
    for a in [
        atom(
            ENG_ID,
            VisibilityScope::Team,
            Some("eng"),
            &["runbook"],
            "zebrafish rollout procedure for the engineering team",
        ),
        atom(
            SALES_ID,
            VisibilityScope::Team,
            Some("sales"),
            &["runbook"],
            "SALESSECRET confidential runbook with the discount ladder for enterprise deals",
        ),
        atom(
            CO_ID,
            VisibilityScope::Company,
            None,
            &["handbook"],
            "zebrafish company handbook visible to every team",
        ),
        atom(
            PERSONAL_ID,
            VisibilityScope::Personal,
            None,
            &["private"],
            "zebrafish private diary entry that must never reach a hub caller",
        ),
    ]
    .into_iter()
    .chain(extra)
    {
        store.upsert(&a).await.unwrap();
    }
    BrainService::new(
        store,
        Arc::new(NullEmbedder::new(4)),
        Arc::new(NullReranker::new()),
        Arc::new(ExtractiveSynthesizer::new()),
    )
}

/// Router that behaves as if `hub_api_auth` had resolved `principal`.
async fn app_as(principal: Option<HubPrincipal>) -> Router {
    app_over(brain().await, principal)
}

fn app_over(brain: BrainService, principal: Option<HubPrincipal>) -> Router {
    let app = build_app(brain, Arc::new(DaemonStatus::default()), HubGate::default());
    app.layer(axum::middleware::from_fn(
        move |mut req: Request, next: Next| {
            let principal = principal.clone();
            async move {
                if let Some(p) = principal {
                    req.extensions_mut().insert(p);
                }
                next.run(req).await
            }
        },
    ))
}

fn key(team: &str, role: HubRole) -> Option<HubPrincipal> {
    Some(HubPrincipal {
        key_id: 1,
        agent_id: format!("agent-{team}"),
        team_id: team.into(),
        key_prefix: "krt_test".into(),
        role,
    })
}

async fn call(app: &Router, method: Method, uri: &str, body: Option<&str>) -> (StatusCode, String) {
    let mut builder = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(b) => {
            builder = builder.header("content-type", "application/json");
            Body::from(b.to_string())
        }
        None => Body::empty(),
    };
    let resp = app
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

// ── Roles ─────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn viewer_can_read_but_not_write_or_promote() {
    let app = app_as(key("eng", HubRole::Viewer)).await;
    let (s, _) = call(&app, Method::GET, "/api/search?q=zebrafish", None).await;
    assert_eq!(s, StatusCode::OK, "viewer may search");
    let (s, _) = call(
        &app,
        Method::POST,
        "/ask",
        Some(r#"{"question":"zebrafish"}"#),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "viewer may ask (read-only POST)");
    let (s, _) = call(&app, Method::GET, "/api/atoms", None).await;
    assert_eq!(s, StatusCode::OK, "viewer may list");

    let (s, body) = call(
        &app,
        Method::POST,
        "/api/hey/threads",
        Some(r#"{"name":"t","turn_cap":10}"#),
    )
    .await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "viewer cannot write board: {body}"
    );
    assert!(
        body.contains("contributor"),
        "names the needed role: {body}"
    );
    let (s, _) = call(
        &app,
        Method::POST,
        "/api/promote",
        Some(&format!(r#"{{"atom_id":"{ENG_ID}"}}"#)),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "viewer cannot promote");
}

#[tokio::test]
async fn contributor_writes_but_cannot_promote_or_read_activity() {
    let app = app_as(key("eng", HubRole::Contributor)).await;
    let (s, body) = call(
        &app,
        Method::POST,
        "/api/hey/threads",
        Some(r#"{"name":"t","turn_cap":10}"#),
    )
    .await;
    assert_ne!(
        s,
        StatusCode::FORBIDDEN,
        "contributor passes role guard: {body}"
    );
    let (s, _) = call(
        &app,
        Method::POST,
        "/api/promote",
        Some(&format!(r#"{{"atom_id":"{ENG_ID}"}}"#)),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "promote is admin-only");
    let (s, _) = call(&app, Method::GET, "/api/hub/activity", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "activity log is admin-only");
}

#[tokio::test]
async fn admin_passes_role_guard_on_promote() {
    let app = app_as(key("eng", HubRole::Admin)).await;
    let (s, body) = call(
        &app,
        Method::POST,
        "/api/promote",
        Some(&format!(r#"{{"atom_id":"{ENG_ID}"}}"#)),
    )
    .await;
    assert_ne!(s, StatusCode::FORBIDDEN, "admin passes role guard: {body}");
}

#[tokio::test]
async fn admin_cannot_promote_or_touch_another_teams_atom() {
    let app = app_as(key("eng", HubRole::Admin)).await;
    for uri in ["/api/promote", "/api/touch"] {
        let (s, body) = call(
            &app,
            Method::POST,
            uri,
            Some(&format!(r#"{{"atom_id":"{SALES_ID}"}}"#)),
        )
        .await;
        assert_eq!(
            s,
            StatusCode::NOT_FOUND,
            "{uri} out-of-lane id looks missing: {body}"
        );
        assert!(
            !body.contains("SALESSECRET"),
            "{uri} leaked content: {body}"
        );
    }
    let (s, _) = call(
        &app,
        Method::POST,
        "/api/touch",
        Some(&format!(r#"{{"atom_id":"{ENG_ID}"}}"#)),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "own-team atom still touchable");
}

#[tokio::test]
async fn admin_cannot_ontology_promote_another_teams_atom() {
    let app = app_as(key("eng", HubRole::Admin)).await;
    let promote = |id: &str| format!(r#"{{"atom_id":"{id}","class_id":"class:note"}}"#);
    let (s, body) = call(
        &app,
        Method::POST,
        "/api/ontology/promote",
        Some(&promote(SALES_ID)),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "out-of-lane id: {body}");
    assert!(!body.contains("SALESSECRET"), "leaked content: {body}");
    let (s, body) = call(
        &app,
        Method::POST,
        "/api/ontology/promote",
        Some(&promote(ENG_ID)),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "own-team atom promotable: {body}");
}

// ── Lane scoping on every read path ───────────────────────────────────────────

#[tokio::test]
async fn search_respects_lane() {
    let app = app_as(key("eng", HubRole::Viewer)).await;
    let (s, body) = call(&app, Method::GET, "/api/search?q=zebrafish&limit=10", None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(body.contains(ENG_ID), "own team visible: {body}");
    assert!(body.contains(CO_ID), "company visible: {body}");
    assert!(!body.contains(PERSONAL_ID), "personal hidden: {body}");
    assert!(!body.contains(SALES_ID), "other team hidden: {body}");
}

#[tokio::test]
async fn ask_multi_hop_does_not_pull_other_teams_atoms() {
    // Control: with no hub principal the hop reaches the sales atom via the
    // shared `runbook` tag — proving the fixture exercises the second hop.
    let solo = app_as(None).await;
    let (_, body) = call(
        &solo,
        Method::POST,
        "/ask",
        Some(r#"{"question":"zebrafish rollout"}"#),
    )
    .await;
    assert!(
        body.contains(SALES_ID),
        "fixture must reach sales atom via hop when unscoped: {body}"
    );

    let app = app_as(key("eng", HubRole::Viewer)).await;
    let (s, body) = call(
        &app,
        Method::POST,
        "/ask",
        Some(r#"{"question":"zebrafish rollout"}"#),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        !body.contains("SALESSECRET"),
        "hop leaked sales content: {body}"
    );
    assert!(!body.contains(SALES_ID), "hop leaked sales atom: {body}");
    assert!(!body.contains(PERSONAL_ID), "personal leaked: {body}");
}

#[tokio::test]
async fn list_atoms_respects_lane() {
    let app = app_as(key("eng", HubRole::Viewer)).await;
    let (s, body) = call(&app, Method::GET, "/api/atoms?limit=50", None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(body.contains(ENG_ID) && body.contains(CO_ID), "{body}");
    assert!(
        !body.contains(SALES_ID) && !body.contains(PERSONAL_ID),
        "{body}"
    );
}

#[tokio::test]
async fn recall_respects_lane() {
    let app = app_as(key("eng", HubRole::Viewer)).await;
    let (s, body) = call(
        &app,
        Method::POST,
        "/api/recall",
        Some(r#"{"query":"zebrafish","limit":10}"#),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        !body.contains("SALESSECRET") && !body.contains("diary"),
        "{body}"
    );
}

#[tokio::test]
async fn who_knows_respects_lane() {
    let app = app_as(key("eng", HubRole::Viewer)).await;
    let (s, body) = call(
        &app,
        Method::POST,
        "/who_knows",
        Some(r#"{"topic":"confidential discount","limit":5}"#),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        !body.contains("SALESSECRET") && !body.contains(SALES_ID),
        "{body}"
    );
}

#[tokio::test]
async fn cite_respects_lane() {
    let app = app_as(key("eng", HubRole::Viewer)).await;
    let cite = |id: &str| format!(r#"{{"source":"hubtest","source_id":"/{id}"}}"#);
    let (_, own) = call(&app, Method::POST, "/cite", Some(&cite(ENG_ID))).await;
    assert!(own.contains(ENG_ID), "own atom citable: {own}");
    for hidden in [SALES_ID, PERSONAL_ID] {
        let (s, body) = call(&app, Method::POST, "/cite", Some(&cite(hidden))).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(body.trim(), "null", "{hidden} must read as a miss: {body}");
    }
}

#[tokio::test]
async fn graph_and_db_browse_fail_closed_for_hub_keys() {
    let app = app_as(key("eng", HubRole::Admin)).await;
    for uri in ["/api/graph", "/api/db/atoms"] {
        let (s, body) = call(&app, Method::GET, uri, None).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{uri}: {body}");
        assert!(!body.contains("SALESSECRET"), "{uri}: {body}");
    }
}

#[tokio::test]
async fn repo_index_fails_closed_for_hub_keys() {
    let app = app_as(key("eng", HubRole::Admin)).await;
    for uri in [
        "/api/repos",
        "/api/repos/tree?repo=acme/app",
        "/api/repos/file?path=acme/app/main.rs",
    ] {
        let (s, body) = call(&app, Method::GET, uri, None).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{uri}: {body}");
    }
    let solo = app_as(None).await;
    let (s, body) = call(&solo, Method::GET, "/api/repos", None).await;
    assert_eq!(s, StatusCode::OK, "solo repo index unchanged: {body}");
}

#[tokio::test]
async fn instance_model_key_is_admin_only_for_hub_keys() {
    let app = app_as(key("eng", HubRole::Contributor)).await;
    for uri in ["/api/openrouter/key", "/api/openrouter/connect"] {
        let (s, body) = call(&app, Method::POST, uri, Some(r#"{"key":"x"}"#)).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{uri}: {body}");
        assert!(body.contains("admin"), "{uri}: {body}");
    }
}

// ── Neighbor expansion ────────────────────────────────────────────────────────

/// Two teams each index a file at the same `rel_path`. Markdown context
/// expansion merges neighbor chunks into the hit's summary, where no later
/// result filter can see them.
#[tokio::test]
async fn shared_rel_path_never_leaks_another_teams_chunk() {
    let chunk = |id: &str, team: &str, idx: u32, body: &str| {
        let mut a = atom(id, VisibilityScope::Team, Some(team), &[], body);
        a.metadata.insert("rel_path".into(), "README.md".into());
        a.metadata.insert("chunk_index".into(), idx.to_string());
        a.metadata.insert("project_id".into(), "shared".into());
        a
    };
    let corpus = || {
        vec![
            chunk("eng-readme", "eng", 0, "quokka setup steps"),
            chunk("sales-readme", "sales", 1, "SALESNEIGHBOR margin table"),
        ]
    };
    let calls = [
        (Method::GET, "/api/search?q=quokka", None),
        (Method::POST, "/ask", Some(r#"{"question":"quokka"}"#)),
        (
            Method::POST,
            "/api/recall",
            Some(r#"{"query":"quokka","project":"shared","limit":10}"#),
        ),
    ];

    // Control: unscoped, every path really does merge the neighbor in.
    let solo = app_over(brain_with(corpus()).await, None);
    for (method, uri, body) in calls.clone() {
        let (s, out) = call(&solo, method, uri, body).await;
        assert_eq!(s, StatusCode::OK, "{uri}: {out}");
        assert!(
            out.contains("SALESNEIGHBOR"),
            "{uri} fixture must expand: {out}"
        );
    }

    let eng = app_over(brain_with(corpus()).await, key("eng", HubRole::Viewer));
    for (method, uri, body) in calls {
        let (s, out) = call(&eng, method, uri, body).await;
        assert_eq!(s, StatusCode::OK, "{uri}: {out}");
        assert!(out.contains("quokka setup"), "{uri} own hit: {out}");
        assert!(!out.contains("SALESNEIGHBOR"), "{uri} leaked: {out}");
    }
}

/// Two teams hold the same `(source, source_id)`; the citation must be the
/// caller's own row, not a miss because the other team's row came first.
#[tokio::test]
async fn cite_picks_the_callers_row_when_teams_share_a_source_id() {
    let shared = |id: &str, team: &str| {
        let mut a = atom(id, VisibilityScope::Team, Some(team), &[], "readme");
        a.source_id = "README.md".into();
        a
    };
    let brain = brain_with(vec![
        shared("a-sales-readme", "sales"),
        shared("b-eng-readme", "eng"),
    ])
    .await;
    let app = app_over(brain, key("eng", HubRole::Viewer));
    let (s, out) = call(
        &app,
        Method::POST,
        "/cite",
        Some(r#"{"source":"hubtest","source_id":"README.md"}"#),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(out.contains("b-eng-readme"), "own row cited: {out}");
    assert!(!out.contains("a-sales-readme"), "{out}");
}

/// What the role docs promise for issued keys. Board posts and proposal submit
/// need an agent key; ontology entity/link writes and decide are human-only.
#[tokio::test]
async fn hub_key_roles_do_not_reach_agent_or_human_only_lanes() {
    let peer = axum::extract::ConnectInfo(std::net::SocketAddr::from(([10, 0, 0, 5], 4000)));
    let app = app_as(key("eng", HubRole::Admin))
        .await
        .layer(axum::Extension(peer));
    for (uri, body, want) in [
        (
            "/api/hey/threads",
            r#"{"name":"t","turn_cap":10}"#,
            StatusCode::UNAUTHORIZED,
        ),
        (
            "/api/ontology/proposals",
            r#"{"kind":"entity","payload":{}}"#,
            StatusCode::UNAUTHORIZED,
        ),
        (
            "/api/ontology/proposals/p1/decide",
            r#"{"action":"approve"}"#,
            StatusCode::FORBIDDEN,
        ),
        (
            "/api/ontology/entity",
            r#"{"kind":"instance","name":"n"}"#,
            StatusCode::FORBIDDEN,
        ),
        (
            "/api/ontology/link",
            r#"{"from_id":"a","to_id":"b","rel":"r"}"#,
            StatusCode::FORBIDDEN,
        ),
    ] {
        let (s, out) = call(&app, Method::POST, uri, Some(body)).await;
        assert_eq!(s, want, "{uri}: {out}");
    }
}

// ── Solo path unchanged (AE1) ─────────────────────────────────────────────────

#[tokio::test]
async fn no_principal_sees_everything_and_is_never_role_checked() {
    let app = app_as(None).await;
    let (s, body) = call(&app, Method::GET, "/api/atoms?limit=50", None).await;
    assert_eq!(s, StatusCode::OK);
    for id in [ENG_ID, SALES_ID, CO_ID, PERSONAL_ID] {
        assert!(body.contains(id), "solo sees {id}: {body}");
    }
    let (s, _) = call(&app, Method::GET, "/api/graph", None).await;
    assert_eq!(s, StatusCode::OK, "solo graph unchanged");
    let (s, body) = call(
        &app,
        Method::POST,
        "/api/hey/threads",
        Some(r#"{"name":"t","turn_cap":10}"#),
    )
    .await;
    assert_ne!(
        s,
        StatusCode::FORBIDDEN,
        "no role check without a key: {body}"
    );
    let (s, body) = call(
        &app,
        Method::POST,
        "/cite",
        Some(&format!(
            r#"{{"source":"hubtest","source_id":"/{SALES_ID}"}}"#
        )),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(body.contains(SALES_ID), "solo cite unscoped: {body}");
}

// ── Remaining read paths (#606) ───────────────────────────────────────────────

/// Ontology rows and board content for both teams, seeded through the store.
async fn seeded_brain() -> BrainService {
    let brain = brain().await;
    let store = brain.store();
    let entity = |id: &str, kind: &str, name: &str, atom: Option<&str>| OntologyEntity {
        id: id.into(),
        kind: kind.into(),
        name: name.into(),
        atom_id: atom.map(str::to_string),
        attributes: serde_json::json!({}),
    };
    for e in [
        entity("ent:eng-1", "instance", "Eng instance", Some(ENG_ID)),
        entity("ent:sales-1", "instance", "SALESENTITY", Some(SALES_ID)),
        entity("manual:loose", "instance", "SALESMANUAL", None),
    ] {
        store.upsert_ontology_entity(&e).await.unwrap();
    }
    for from in ["ent:eng-1", "ent:sales-1", "manual:loose"] {
        store
            .upsert_ontology_link(&OntologyLink {
                id: format!("link:{from}"),
                from_id: from.into(),
                to_id: "class:note".into(),
                rel: OntologyLinkType::InstanceOf,
                confidence: 1.0,
                status: "approved".into(),
                actor: "test".into(),
            })
            .await
            .unwrap();
    }
    for (kind, payload) in [
        // Names an atom that does not exist.
        (
            "promote_atom",
            serde_json::json!({"atom_id": "DANGLING", "class_id": "class:note"}),
        ),
        (
            "promote_atom",
            serde_json::json!({"atom_id": SALES_ID, "class_id": "class:note"}),
        ),
        (
            "propose_class",
            serde_json::json!({"id": "class:x", "name": "SALESCLASS"}),
        ),
        (
            "promote_atom",
            serde_json::json!({"atom_id": ENG_ID, "class_id": "class:note"}),
        ),
    ] {
        store
            .insert_ontology_proposal(&OntologyProposal {
                id: format!("prop-{}-{}", kind, payload),
                kind: kind.into(),
                payload,
                status: "pending".into(),
                proposed_by: "agent".into(),
                reason: None,
                created_at: "2026-01-01 00:00:00".into(),
                decided_by: None,
                decided_at: None,
                proposer_provenance: Default::default(),
            })
            .await
            .unwrap();
    }
    let thread = store.create_thread("sales-room", None, None).await.unwrap();
    assert!(!thread.id.is_empty());
    brain
}

#[tokio::test]
async fn ontology_reads_respect_team_lane() {
    let app = app_over(seeded_brain().await, key("eng", HubRole::Admin));
    for uri in [
        "/api/ontology",
        "/api/ontology/class/class:note/instances",
        "/api/ontology/proposals",
    ] {
        let (s, body) = call(&app, Method::GET, uri, None).await;
        assert_eq!(s, StatusCode::OK, "{uri}: {body}");
        assert!(body.contains(ENG_ID), "{uri} own rows: {body}");
        for hidden in [
            SALES_ID,
            "SALESENTITY",
            "SALESMANUAL",
            "SALESCLASS",
            "DANGLING",
        ] {
            assert!(!body.contains(hidden), "{uri} shows {hidden}: {body}");
        }
    }
    let (_, body) = call(&app, Method::GET, "/api/ontology", None).await;
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["class_counts"]["class:note"], 1, "{body}");
}

#[tokio::test]
async fn operator_still_reads_all_ontology_rows() {
    let app = app_over(seeded_brain().await, None);
    let (_, body) = call(&app, Method::GET, "/api/ontology", None).await;
    for shown in [ENG_ID, "SALESENTITY", "SALESMANUAL"] {
        assert!(body.contains(shown), "{shown}: {body}");
    }
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["class_counts"]["class:note"], 3, "{body}");
    let (_, body) = call(&app, Method::GET, "/api/ontology/proposals", None).await;
    assert!(
        body.contains(SALES_ID) && body.contains("SALESCLASS"),
        "{body}"
    );
}

/// Another team's rows that sort first must not use up a list's limit.
#[tokio::test]
async fn ontology_limits_apply_after_the_team_lane() {
    let brain = seeded_brain().await;
    let store = brain.store();
    // More than the 500-entity cap, all sorting ahead of `ent:eng-1`.
    for i in 0..510 {
        let id = format!("aaa:{i:03}");
        store
            .upsert_ontology_entity(&OntologyEntity {
                id: id.clone(),
                kind: "instance".into(),
                name: format!("SALESCROWD {i}"),
                atom_id: Some(SALES_ID.into()),
                attributes: serde_json::json!({}),
            })
            .await
            .unwrap();
        store
            .upsert_ontology_link(&OntologyLink {
                id: format!("link:{id}"),
                from_id: id,
                to_id: "class:note".into(),
                rel: OntologyLinkType::InstanceOf,
                confidence: 1.0,
                status: "approved".into(),
                actor: "test".into(),
            })
            .await
            .unwrap();
    }
    // Newest first, so these sort ahead of the eng proposal.
    for i in 0..3 {
        store
            .insert_ontology_proposal(&OntologyProposal {
                id: format!("newer-{i}"),
                kind: "promote_atom".into(),
                payload: serde_json::json!({"atom_id": SALES_ID, "class_id": "class:note"}),
                status: "pending".into(),
                proposed_by: "agent".into(),
                reason: None,
                created_at: "2026-02-01 00:00:00".into(),
                decided_by: None,
                decided_at: None,
                proposer_provenance: Default::default(),
            })
            .await
            .unwrap();
    }
    let app = app_over(brain, key("eng", HubRole::Viewer));
    for uri in [
        "/api/ontology",
        "/api/ontology/class/class:note/instances?limit=1",
        "/api/ontology/proposals?limit=1",
    ] {
        let (s, body) = call(&app, Method::GET, uri, None).await;
        assert_eq!(s, StatusCode::OK, "{uri}: {body}");
        assert!(body.contains(ENG_ID), "{uri} own rows crowded out: {body}");
        assert!(!body.contains("SALESCROWD"), "{uri}: {body}");
        assert!(!body.contains(SALES_ID), "{uri}: {body}");
    }
}

/// Surfaces whose rows carry no team are closed to team keys and open to the
/// operator.
#[tokio::test]
async fn unteamed_reads_are_closed_to_team_keys() {
    let uris = [
        "/api/activity",
        "/api/ontology/relations?id=ent:eng-1",
        "/api/hey/threads",
        "/api/hey/threads/sales-room/messages",
        "/api/hey/unread",
        "/api/hey/presence",
        "/api/onboarding",
        "/api/metrics",
        "/api/agents",
        "/api/collections",
    ];
    let eng = app_over(seeded_brain().await, key("eng", HubRole::Admin));
    for uri in uris {
        let (s, body) = call(&eng, Method::GET, uri, None).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{uri}: {body}");
        assert!(!body.contains("turn_cap"), "{uri} returned rows: {body}");
    }
    let operator = app_over(seeded_brain().await, None);
    for uri in [
        "/api/activity",
        "/api/hey/threads",
        "/api/hey/threads/sales-room/messages",
    ] {
        let (s, body) = call(&operator, Method::GET, uri, None).await;
        assert_eq!(s, StatusCode::OK, "{uri}: {body}");
    }
}

#[tokio::test]
async fn status_omits_instance_totals_for_team_keys() {
    let eng = app_as(key("eng", HubRole::Viewer)).await;
    let (s, body) = call(&eng, Method::GET, "/api/status", None).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    let mut fields: Vec<&str> = json
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        [
            "api_url",
            "auth",
            "can_post",
            "can_write",
            "instance",
            "ok",
            "request_id",
            "service",
            "synthesizer",
            "uptime_secs",
            "version",
        ],
        "{body}"
    );
    let (_, body) = call(&app_as(None).await, Method::GET, "/api/status", None).await;
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["atoms"], 4, "{body}");
}

/// Other teams' rows must not use up the result limit before the lane applies.
#[tokio::test]
async fn sqlite_lane_applies_before_the_search_limit() {
    let mut extra: Vec<KnowledgeAtom> = (0..60)
        .map(|i| {
            atom(
                &format!("crowd-{i}"),
                VisibilityScope::Team,
                Some("sales"),
                &[],
                "okapi okapi okapi",
            )
        })
        .collect();
    extra.push(atom(
        "eng-okapi",
        VisibilityScope::Team,
        Some("eng"),
        &[],
        "a much longer engineering note that mentions okapi only once among many words",
    ));
    let app = app_over(brain_with(extra).await, key("eng", HubRole::Viewer));
    let (s, body) = call(&app, Method::GET, "/api/search?q=okapi&limit=3", None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(body.contains("eng-okapi"), "own hit crowded out: {body}");
    assert!(!body.contains("crowd-"), "{body}");
}

// ── Real bearer auth on a Postgres hub (needs KURULTAI_TEST_DATABASE_URL) ─────

fn database_url() -> Option<String> {
    match std::env::var("KURULTAI_TEST_DATABASE_URL") {
        Ok(url) if !url.is_empty() => Some(url),
        _ if std::env::var("CI").is_ok() => {
            panic!("KURULTAI_TEST_DATABASE_URL must be set in CI for hub auth tests");
        }
        _ => None,
    }
}

async fn get_with_bearer(app: &Router, uri: &str, token: &str) -> StatusCode {
    let req = Request::builder()
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    app.clone().oneshot(req).await.unwrap().status()
}

/// A row with no team (issued before blank teams were rejected) must not turn
/// into an unscoped caller.
#[tokio::test]
async fn blank_team_key_is_unauthorized() {
    let Some(url) = database_url() else {
        return;
    };
    let keys = Arc::new(HubKeyStore::connect(&url).await.unwrap());
    let hub = HubGate {
        auth: HubAuth::ApiKey,
        key_store: Some(Arc::clone(&keys)),
        ..HubGate::default()
    };
    let app = build_app(brain().await, Arc::new(DaemonStatus::default()), hub);
    for team in ["", "  \t "] {
        let token = format!("krt_blank_{}", uuid::Uuid::new_v4().simple());
        let (id,): (i64,) = sqlx::query_as(
            "INSERT INTO hub_api_keys (key_hash, key_prefix, agent_id, team_id, role, created_at)
             VALUES ($1, 'krt_blank', 'blank', $2, 'admin', 'now') RETURNING id",
        )
        .bind(sha256_hex(&token))
        .bind(team)
        .fetch_one(keys.pool())
        .await
        .unwrap();
        let status = get_with_bearer(&app, "/api/atoms", &token).await;
        keys.revoke_by_id(id).await.unwrap();
        assert_eq!(status, StatusCode::UNAUTHORIZED, "team {team:?}");
    }
}

/// A Postgres hub has no agent registry and no OAuth grants: a bearer that is
/// not the shared secret is unauthorized there, not a server error.
#[tokio::test]
async fn postgres_hub_mcp_refuses_hub_keys_and_unknown_bearers() {
    let Some(url) = database_url() else {
        return;
    };
    let keys = Arc::new(HubKeyStore::connect(&url).await.unwrap());
    let (hub_key, key_id) = keys
        .issue("mcp-agent", "eng", HubRole::Admin)
        .await
        .unwrap();
    let store: Arc<dyn Store> = Arc::new(PostgresStore::connect(&url, 4).await.unwrap());

    let oauth = OAuthConfig {
        issuer: "https://api.example.test".into(),
        public_url: "https://kt.example.test".into(),
    };
    let mut wrong = Vec::new();
    for (auth, oauth) in [
        (HubAuth::ApiKey, None),
        (HubAuth::ApiKey, Some(oauth.clone())),
        (HubAuth::None, None),
        (HubAuth::None, Some(oauth)),
    ] {
        let has_oauth = oauth.is_some();
        let brain = BrainService::new(
            Arc::clone(&store),
            Arc::new(NullEmbedder::new(4)),
            Arc::new(NullReranker::new()),
            Arc::new(ExtractiveSynthesizer::new()),
        );
        let hub = HubGate {
            auth,
            key_store: Some(Arc::clone(&keys)),
            ..HubGate::default()
        };
        let app = build_app_with_mcp(
            brain,
            Arc::new(DaemonStatus::default()),
            hub,
            Some("shared-secret".into()),
            oauth,
        );
        for (method, uri) in [
            (Method::POST, "/mcp"),
            (Method::GET, "/mcp"),
            (Method::GET, "/mcp/sse"),
        ] {
            for (who, token) in [("hub key", hub_key.as_str()), ("unknown", "nope")] {
                let req = Request::builder()
                    .method(method.clone())
                    .uri(uri)
                    .header("authorization", format!("Bearer {token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
                    ))
                    .unwrap();
                let status = app.clone().oneshot(req).await.unwrap().status();
                if status != StatusCode::UNAUTHORIZED {
                    wrong.push(format!(
                        "{auth:?} oauth={has_oauth} {method} {uri} {who} -> {status}"
                    ));
                }
            }
        }
    }
    keys.revoke_by_id(key_id).await.unwrap();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// MCP tools have no team scope: with team keys active the shared secret and
/// agent seat tokens are refused. With hub auth off it behaves as before.
#[tokio::test]
async fn mcp_is_closed_while_team_keys_are_active() {
    let Some(url) = database_url() else {
        return;
    };
    let keys = Arc::new(HubKeyStore::connect(&url).await.unwrap());
    let (_, key_id) = keys
        .issue("mcp-gate", "eng", HubRole::Viewer)
        .await
        .unwrap();
    let mut got = Vec::new();
    for auth in [HubAuth::ApiKey, HubAuth::None] {
        let hub = HubGate {
            auth,
            key_store: Some(Arc::clone(&keys)),
            ..HubGate::default()
        };
        let brain = brain().await;
        let (_, seat) = brain.store().register_agent("seat-agent").await.unwrap();
        let app = build_app_with_mcp(
            brain,
            Arc::new(DaemonStatus::default()),
            hub,
            Some("shared-secret".into()),
            None,
        );
        for token in ["shared-secret", seat.as_str()] {
            let req = Request::builder()
                .method(Method::POST)
                .uri("/mcp")
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
                ))
                .unwrap();
            got.push(app.clone().oneshot(req).await.unwrap().status());
        }
    }
    keys.revoke_by_id(key_id).await.unwrap();
    let (closed, open) = (StatusCode::FORBIDDEN, StatusCode::OK);
    assert_eq!(got, [closed, closed, open, open]);
}
