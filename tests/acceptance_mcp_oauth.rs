//! Acceptance tests: MCP OAuth discovery and the `/mcp` 401 challenge (plan
//! 2026-12-22-002, U1). In-process router, real SQLite store.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use kurultai::daemon::DaemonStatus;
use kurultai::embed::NullEmbedder;
use kurultai::http::{build_app_with_mcp, HubAuth, HubGate, OAuthConfig};
use kurultai::mcp::brain::BrainService;
use kurultai::rerank::NullReranker;
use kurultai::store::SqliteVecStore;
use kurultai::synthesize::ExtractiveSynthesizer;
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

const ISSUER: &str = "https://api.example.test";
const PUBLIC: &str = "https://app.example.test";
const PR_METADATA: &str = "https://api.example.test/.well-known/oauth-protected-resource/mcp";

fn brain() -> BrainService {
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "k-mcp-oauth-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let store = Arc::new(SqliteVecStore::open(dir.join("store.db"), 4).unwrap());
    BrainService::new(
        store,
        Arc::new(NullEmbedder::new(4)),
        Arc::new(NullReranker::new()),
        Arc::new(ExtractiveSynthesizer::new()),
    )
}

fn oauth() -> OAuthConfig {
    OAuthConfig {
        issuer: ISSUER.into(),
        public_url: PUBLIC.into(),
    }
}

fn app(secret: Option<&str>, oauth: Option<OAuthConfig>, hub: HubGate) -> axum::Router {
    build_app_with_mcp(
        brain(),
        Arc::new(DaemonStatus::default()),
        hub,
        secret.map(str::to_string),
        oauth,
    )
}

async fn send(app: &axum::Router, req: Request<Body>) -> axum::response::Response {
    app.clone().oneshot(req).await.unwrap()
}

fn mcp_post(bearer: Option<&str>) -> Request<Body> {
    let mut b = Request::post("/mcp").header("content-type", "application/json");
    if let Some(t) = bearer {
        b = b.header("authorization", t);
    }
    b.body(Body::from(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#,
    ))
    .unwrap()
}

fn sse_get(bearer: Option<&str>) -> Request<Body> {
    let mut b = Request::get("/mcp/sse");
    if let Some(t) = bearer {
        b = b.header("authorization", t);
    }
    b.body(Body::empty()).unwrap()
}

