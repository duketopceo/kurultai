//! Acceptance tests: MCP OAuth discovery and the `/mcp` 401 challenge (plan
//! 2026-12-22-002, U1). In-process router, real SQLite store.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use kurultai::daemon::DaemonStatus;
use kurultai::embed::NullEmbedder;
use kurultai::http::{build_app_with_mcp, HubAuth, HubGate, OAuthConfig};
use kurultai::mcp::brain::BrainService;
use kurultai::rerank::NullReranker;
use kurultai::store::{NewOAuthClient, SqliteVecStore, Store};
use kurultai::synthesize::ExtractiveSynthesizer;
use serde_json::{json, Value};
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

// ---- U3: dynamic client registration (RFC 7591) ----

fn app_with_store(oauth: Option<OAuthConfig>) -> (axum::Router, Arc<dyn Store>) {
    let brain = brain();
    let store = brain.store();
    let app = build_app_with_mcp(
        brain,
        Arc::new(DaemonStatus::default()),
        HubGate::default(),
        None,
        oauth,
    );
    (app, store)
}

fn register_raw(body: impl Into<Body>) -> Request<Body> {
    Request::post("/oauth/register")
        .header("content-type", "application/json")
        .body(body.into())
        .unwrap()
}

fn register_req(body: &Value) -> Request<Body> {
    register_raw(body.to_string())
}

fn good_registration() -> Value {
    json!({
        "client_name": "Claude Code",
        "redirect_uris": ["http://127.0.0.1:54321/callback"],
    })
}

async fn assert_rejected(app: &axum::Router, body: Value, error: &str) {
    let res = send(app, register_req(&body)).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{body}");
    let doc = json_body(res).await;
    assert_eq!(doc["error"], error, "{body}");
    assert!(doc["error_description"].is_string(), "{body}");
}

#[tokio::test]
async fn register_creates_public_dcr_client() {
    let (app, store) = app_with_store(Some(oauth()));
    let res = send(&app, register_req(&good_registration())).await;
    assert_eq!(res.status(), StatusCode::CREATED);
    assert_eq!(res.headers()["cache-control"], "no-store");
    let doc = json_body(res).await;
    let id = doc["client_id"].as_str().unwrap().to_string();
    let hex = id.strip_prefix("dcr_").unwrap();
    assert_eq!(hex.len(), 32);
    assert!(hex.chars().all(|c| c.is_ascii_hexdigit()));
    assert!(doc["client_id_issued_at"].as_i64().unwrap() > 0);
    assert_eq!(doc["client_name"], "Claude Code");
    assert_eq!(doc["redirect_uris"], good_registration()["redirect_uris"]);
    assert_eq!(
        doc["grant_types"],
        json!(["authorization_code", "refresh_token"])
    );
    assert_eq!(doc["response_types"], json!(["code"]));
    assert_eq!(doc["token_endpoint_auth_method"], "none");
    assert!(doc.get("client_secret").is_none());

    let row = store.oauth_get_client(&id).await.unwrap().unwrap();
    assert_eq!(row.kind, "dcr");
    assert_eq!(row.client_name, "Claude Code");
    assert_eq!(row.cache_expires_at, None);
}

#[tokio::test]
async fn register_is_not_mounted_without_oauth() {
    let app = app(Some("s3cr3t"), None, HubGate::default());
    let res = send(&app, register_req(&good_registration())).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn register_accepts_loopback_ports_and_https() {
    let (app, _) = app_with_store(Some(oauth()));
    let body = json!({
        "redirect_uris": [
            "http://127.0.0.1:1/cb",
            "http://[::1]:65535/cb",
            "http://localhost/cb",
            "https://client.example.com/cb?x=1",
        ],
        "token_endpoint_auth_method": "none",
        "grant_types": ["authorization_code"],
        "response_types": ["code"],
    });
    let res = send(&app, register_req(&body)).await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let doc = json_body(res).await;
    assert_eq!(doc["client_name"], "Unnamed client");
    assert_eq!(doc["grant_types"], json!(["authorization_code"]));
}

#[tokio::test]
async fn register_truncates_and_cleans_client_name() {
    let (app, _) = app_with_store(Some(oauth()));
    let mut body = good_registration();
    body["client_name"] = json!(format!("a\u{0007}\n\u{202E}{}", "b".repeat(200)));
    let res = send(&app, register_req(&body)).await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let name = json_body(res).await["client_name"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(name, format!("a{}", "b".repeat(99)));
}

#[tokio::test]
async fn register_rejects_bad_metadata() {
    let (app, store) = app_with_store(Some(oauth()));
    let mut confidential = good_registration();
    confidential["token_endpoint_auth_method"] = json!("client_secret_basic");
    assert_rejected(&app, confidential, "invalid_client_metadata").await;

    let mut grant = good_registration();
    grant["grant_types"] = json!(["client_credentials"]);
    assert_rejected(&app, grant, "invalid_client_metadata").await;

    let mut response = good_registration();
    response["response_types"] = json!(["token"]);
    assert_rejected(&app, response, "invalid_client_metadata").await;

    let mut name = good_registration();
    name["client_name"] = json!(7);
    assert_rejected(&app, name, "invalid_client_metadata").await;

    assert_rejected(&app, json!([1]), "invalid_client_metadata").await;

    let long = format!("https://client.example.com/{}", "a".repeat(512));
    let six: Vec<String> = (0..6)
        .map(|i| format!("https://c.example.com/{i}"))
        .collect();
    for uris in [
        json!(null),
        json!([]),
        json!("https://c.example.com/cb"),
        json!([1]),
        json!(six),
        json!([long]),
        json!(["http://client.example.com/cb"]),
        json!(["http://localhost.evil.example/cb"]),
        json!(["http://localhost@evil.example/cb"]),
        json!(["https://user@client.example.com/cb"]),
        json!(["https://client.example.com/cb#frag"]),
        json!(["myapp://callback"]),
        json!(["/relative"]),
    ] {
        assert_rejected(
            &app,
            json!({ "redirect_uris": uris }),
            "invalid_redirect_uri",
        )
        .await;
    }
    assert_rejected(&app, json!({}), "invalid_redirect_uri").await;

    let res = send(&app, register_raw("not json")).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(store.oauth_count_clients("dcr").await.unwrap(), 0);
}

#[tokio::test]
async fn register_rejects_oversized_body() {
    let (app, _) = app_with_store(Some(oauth()));
    let mut body = good_registration();
    body["padding"] = json!("x".repeat(17 * 1024));
    let res = send(&app, register_req(&body)).await;
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(json_body(res).await["error"], "invalid_client_metadata");
}

#[tokio::test]
async fn register_is_rate_limited() {
    let (app, _) = app_with_store(Some(oauth()));
    for i in 0..20 {
        let res = send(&app, register_req(&good_registration())).await;
        assert_eq!(res.status(), StatusCode::CREATED, "request {i}");
    }
    let res = send(&app, register_req(&good_registration())).await;
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(json_body(res).await["error"], "temporarily_unavailable");
}

#[tokio::test]
async fn register_stops_at_stored_client_cap() {
    let (app, store) = app_with_store(Some(oauth()));
    let now = chrono::Utc::now();
    for i in 0..1000 {
        store
            .oauth_upsert_client(
                &NewOAuthClient {
                    client_id: format!("dcr_seed{i}"),
                    kind: "dcr".into(),
                    client_name: "seed".into(),
                    redirect_uris_json: r#"["http://127.0.0.1/cb"]"#.into(),
                    metadata_json: "{}".into(),
                    cache_expires_at: None,
                },
                now,
            )
            .await
            .unwrap();
    }
    let res = send(&app, register_req(&good_registration())).await;
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json_body(res).await["error"], "temporarily_unavailable");
    assert_eq!(store.oauth_count_clients("dcr").await.unwrap(), 1000);
}