async fn json_body(res: axum::response::Response) -> Value {
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn challenge(res: &axum::response::Response) -> Option<String> {
    res.headers()
        .get("www-authenticate")
        .map(|v| v.to_str().unwrap().to_string())
}

#[tokio::test]
async fn mcp_401_carries_resource_metadata_challenge_when_oauth_on() {
    let app = app(Some("s3cr3t"), Some(oauth()), HubGate::default());
    let expected = format!("Bearer resource_metadata=\"{PR_METADATA}\"");

    for req in [
        mcp_post(None),
        mcp_post(Some("Bearer not-a-real-token")),
        sse_get(None),
        sse_get(Some("Bearer not-a-real-token")),
    ] {
        let res = send(&app, req).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(challenge(&res).as_deref(), Some(expected.as_str()));
    }
}

#[tokio::test]
async fn protected_resource_metadata_identical_at_both_paths() {
    let app = app(None, Some(oauth()), HubGate::default());
    let root = send(
        &app,
        Request::get("/.well-known/oauth-protected-resource")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let suffixed = send(
        &app,
        Request::get("/.well-known/oauth-protected-resource/mcp")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(root.status(), StatusCode::OK);
    assert_eq!(suffixed.status(), StatusCode::OK);
    let root = json_body(root).await;
    let suffixed = json_body(suffixed).await;
    assert_eq!(root, suffixed);
    assert_eq!(root["resource"], "https://api.example.test/mcp");
    assert_eq!(root["authorization_servers"][0], ISSUER);
    assert_eq!(root["authorization_servers"].as_array().unwrap().len(), 1);
    assert_eq!(root["bearer_methods_supported"][0], "header");
}

#[tokio::test]
async fn authorization_server_metadata_fields() {
    let app = app(None, Some(oauth()), HubGate::default());
    let res = send(
        &app,
        Request::get("/.well-known/oauth-authorization-server")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let doc = json_body(res).await;
    assert_eq!(doc["issuer"], ISSUER);
    assert_eq!(
        doc["authorization_endpoint"],
        "https://app.example.test/oauth/authorize"
    );
    assert_eq!(
        doc["token_endpoint"],
        "https://api.example.test/oauth/token"
    );
    assert_eq!(
        doc["registration_endpoint"],
        "https://api.example.test/oauth/register"
    );
    assert_eq!(doc["response_types_supported"], serde_json::json!(["code"]));
    assert_eq!(
        doc["grant_types_supported"],
        serde_json::json!(["authorization_code", "refresh_token"])
    );
    assert_eq!(
        doc["code_challenge_methods_supported"],
        serde_json::json!(["S256"])
    );
    assert_eq!(
        doc["token_endpoint_auth_methods_supported"],
        serde_json::json!(["none"])
    );
    assert_eq!(doc["client_id_metadata_document_supported"], true);
}

#[tokio::test]
async fn forged_host_header_does_not_change_metadata() {
    let app = app(None, Some(oauth()), HubGate::default());
    let plain = send(
        &app,
        Request::get("/.well-known/oauth-authorization-server")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let forged = send(
        &app,
        Request::get("/.well-known/oauth-authorization-server")
            .header("host", "evil.example")
            .header("x-forwarded-host", "evil.example")
            .header("x-forwarded-proto", "http")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(json_body(plain).await, json_body(forged).await);

    let res = send(
        &app,
        Request::post("/mcp")
            .header("host", "evil.example")
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert!(challenge(&res).unwrap().contains(PR_METADATA));
}

#[tokio::test]
async fn oauth_off_keeps_bare_401_and_shared_secret_flow() {
    let app = app(Some("s3cr3t"), None, HubGate::default());

    let res = send(&app, mcp_post(None)).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert!(res.headers().get("www-authenticate").is_none());
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 10)
        .await
        .unwrap();
    assert!(bytes.is_empty());

    let res = send(&app, sse_get(Some("Bearer wrong"))).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert!(res.headers().get("www-authenticate").is_none());

    let res = send(&app, mcp_post(Some("Bearer s3cr3t"))).await;
    assert_eq!(res.status(), StatusCode::OK);
    let doc = json_body(res).await;
    let names: Vec<&str> = doc["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(names.contains(&"search"));
    assert!(!names.contains(&"remember"));

    for path in [
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-authorization-server",
    ] {
        let res = send(&app, Request::get(path).body(Body::empty()).unwrap()).await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn neither_secret_nor_oauth_does_not_mount_mcp() {
    let app = app(None, None, HubGate::default());
    let res = send(&app, mcp_post(None)).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn hub_api_key_auth_does_not_block_discovery() {
    let hub = HubGate {
        auth: HubAuth::ApiKey,
        api_keys: vec!["hub-key".into()],
        ..HubGate::default()
    };
    let app = app(None, Some(oauth()), hub);

    let guarded = send(
        &app,
        Request::get("/api/status").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(guarded.status(), StatusCode::UNAUTHORIZED);

    for path in [
        "/.well-known/oauth-authorization-server",
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-protected-resource/mcp",
    ] {
        let res = send(&app, Request::get(path).body(Body::empty()).unwrap()).await;
        assert_eq!(res.status(), StatusCode::OK, "{path}");
    }
}

#[tokio::test]
async fn oauth_only_mount_rejects_empty_and_random_bearer() {
    let app = app(None, Some(oauth()), HubGate::default());
    for header in [
        None,
        Some("Bearer "),
        Some("Bearer    "),
        Some("Bearer random-token-value"),
    ] {
        let res = send(&app, mcp_post(header)).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{header:?}");
        assert!(challenge(&res).is_some(), "{header:?}");
        let res = send(&app, sse_get(header)).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{header:?}");
    }
}
