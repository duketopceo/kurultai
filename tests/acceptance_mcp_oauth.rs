//! Acceptance tests: MCP OAuth discovery and the `/mcp` 401 challenge, client
//! registration, consent, tokens and bearer validation.
//! In-process router, real SQLite store.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use kurultai::daemon::DaemonStatus;
use kurultai::embed::NullEmbedder;
use kurultai::hashutil::sha256_hex;
use kurultai::http::{build_app_with_mcp, HubAuth, HubGate, OAuthConfig};
use kurultai::mcp::brain::BrainService;
use kurultai::rerank::NullReranker;
use kurultai::store::{NewOAuthClient, NewOAuthCode, NewOAuthTokens, SqliteVecStore, Store};
use kurultai::synthesize::ExtractiveSynthesizer;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::SocketAddr;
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
    get_at("/mcp/sse", bearer)
}

fn mcp_get(bearer: Option<&str>) -> Request<Body> {
    get_at("/mcp", bearer)
}

fn get_at(path: &str, bearer: Option<&str>) -> Request<Body> {
    let mut b = Request::get(path);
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
    let missing = format!("Bearer resource_metadata=\"{PR_METADATA}\"");
    let invalid = invalid_token_challenge();

    for (req, expected) in [
        (mcp_post(None), &missing),
        (mcp_post(Some("Bearer not-a-real-token")), &invalid),
        (sse_get(None), &missing),
        (sse_get(Some("Bearer not-a-real-token")), &invalid),
        (mcp_get(None), &missing),
        (mcp_get(Some("Bearer not-a-real-token")), &invalid),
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
    assert_eq!(doc["authorization_response_iss_parameter_supported"], true);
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

// ---- dynamic client registration (RFC 7591) ----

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
    let (app, store) = app_and_store(None, Some(oauth()));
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
    let (app, _) = app_and_store(None, Some(oauth()));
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
    let (app, _) = app_and_store(None, Some(oauth()));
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
    let (app, store) = app_and_store(None, Some(oauth()));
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
        json!(["cursor://anysphere.cursor-mcp/oauth/callback2"]),
        json!(["cursor://anysphere.cursor-mcp/oauth/callback?x=1"]),
        json!(["cursor://evil/oauth/callback"]),
        json!(["Cursor://anysphere.cursor-mcp/oauth/callback"]),
        json!(["vscode://anysphere.cursor-mcp/oauth/callback"]),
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
    let (app, _) = app_and_store(None, Some(oauth()));
    let mut body = good_registration();
    body["padding"] = json!("x".repeat(17 * 1024));
    let res = send(&app, register_req(&body)).await;
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(json_body(res).await["error"], "invalid_client_metadata");
}

#[tokio::test]
async fn register_is_rate_limited() {
    let (app, _) = app_and_store(None, Some(oauth()));
    for i in 0..20 {
        let res = send(&app, register_req(&good_registration())).await;
        assert_eq!(res.status(), StatusCode::CREATED, "request {i}");
    }
    let res = send(&app, register_req(&good_registration())).await;
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    let retry: u64 = res.headers()["retry-after"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=60).contains(&retry), "{retry}");
    assert_eq!(json_body(res).await["error"], "temporarily_unavailable");
}

/// Fill the DCR cap; `dcr_seed0` is the oldest.
async fn fill_client_cap(store: &Arc<dyn Store>, approved: bool) {
    let start = chrono::Utc::now() - chrono::Duration::hours(1);
    for i in 0..1000 {
        let id = format!("dcr_seed{i}");
        let at = start + chrono::Duration::seconds(i);
        store
            .oauth_upsert_client(
                &NewOAuthClient {
                    client_id: id.clone(),
                    kind: "dcr".into(),
                    client_name: "seed".into(),
                    redirect_uris_json: r#"["http://127.0.0.1/cb"]"#.into(),
                    metadata_json: "{}".into(),
                    cache_expires_at: None,
                },
                at,
            )
            .await
            .unwrap();
        if approved {
            store.oauth_mark_client_approved(&id, at).await.unwrap();
        }
    }
}

async fn known(store: &Arc<dyn Store>, id: &str) -> bool {
    store.oauth_get_client(id).await.unwrap().is_some()
}

#[tokio::test]
async fn register_at_cap_evicts_the_oldest_unapproved_client() {
    let (app, store) = app_and_store(None, Some(oauth()));
    fill_client_cap(&store, false).await;
    // The very oldest is approved, so it must survive.
    store
        .oauth_mark_client_approved("dcr_seed0", chrono::Utc::now())
        .await
        .unwrap();
    let res = send(&app, register_req(&good_registration())).await;
    assert_eq!(res.status(), StatusCode::CREATED);
    assert!(known(&store, "dcr_seed0").await);
    assert!(!known(&store, "dcr_seed1").await);
    assert!(known(&store, "dcr_seed2").await);
    assert_eq!(store.oauth_count_clients("dcr").await.unwrap(), 1000);
}

#[tokio::test]
async fn register_stops_when_every_stored_client_is_approved() {
    let (app, store) = app_and_store(None, Some(oauth()));
    fill_client_cap(&store, true).await;
    let res = send(&app, register_req(&good_registration())).await;
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(res.headers()["retry-after"], "60");
    assert_eq!(json_body(res).await["error"], "temporarily_unavailable");
    assert_eq!(store.oauth_count_clients("dcr").await.unwrap(), 1000);
}

// ---- authorize and consent ----

const APP_HOST: &str = "app.example.test";
const REMOTE_CB: &str = "https://client.example.com/cb";
const LOOPBACK_CB: &str = "http://127.0.0.1:54321/callback";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

async fn seed_client(store: &Arc<dyn Store>, id: &str, name: &str, redirect: &str) {
    store
        .oauth_upsert_client(
            &NewOAuthClient {
                client_id: id.into(),
                kind: "dcr".into(),
                client_name: name.into(),
                redirect_uris_json: json!([redirect]).to_string(),
                metadata_json: "{}".into(),
                cache_expires_at: None,
            },
            chrono::Utc::now(),
        )
        .await
        .unwrap();
}

/// Attach the peer address the server would see for a direct loopback caller.
fn from_loopback(mut req: Request<Body>) -> Request<Body> {
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40000))));
    req
}

fn auth_params(client_id: &str, redirect: &str) -> Vec<(&'static str, String)> {
    vec![
        ("response_type", "code".into()),
        ("client_id", client_id.into()),
        ("redirect_uri", redirect.into()),
        ("code_challenge", CHALLENGE.into()),
        ("code_challenge_method", "S256".into()),
        ("resource", format!("{ISSUER}/mcp")),
        ("state", "st&ate 1".into()),
    ]
}

fn set(params: &mut Vec<(&'static str, String)>, key: &'static str, value: Option<&str>) {
    params.retain(|(k, _)| *k != key);
    if let Some(v) = value {
        params.push((key, v.into()));
    }
}

fn authorize_uri(params: &[(&str, String)]) -> String {
    let mut url = reqwest::Url::parse("http://x.test/oauth/authorize").unwrap();
    url.query_pairs_mut().extend_pairs(params);
    format!("/oauth/authorize?{}", url.query().unwrap())
}

fn get_authorize(params: &[(&str, String)]) -> Request<Body> {
    from_loopback(
        Request::get(authorize_uri(params))
            .header("host", APP_HOST)
            .body(Body::empty())
            .unwrap(),
    )
}

fn form_body(fields: &[(&str, &str)]) -> String {
    let mut url = reqwest::Url::parse("http://x.test/").unwrap();
    url.query_pairs_mut().extend_pairs(fields);
    url.query().unwrap_or_default().to_string()
}

fn post_authorize_from(origin: &str, fields: &[(&str, &str)]) -> Request<Body> {
    from_loopback(
        Request::post("/oauth/authorize")
            .header("host", APP_HOST)
            .header("origin", origin)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(form_body(fields)))
            .unwrap(),
    )
}

fn post_authorize(fields: &[(&str, &str)]) -> Request<Body> {
    post_authorize_from(PUBLIC, fields)
}

async fn text_body(res: axum::response::Response) -> String {
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// Value of the `value="..."` attribute on the input named `name`.
fn input_value(html: &str, name: &str) -> Option<String> {
    let tag = html
        .split("<input")
        .skip(1)
        .map(|t| t.split('>').next().unwrap_or_default())
        .find(|t| t.contains(&format!("name=\"{name}\"")))?;
    let value = tag.split("value=\"").nth(1)?;
    Some(value.split('"').next()?.to_string())
}

fn assert_guard_headers(res: &axum::response::Response) {
    let h = res.headers();
    let csp = h["content-security-policy"].to_str().unwrap();
    assert!(csp.contains("frame-ancestors 'none'"), "{csp}");
    assert!(csp.contains("default-src 'none'"), "{csp}");
    assert!(csp.contains("form-action 'self'"), "{csp}");
    assert_eq!(h["x-frame-options"], "DENY");
    assert_eq!(h["cache-control"], "no-store");
}

async fn assert_error_page(res: axum::response::Response, status: StatusCode) -> String {
    assert_eq!(res.status(), status);
    assert!(res.headers().get("location").is_none());
    assert_guard_headers(&res);
    let html = text_body(res).await;
    assert!(input_value(&html, "nonce").is_none(), "{html}");
    html
}

/// The query parameters of a 302 back to `redirect`.
fn redirect_params(res: &axum::response::Response, redirect: &str) -> HashMap<String, String> {
    assert_eq!(res.status(), StatusCode::FOUND);
    assert_guard_headers(res);
    let location = res.headers()["location"].to_str().unwrap();
    assert!(location.starts_with(redirect), "{location}");
    reqwest::Url::parse(location)
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

async fn consent(app: &axum::Router, client_id: &str, redirect: &str) -> String {
    let res = send(app, get_authorize(&auth_params(client_id, redirect))).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_guard_headers(&res);
    text_body(res).await
}

async fn submit(
    app: &axum::Router,
    html: &str,
    action: &str,
    codename: &str,
) -> axum::response::Response {
    let nonce = input_value(html, "nonce").expect("nonce field");
    let mut fields = vec![
        ("nonce", nonce.as_str()),
        ("action", action),
        ("codename", codename),
    ];
    let confirm = input_value(html, "confirm_existing");
    if let Some(c) = confirm.as_deref() {
        fields.push(("confirm_existing", c));
    }
    send(app, post_authorize(&fields)).await
}

/// The seat of `client_id` when approved by the loopback approver.
fn seat_of(client_id: &str) -> String {
    format!(
        "oauth-{}",
        &sha256_hex(&format!("{client_id}\nloopback"))[..16]
    )
}

async fn codenames(store: &Arc<dyn Store>) -> Vec<String> {
    let mut names: Vec<String> = store
        .list_agents()
        .await
        .unwrap()
        .into_iter()
        .map(|a| a.codename)
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn consent_page_shows_client_details_and_headers() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_client(&store, "dcr_a", "Claude Code", LOOPBACK_CB).await;
    let res = send(&app, get_authorize(&auth_params("dcr_a", LOOPBACK_CB))).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_guard_headers(&res);
    assert_eq!(res.headers()["referrer-policy"], "same-origin");
    let csp = res.headers()["content-security-policy"].to_str().unwrap();
    assert!(csp.contains("http://127.0.0.1:54321"), "{csp}");
    let html = text_body(res).await;
    for needle in [
        "Claude Code",
        "Unverified, self-registered",
        LOOPBACK_CB,
        "this app runs on your computer; only approve if you just started this connection",
        "read and write access",
        "Signed in as",
        "loopback",
        ">Approve<",
        ">Deny<",
    ] {
        assert!(html.contains(needle), "missing {needle}: {html}");
    }
    assert!(!html.contains("anyone can register this name"));
    assert_eq!(
        input_value(&html, "codename").as_deref(),
        Some("claude-code")
    );
    assert_eq!(input_value(&html, "nonce").unwrap().len(), 64);
}

#[tokio::test]
async fn unverified_remote_client_gets_stronger_warning_and_escaping() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_client(&store, "dcr_x", "<script>", REMOTE_CB).await;
    let html = consent(&app, "dcr_x", REMOTE_CB).await;
    assert!(
        html.contains(
            "anyone can register this name; only approve if you recognize client.example.com"
        ),
        "{html}"
    );
    assert!(!html.contains("this app runs on your computer"));
    assert!(html.contains("&lt;script&gt;"));
    assert!(!html.contains("<script>"));
    assert_eq!(input_value(&html, "codename").as_deref(), Some("script"));
}

#[tokio::test]
async fn default_codename_skips_existing_agents() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_client(&store, "dcr_a", "Claude Code", LOOPBACK_CB).await;
    store
        .issue_agent_seat_token("Claude-Code", "laptop", "test")
        .await
        .unwrap();
    let html = consent(&app, "dcr_a", LOOPBACK_CB).await;
    assert_eq!(
        input_value(&html, "codename").as_deref(),
        Some("claude-code-2")
    );
}

#[tokio::test]
async fn api_host_is_refused() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_client(&store, "dcr_a", "Claude Code", LOOPBACK_CB).await;
    for host in [Some("api.example.test"), None] {
        let mut b = Request::get(authorize_uri(&auth_params("dcr_a", LOOPBACK_CB)));
        if let Some(h) = host {
            b = b.header("host", h);
        }
        let res = send(&app, from_loopback(b.body(Body::empty()).unwrap())).await;
        assert_error_page(res, StatusCode::BAD_REQUEST).await;
    }
    let html = consent(&app, "dcr_a", LOOPBACK_CB).await;
    let nonce = input_value(&html, "nonce").unwrap();
    let mut req = post_authorize(&[("nonce", &nonce), ("action", "deny")]);
    req.headers_mut()
        .insert("host", "api.example.test".parse().unwrap());
    assert_error_page(send(&app, req).await, StatusCode::BAD_REQUEST).await;
}

#[tokio::test]
async fn non_loopback_or_proxied_caller_gets_error_page() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_client(&store, "dcr_a", "Claude Code", LOOPBACK_CB).await;
    let uri = authorize_uri(&auth_params("dcr_a", LOOPBACK_CB));

    let no_peer = Request::get(&uri)
        .header("host", APP_HOST)
        .body(Body::empty())
        .unwrap();
    assert_error_page(send(&app, no_peer).await, StatusCode::UNAUTHORIZED).await;

    for (name, value) in [
        ("x-forwarded-for", "203.0.113.9"),
        ("cf-connecting-ip", "203.0.113.9"),
    ] {
        let mut req = get_authorize(&auth_params("dcr_a", LOOPBACK_CB));
        req.headers_mut().insert(name, value.parse().unwrap());
        assert_error_page(send(&app, req).await, StatusCode::UNAUTHORIZED).await;
    }

    // A claimed email or a bearer token never stands in for an identity.
    let claimed = Request::get(&uri)
        .header("host", APP_HOST)
        .header("cf-access-user-email", "owner@example.test")
        .header("authorization", "Bearer anything")
        .body(Body::empty())
        .unwrap();
    assert_error_page(send(&app, claimed).await, StatusCode::UNAUTHORIZED).await;
}

#[tokio::test]
async fn hub_auth_mode_without_access_refuses_even_with_a_key() {
    let brain = brain();
    let store = brain.store();
    seed_client(&store, "dcr_a", "Claude Code", LOOPBACK_CB).await;
    let hub = HubGate {
        auth: HubAuth::ApiKey,
        api_keys: vec!["hub-key".into()],
        ..HubGate::default()
    };
    let app = build_app_with_mcp(
        brain,
        Arc::new(DaemonStatus::default()),
        hub,
        None,
        Some(oauth()),
    );
    let mut req = get_authorize(&auth_params("dcr_a", LOOPBACK_CB));
    req.headers_mut()
        .insert("authorization", "Bearer hub-key".parse().unwrap());
    assert_error_page(send(&app, req).await, StatusCode::FORBIDDEN).await;
}

#[tokio::test]
async fn unknown_client_or_unregistered_redirect_never_redirects() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_client(&store, "dcr_a", "Claude Code", REMOTE_CB).await;

    let unknown = get_authorize(&auth_params("dcr_nope", REMOTE_CB));
    assert_error_page(send(&app, unknown).await, StatusCode::BAD_REQUEST).await;

    for bad in [
        "https://evil.example.com/cb",
        "https://client.example.com/cb/x",
        LOOPBACK_CB,
    ] {
        let req = get_authorize(&auth_params("dcr_a", bad));
        assert_error_page(send(&app, req).await, StatusCode::BAD_REQUEST).await;
    }
    for key in ["client_id", "redirect_uri"] {
        let mut params = auth_params("dcr_a", REMOTE_CB);
        set(&mut params, key, None);
        let req = get_authorize(&params);
        assert_error_page(send(&app, req).await, StatusCode::BAD_REQUEST).await;
    }
}

#[tokio::test]
async fn bad_oauth_params_redirect_with_error_and_state() {
    let (app, store) = app_and_store(None, Some(oauth()));
    let redirect = "http://127.0.0.1:54321/callback?keep=1";
    seed_client(&store, "dcr_a", "Claude Code", redirect).await;
    let cases: [(&'static str, Option<&str>, &str); 8] = [
        ("response_type", Some("token"), "unsupported_response_type"),
        ("response_type", None, "unsupported_response_type"),
        ("code_challenge", None, "invalid_request"),
        ("code_challenge_method", Some("plain"), "invalid_request"),
        ("code_challenge_method", None, "invalid_request"),
        (
            "resource",
            Some("https://app.example.test/mcp"),
            "invalid_target",
        ),
        (
            "resource",
            Some("https://api.example.test"),
            "invalid_target",
        ),
        ("resource", None, "invalid_target"),
    ];
    for (key, value, error) in cases {
        let mut params = auth_params("dcr_a", redirect);
        set(&mut params, key, value);
        let res = send(&app, get_authorize(&params)).await;
        let q = redirect_params(&res, redirect);
        assert_eq!(q["error"], error, "{key}={value:?}");
        assert!(!q["error_description"].is_empty());
        assert_eq!(q["state"], "st&ate 1");
        assert_eq!(q["iss"], ISSUER);
        assert_eq!(q["keep"], "1");
        assert!(!q.contains_key("code"));
    }

    let mut params = auth_params("dcr_a", redirect);
    set(
        &mut params,
        "resource",
        Some("https://api.example.test/mcp/"),
    );
    let res = send(&app, get_authorize(&params)).await;
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn deny_redirects_access_denied_and_issues_nothing() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_client(&store, "dcr_a", "Claude Code", LOOPBACK_CB).await;
    let html = consent(&app, "dcr_a", LOOPBACK_CB).await;
    let res = submit(&app, &html, "deny", "claude-code").await;
    let q = redirect_params(&res, LOOPBACK_CB);
    assert_eq!(q["error"], "access_denied");
    assert_eq!(q["state"], "st&ate 1");
    assert_eq!(q["iss"], ISSUER);
    assert!(!q.contains_key("code"));
    assert!(codenames(&store).await.is_empty());
}

#[tokio::test]
async fn approve_issues_seat_and_bound_code() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_client(&store, "dcr_a", "Claude Code", LOOPBACK_CB).await;
    let html = consent(&app, "dcr_a", LOOPBACK_CB).await;
    let res = submit(&app, &html, "approve", " Claude-Code ").await;
    let q = redirect_params(&res, LOOPBACK_CB);
    assert_eq!(q["state"], "st&ate 1");
    assert_eq!(q["iss"], ISSUER);
    assert_eq!(q["code"].len(), 64);
    assert!(!q.contains_key("error"));

    let code = store
        .oauth_take_code(&sha256_hex(&q["code"]), chrono::Utc::now())
        .await
        .unwrap()
        .expect("code stored by hash");
    assert_eq!(code.client_id, "dcr_a");
    assert_eq!(code.redirect_uri, LOOPBACK_CB);
    assert_eq!(code.code_challenge, CHALLENGE);
    assert_eq!(code.resource, format!("{ISSUER}/mcp"));
    assert_eq!(code.instance_id, seat_of("dcr_a"));
    let agents = store.list_agents().await.unwrap();
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].codename, "claude-code");
    assert_eq!(code.agent_id, agents[0].id);

    let client = store.oauth_get_client("dcr_a").await.unwrap().unwrap();
    assert!(client.approved_at.is_some());
    assert_eq!(
        store
            .revoke_agent("claude-code", Some(&seat_of("dcr_a")))
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn reserved_or_invalid_codename_rerenders_without_code() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_client(&store, "dcr_a", "luke", REMOTE_CB).await;
    let mut html = consent(&app, "dcr_a", REMOTE_CB).await;
    assert_eq!(input_value(&html, "codename").as_deref(), Some("agent"));
    for bad in ["luke", "LUKE", "bad name", ""] {
        let nonce = input_value(&html, "nonce").unwrap();
        let res = submit(&app, &html, "approve", bad).await;
        assert_eq!(res.status(), StatusCode::OK, "{bad:?}");
        assert!(res.headers().get("location").is_none());
        html = text_body(res).await;
        assert!(html.contains("codename"), "{html}");
        assert!(html.contains("class=\"error\""), "{html}");
        assert_ne!(input_value(&html, "nonce").unwrap(), nonce);
    }
    assert!(codenames(&store).await.is_empty());
}

#[tokio::test]
async fn joining_existing_agent_needs_confirmation() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_client(&store, "dcr_a", "Claude Code", LOOPBACK_CB).await;
    store
        .issue_agent_seat_token("hermes", "default", "test")
        .await
        .unwrap();
    let html = consent(&app, "dcr_a", LOOPBACK_CB).await;
    let res = submit(&app, &html, "approve", "hermes").await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.headers().get("location").is_none());
    let html = text_body(res).await;
    assert!(
        html.contains("hermes already exists — this client will share its identity and history. Approve again to confirm."),
        "{html}"
    );
    assert_eq!(
        input_value(&html, "confirm_existing").as_deref(),
        Some("hermes")
    );
    assert_eq!(input_value(&html, "codename").as_deref(), Some("hermes"));
    let res = submit(&app, &html, "approve", "hermes").await;
    assert!(redirect_params(&res, LOOPBACK_CB).contains_key("code"));
    assert_eq!(codenames(&store).await, ["hermes"]);
}

#[tokio::test]
async fn nonce_is_single_use_and_origin_checked() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_client(&store, "dcr_a", "Claude Code", LOOPBACK_CB).await;
    let html = consent(&app, "dcr_a", LOOPBACK_CB).await;
    let nonce = input_value(&html, "nonce").unwrap();
    let fields = [
        ("nonce", nonce.as_str()),
        ("action", "approve"),
        ("codename", "claude-code"),
    ];

    for origin in ["https://evil.example.com", "null"] {
        let res = send(&app, post_authorize_from(origin, &fields)).await;
        assert_error_page(res, StatusCode::FORBIDDEN).await;
    }
    assert!(codenames(&store).await.is_empty());

    let res = send(&app, post_authorize(&fields)).await;
    assert_eq!(res.status(), StatusCode::FOUND);
    let res = send(&app, post_authorize(&fields)).await;
    assert_error_page(res, StatusCode::BAD_REQUEST).await;

    for fields in [
        vec![("nonce", "00"), ("action", "approve"), ("codename", "x")],
        vec![("action", "approve"), ("codename", "x")],
    ] {
        let res = send(&app, post_authorize(&fields)).await;
        assert_error_page(res, StatusCode::BAD_REQUEST).await;
    }
    assert_eq!(codenames(&store).await, ["claude-code"]);
}

#[tokio::test]
async fn posted_oauth_params_are_ignored() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_client(&store, "dcr_a", "Claude Code", LOOPBACK_CB).await;
    let html = consent(&app, "dcr_a", LOOPBACK_CB).await;
    let nonce = input_value(&html, "nonce").unwrap();
    let res = send(
        &app,
        post_authorize(&[
            ("nonce", &nonce),
            ("action", "approve"),
            ("codename", "claude-code"),
            ("redirect_uri", "https://evil.example.com/cb"),
            ("client_id", "dcr_evil"),
            ("state", "forged"),
            ("resource", "https://evil.example.com/mcp"),
            ("code_challenge", "forged"),
        ]),
    )
    .await;
    let q = redirect_params(&res, LOOPBACK_CB);
    assert_eq!(q["state"], "st&ate 1");
    let code = store
        .oauth_take_code(&sha256_hex(&q["code"]), chrono::Utc::now())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(code.client_id, "dcr_a");
    assert_eq!(code.redirect_uri, LOOPBACK_CB);
    assert_eq!(code.code_challenge, CHALLENGE);
    assert_eq!(code.resource, format!("{ISSUER}/mcp"));
}

#[tokio::test]
async fn revoked_client_is_told_and_reenabled_on_approve() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_client(&store, "dcr_a", "Claude Code", LOOPBACK_CB).await;
    let html = consent(&app, "dcr_a", LOOPBACK_CB).await;
    assert!(!html.contains("approving re-enables it"));
    let res = submit(&app, &html, "approve", "claude-code").await;
    assert_eq!(res.status(), StatusCode::FOUND);
    let seat = seat_of("dcr_a");
    assert_eq!(
        store
            .revoke_agent("claude-code", Some(&seat))
            .await
            .unwrap(),
        1
    );

    let html = consent(&app, "dcr_a", LOOPBACK_CB).await;
    assert!(html.contains("approving re-enables it"), "{html}");
    assert_eq!(
        input_value(&html, "codename").as_deref(),
        Some("claude-code")
    );
    let res = submit(&app, &html, "approve", "claude-code").await;
    assert!(redirect_params(&res, LOOPBACK_CB).contains_key("code"));
    assert_eq!(
        store
            .revoke_agent("claude-code", Some(&seat))
            .await
            .unwrap(),
        1,
        "seat is active again"
    );
}

#[tokio::test]
async fn returning_client_is_not_asked_to_confirm_its_own_codename() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_client(&store, "dcr_a", "Claude Code", LOOPBACK_CB).await;
    for _ in 0..2 {
        let html = consent(&app, "dcr_a", LOOPBACK_CB).await;
        let res = submit(&app, &html, "approve", "claude-code").await;
        assert!(redirect_params(&res, LOOPBACK_CB).contains_key("code"));
    }
    assert_eq!(codenames(&store).await, ["claude-code"]);
}

const CURSOR_CB: &str = "cursor://anysphere.cursor-mcp/oauth/callback";

#[tokio::test]
async fn cursor_redirect_registers_and_completes_authorization() {
    let (app, _) = app_and_store(None, Some(oauth()));
    let res = send(
        &app,
        register_req(&json!({"client_name": "Cursor", "redirect_uris": [CURSOR_CB]})),
    )
    .await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let client_id = json_body(res).await["client_id"]
        .as_str()
        .unwrap()
        .to_string();

    let res = send(&app, get_authorize(&auth_params(&client_id, CURSOR_CB))).await;
    assert_eq!(res.status(), StatusCode::OK);
    let csp = res.headers()["content-security-policy"].to_str().unwrap();
    assert!(csp.ends_with("form-action 'self' cursor:"), "{csp}");
    let html = text_body(res).await;
    assert!(html.contains("this app runs on your computer"), "{html}");
    assert!(!html.contains("anyone can register this name"), "{html}");

    let res = submit(&app, &html, "approve", "cursor").await;
    let q = redirect_params(&res, CURSOR_CB);
    assert_eq!(q["code"].len(), 64);
    assert_eq!(q["state"], "st&ate 1");
    assert_eq!(q["iss"], ISSUER);
}

#[tokio::test]
async fn unverified_remote_client_gets_an_error_page_for_bad_params() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_client(&store, "dcr_a", "Claude Code", REMOTE_CB).await;
    let mut params = auth_params("dcr_a", REMOTE_CB);
    set(&mut params, "response_type", Some("token"));
    let res = send(&app, get_authorize(&params)).await;
    assert_error_page(res, StatusCode::BAD_REQUEST).await;
}

const CIMD_ID: &str = "https://client.example.com/meta.json";

/// A CIMD client whose cached document is still fresh, so nothing is fetched.
async fn seed_cimd(store: &Arc<dyn Store>, redirect: &str) {
    let now = chrono::Utc::now();
    store
        .oauth_upsert_client(
            &NewOAuthClient {
                client_id: CIMD_ID.into(),
                kind: "cimd".into(),
                client_name: "Claude Code".into(),
                redirect_uris_json: json!([redirect]).to_string(),
                metadata_json: "{}".into(),
                cache_expires_at: Some(now + chrono::Duration::hours(1)),
            },
            now,
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn verified_remote_client_still_redirects_bad_params() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_cimd(&store, REMOTE_CB).await;
    let mut params = auth_params(CIMD_ID, REMOTE_CB);
    set(&mut params, "response_type", Some("token"));
    let res = send(&app, get_authorize(&params)).await;
    let q = redirect_params(&res, REMOTE_CB);
    assert_eq!(q["error"], "unsupported_response_type");
}

#[tokio::test]
async fn cimd_client_signs_in_end_to_end_and_calls_mcp() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_cimd(&store, LOOPBACK_CB).await;
    let html = consent(&app, CIMD_ID, LOOPBACK_CB).await;
    assert!(
        html.contains("Verified (CIMD: https://client.example.com)"),
        "{html}"
    );
    let code = approve(&app, CIMD_ID).await;
    let (access, _) = tokens(&app, &code_fields(CIMD_ID, &code)).await;
    assert!(tool_names(&app, &access)
        .await
        .contains(&"remember".to_string()));
}

#[tokio::test]
async fn unauthenticated_authorize_never_resolves_the_client() {
    let (app, _) = app_and_store(None, Some(oauth()));
    // Resolving this unknown URL client would fetch it and answer 400.
    let params = auth_params("https://unknown.invalid/meta.json", REMOTE_CB);
    let req = Request::get(authorize_uri(&params))
        .header("host", APP_HOST)
        .body(Body::empty())
        .unwrap();
    assert_error_page(send(&app, req).await, StatusCode::UNAUTHORIZED).await;
}

// ---- token endpoint ----

const VERIFIER: &str = "kurultai-test-verifier-0123456789-ABCDEFG.~_";
const VERIFIER_CHALLENGE: &str = "eTDwXs_bzuqXC2zPJYNH-cQ73ST7mCPfgeZN3Yau6Q4";

fn token_req(fields: &[(&str, &str)]) -> Request<Body> {
    Request::post("/oauth/token")
        .header("host", "api.example.test")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(form_body(fields)))
        .unwrap()
}

fn assert_no_store(res: &axum::response::Response) {
    assert_eq!(res.headers()["cache-control"], "no-store");
    assert_eq!(res.headers()["pragma"], "no-cache");
}

async fn assert_token_error(
    app: &axum::Router,
    req: Request<Body>,
    status: StatusCode,
    error: &str,
) {
    let res = send(app, req).await;
    assert_eq!(res.status(), status, "{error}");
    assert_no_store(&res);
    let doc = json_body(res).await;
    assert_eq!(doc["error"], error, "{doc}");
    assert!(doc["error_description"].is_string(), "{doc}");
    assert!(doc.get("access_token").is_none());
}

async fn assert_bad_grant(app: &axum::Router, fields: &[(&str, &str)]) {
    assert_token_error(
        app,
        token_req(fields),
        StatusCode::BAD_REQUEST,
        "invalid_grant",
    )
    .await;
}

/// Register over DCR and approve in the browser flow; returns `(client_id, code)`.
async fn register_and_approve(app: &axum::Router) -> (String, String) {
    let res = send(app, register_req(&good_registration())).await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let client_id = json_body(res).await["client_id"]
        .as_str()
        .unwrap()
        .to_string();
    let code = approve(app, &client_id).await;
    (client_id, code)
}

async fn approve(app: &axum::Router, client_id: &str) -> String {
    let mut params = auth_params(client_id, LOOPBACK_CB);
    set(&mut params, "code_challenge", Some(VERIFIER_CHALLENGE));
    let res = send(app, get_authorize(&params)).await;
    assert_eq!(res.status(), StatusCode::OK);
    let mut html = text_body(res).await;
    let codename = input_value(&html, "codename").unwrap();
    let mut res = submit(app, &html, "approve", &codename).await;
    // Joining an existing agent asks for a second confirmation.
    if res.status() == StatusCode::OK {
        html = text_body(res).await;
        res = submit(app, &html, "approve", &codename).await;
    }
    redirect_params(&res, LOOPBACK_CB)["code"].clone()
}

fn code_fields<'a>(client_id: &'a str, code: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", LOOPBACK_CB),
        ("client_id", client_id),
        ("code_verifier", VERIFIER),
    ]
}

fn refresh_fields<'a>(client_id: &'a str, refresh: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh),
        ("client_id", client_id),
    ]
}

fn replace<'a>(fields: &mut Vec<(&'a str, &'a str)>, key: &'a str, value: Option<&'a str>) {
    fields.retain(|(k, _)| *k != key);
    if let Some(v) = value {
        fields.push((key, v));
    }
}

/// A successful token response as `(access_token, refresh_token)`.
async fn tokens(app: &axum::Router, fields: &[(&str, &str)]) -> (String, String) {
    let res = send(app, token_req(fields)).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_no_store(&res);
    let doc = json_body(res).await;
    assert_eq!(doc["token_type"], "Bearer");
    assert_eq!(doc["expires_in"], 86400);
    assert!(doc.get("scope").is_none());
    let access = doc["access_token"].as_str().unwrap().to_string();
    let refresh = doc["refresh_token"].as_str().unwrap().to_string();
    assert_eq!(access.len(), 64);
    assert_eq!(refresh.len(), 64);
    assert_ne!(access, refresh);
    (access, refresh)
}

async fn resolves(store: &Arc<dyn Store>, access: &str) -> bool {
    store
        .resolve_oauth_access(&sha256_hex(access), chrono::Utc::now())
        .await
        .unwrap()
        .is_some()
}

#[tokio::test]
async fn code_exchange_issues_a_working_token_pair() {
    let (app, store) = app_and_store(None, Some(oauth()));
    let (client_id, code) = register_and_approve(&app).await;
    let (access, _) = tokens(&app, &code_fields(&client_id, &code)).await;
    let grant = store
        .resolve_oauth_access(&sha256_hex(&access), chrono::Utc::now())
        .await
        .unwrap()
        .expect("access token resolves");
    assert_eq!(grant.codename, "claude-code");
    assert_eq!(grant.client_id, client_id);
    assert_eq!(grant.resource, format!("{ISSUER}/mcp"));
}

#[tokio::test]
async fn code_exchange_accepts_matching_resource_with_trailing_slash() {
    let (app, _) = app_and_store(None, Some(oauth()));
    let (client_id, code) = register_and_approve(&app).await;
    let resource = format!("{ISSUER}/mcp/");
    let mut fields = code_fields(&client_id, &code);
    fields.push(("resource", &resource));
    tokens(&app, &fields).await;
}

#[tokio::test]
async fn reused_code_is_invalid_grant() {
    let (app, _) = app_and_store(None, Some(oauth()));
    let (client_id, code) = register_and_approve(&app).await;
    tokens(&app, &code_fields(&client_id, &code)).await;
    assert_bad_grant(&app, &code_fields(&client_id, &code)).await;
}

#[tokio::test]
async fn any_binding_mismatch_is_invalid_grant_and_burns_the_code() {
    let (app, _) = app_and_store(None, Some(oauth()));
    let (client_id, first) = register_and_approve(&app).await;
    let wrong_verifier = "x".repeat(43);
    let cases: [(&str, &str); 5] = [
        ("code_verifier", &wrong_verifier),
        ("redirect_uri", "http://127.0.0.1:1/callback"),
        ("redirect_uri", "http://127.0.0.1:54321/callback/"),
        ("client_id", "dcr_someone_else"),
        ("resource", "https://app.example.test/mcp"),
    ];
    let mut code = first;
    for (key, value) in cases {
        let mut fields = code_fields(&client_id, &code);
        replace(&mut fields, key, Some(value));
        assert_bad_grant(&app, &fields).await;
        // The correct retry fails too: the code is gone.
        assert_bad_grant(&app, &code_fields(&client_id, &code)).await;
        code = approve(&app, &client_id).await;
    }
    assert_bad_grant(&app, &code_fields(&client_id, &"0".repeat(64))).await;
}

#[tokio::test]
async fn expired_code_is_invalid_grant() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_client(&store, "dcr_a", "Claude Code", LOOPBACK_CB).await;
    let (agent, _) = store
        .issue_agent_seat_token("claude-code", &seat_of("dcr_a"), "test")
        .await
        .unwrap();
    for (code, age) in [("stale", 61), ("fresh", 0)] {
        store
            .oauth_create_code(
                &NewOAuthCode {
                    code_hash: sha256_hex(code),
                    client_id: "dcr_a".into(),
                    agent_id: agent.id.clone(),
                    instance_id: seat_of("dcr_a"),
                    redirect_uri: LOOPBACK_CB.into(),
                    code_challenge: VERIFIER_CHALLENGE.into(),
                    resource: format!("{ISSUER}/mcp"),
                },
                chrono::Utc::now() - chrono::Duration::seconds(age),
            )
            .await
            .unwrap();
    }
    assert_bad_grant(&app, &code_fields("dcr_a", "stale")).await;
    tokens(&app, &code_fields("dcr_a", "fresh")).await;
}

#[tokio::test]
async fn seat_revoked_before_exchange_is_invalid_grant() {
    let (app, store) = app_and_store(None, Some(oauth()));
    let (client_id, code) = register_and_approve(&app).await;
    store.revoke_agent("claude-code", None).await.unwrap();
    assert_bad_grant(&app, &code_fields(&client_id, &code)).await;
}

#[tokio::test]
async fn refresh_rotates_and_late_replay_revokes_the_family() {
    let (app, store) = app_and_store(None, Some(oauth()));
    let (client_id, code) = register_and_approve(&app).await;
    let (_, r1) = tokens(&app, &code_fields(&client_id, &code)).await;

    // Rotate in the past so the HTTP replay below lands after the grace window.
    let past = chrono::Utc::now() - chrono::Duration::seconds(30);
    store
        .oauth_rotate_refresh(
            &sha256_hex(&r1),
            &client_id,
            &sha256_hex("a2"),
            &sha256_hex("r2"),
            past,
        )
        .await
        .unwrap();
    let (a3, r3) = tokens(&app, &refresh_fields(&client_id, "r2")).await;
    assert!(resolves(&store, &a3).await);

    assert_bad_grant(&app, &refresh_fields(&client_id, &r1)).await;
    assert!(!resolves(&store, &a3).await);
    assert_bad_grant(&app, &refresh_fields(&client_id, &r3)).await;
}

#[tokio::test]
async fn refresh_replay_within_grace_returns_the_same_pair() {
    let (app, store) = app_and_store(None, Some(oauth()));
    let (client_id, code) = register_and_approve(&app).await;
    let (a1, r1) = tokens(&app, &code_fields(&client_id, &code)).await;
    let resource = format!("{ISSUER}/mcp");
    let mut fields = refresh_fields(&client_id, &r1);
    fields.push(("resource", &resource));
    let (a2, r2) = tokens(&app, &fields).await;
    let replay = tokens(&app, &fields).await;
    assert_eq!(replay, (a2.clone(), r2.clone()));
    assert_ne!(r1, r2);
    for access in [&a1, &a2] {
        assert!(resolves(&store, access).await);
    }
    // One live lineage: the successor rotates once.
    let (a3, _) = tokens(&app, &refresh_fields(&client_id, &r2)).await;
    assert!(resolves(&store, &a3).await);
}

#[tokio::test]
async fn refresh_replay_after_the_successor_rotated_revokes_the_family() {
    let (app, store) = app_and_store(None, Some(oauth()));
    let (client_id, code) = register_and_approve(&app).await;
    let (_, r1) = tokens(&app, &code_fields(&client_id, &code)).await;
    let (_, r2) = tokens(&app, &refresh_fields(&client_id, &r1)).await;
    let (a3, r3) = tokens(&app, &refresh_fields(&client_id, &r2)).await;
    assert_bad_grant(&app, &refresh_fields(&client_id, &r1)).await;
    assert!(!resolves(&store, &a3).await);
    assert_bad_grant(&app, &refresh_fields(&client_id, &r3)).await;
}

#[tokio::test]
async fn refresh_replay_under_another_process_key_is_invalid_grant() {
    let brain = brain();
    let store = brain.store();
    let restarted = BrainService::new(
        Arc::clone(&store),
        Arc::new(NullEmbedder::new(4)),
        Arc::new(NullReranker::new()),
        Arc::new(ExtractiveSynthesizer::new()),
    );
    let build = |brain| {
        build_app_with_mcp(
            brain,
            Arc::new(DaemonStatus::default()),
            HubGate::default(),
            None,
            Some(oauth()),
        )
    };
    let (before, after) = (build(brain), build(restarted));
    let (client_id, code) = register_and_approve(&before).await;
    let (_, r1) = tokens(&before, &code_fields(&client_id, &code)).await;
    let (a2, r2) = tokens(&before, &refresh_fields(&client_id, &r1)).await;

    assert_bad_grant(&after, &refresh_fields(&client_id, &r1)).await;
    // Not treated as theft: the issued successor keeps working.
    assert!(resolves(&store, &a2).await);
    tokens(&after, &refresh_fields(&client_id, &r2)).await;
}

#[tokio::test]
async fn refresh_rejects_wrong_client_resource_unknown_and_idle_tokens() {
    let (app, store) = app_and_store(None, Some(oauth()));
    let (client_id, code) = register_and_approve(&app).await;
    let (_, r1) = tokens(&app, &code_fields(&client_id, &code)).await;

    assert_bad_grant(&app, &refresh_fields("dcr_someone_else", &r1)).await;
    let mut fields = refresh_fields(&client_id, &r1);
    fields.push(("resource", "https://app.example.test/mcp"));
    assert_bad_grant(&app, &fields).await;
    assert_bad_grant(&app, &refresh_fields(&client_id, "unknown")).await;
    // None of those consumed the token.
    tokens(&app, &refresh_fields(&client_id, &r1)).await;

    let grant_seat = seat_of(&client_id);
    let (agent, _) = store
        .issue_agent_seat_token("claude-code", &grant_seat, "test")
        .await
        .unwrap();
    store
        .oauth_issue_tokens(
            &NewOAuthTokens {
                client_id: client_id.clone(),
                agent_id: agent.id,
                instance_id: grant_seat,
                resource: format!("{ISSUER}/mcp"),
                access_hash: sha256_hex("idle-access"),
                refresh_hash: sha256_hex("idle-refresh"),
            },
            chrono::Utc::now() - chrono::Duration::days(91),
        )
        .await
        .unwrap();
    assert_bad_grant(&app, &refresh_fields(&client_id, "idle-refresh")).await;
}

#[tokio::test]
async fn token_rejects_missing_malformed_and_unsupported_requests() {
    let (app, _) = app_and_store(None, Some(oauth()));
    let (client_id, code) = register_and_approve(&app).await;
    let bad = StatusCode::BAD_REQUEST;

    for key in [
        "grant_type",
        "code",
        "redirect_uri",
        "client_id",
        "code_verifier",
    ] {
        for value in [None, Some("")] {
            let mut fields = code_fields(&client_id, &code);
            replace(&mut fields, key, value);
            assert_token_error(&app, token_req(&fields), bad, "invalid_request").await;
        }
    }
    for key in ["refresh_token", "client_id"] {
        let mut fields = refresh_fields(&client_id, "r");
        replace(&mut fields, key, None);
        assert_token_error(&app, token_req(&fields), bad, "invalid_request").await;
    }
    let short = "a".repeat(42);
    let long = "a".repeat(129);
    let symbols = format!("{}+", "a".repeat(43));
    for verifier in [&short, &long, &symbols] {
        let mut fields = code_fields(&client_id, &code);
        replace(&mut fields, "code_verifier", Some(verifier));
        assert_token_error(&app, token_req(&fields), bad, "invalid_request").await;
    }
    let mut twice = code_fields(&client_id, &code);
    twice.push(("code", "again"));
    assert_token_error(&app, token_req(&twice), bad, "invalid_request").await;

    let mut fields = code_fields(&client_id, &code);
    replace(&mut fields, "grant_type", Some("client_credentials"));
    assert_token_error(&app, token_req(&fields), bad, "unsupported_grant_type").await;

    let json_req = Request::post("/oauth/token")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "grant_type": "authorization_code" }).to_string(),
        ))
        .unwrap();
    assert_token_error(&app, json_req, bad, "invalid_request").await;

    let padding = "x".repeat(17 * 1024);
    let mut fields = code_fields(&client_id, &code);
    fields.push(("padding", &padding));
    assert_token_error(
        &app,
        token_req(&fields),
        StatusCode::PAYLOAD_TOO_LARGE,
        "invalid_request",
    )
    .await;

    // None of the above reached the code.
    tokens(&app, &code_fields(&client_id, &code)).await;
}

#[tokio::test]
async fn token_refuses_client_authentication() {
    let (app, _) = app_and_store(None, Some(oauth()));
    let (client_id, code) = register_and_approve(&app).await;
    let unauthorized = StatusCode::UNAUTHORIZED;

    let mut req = token_req(&code_fields(&client_id, &code));
    req.headers_mut()
        .insert("authorization", "Basic ZGNyOnM=".parse().unwrap());
    let res = send(&app, req).await;
    assert_eq!(res.status(), unauthorized);
    assert_no_store(&res);
    assert!(challenge(&res).unwrap().starts_with("Basic"));
    assert_eq!(json_body(res).await["error"], "invalid_client");

    let mut fields = code_fields(&client_id, &code);
    fields.push(("client_secret", "s"));
    assert_token_error(&app, token_req(&fields), unauthorized, "invalid_client").await;

    // An empty value counts as omitted.
    let mut fields = code_fields(&client_id, &code);
    fields.push(("client_secret", ""));
    tokens(&app, &fields).await;
}

#[tokio::test]
async fn token_is_not_mounted_without_oauth() {
    let app = app(Some("s3cr3t"), None, HubGate::default());
    let res = send(&app, token_req(&[("grant_type", "refresh_token")])).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

// ---- bearer validation on /mcp ----

fn invalid_token_challenge() -> String {
    format!("Bearer resource_metadata=\"{PR_METADATA}\", error=\"invalid_token\"")
}

fn app_and_store(
    secret: Option<&str>,
    oauth: Option<OAuthConfig>,
) -> (axum::Router, Arc<dyn Store>) {
    let brain = brain();
    let store = brain.store();
    let app = build_app_with_mcp(
        brain,
        Arc::new(DaemonStatus::default()),
        HubGate::default(),
        secret.map(str::to_string),
        oauth,
    );
    (app, store)
}

/// The full browser flow plus code exchange: `(client_id, access, refresh)`.
async fn sign_in(app: &axum::Router) -> (String, String, String) {
    let (client_id, code) = register_and_approve(app).await;
    let (access, refresh) = tokens(app, &code_fields(&client_id, &code)).await;
    (client_id, access, refresh)
}

/// Insert a token pair for a fresh seat directly, bypassing the endpoints.
async fn seed_access(
    store: &Arc<dyn Store>,
    access: &str,
    resource: &str,
    issued: chrono::DateTime<chrono::Utc>,
) {
    seed_client(store, "dcr_seed", "Claude Code", LOOPBACK_CB).await;
    let instance_id = seat_of("dcr_seed");
    let (agent, _) = store
        .issue_agent_seat_token("claude-code", &instance_id, "test")
        .await
        .unwrap();
    store
        .oauth_issue_tokens(
            &NewOAuthTokens {
                client_id: "dcr_seed".into(),
                agent_id: agent.id,
                instance_id,
                resource: resource.into(),
                access_hash: sha256_hex(access),
                refresh_hash: sha256_hex(&format!("{access}-refresh")),
            },
            issued,
        )
        .await
        .unwrap();
}

fn rpc(bearer: &str, method: &str, params: Value) -> Request<Body> {
    Request::post("/mcp")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {bearer}"))
        .body(Body::from(
            json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string(),
        ))
        .unwrap()
}

async fn tool_names(app: &axum::Router, bearer: &str) -> Vec<String> {
    let res = send(app, rpc(bearer, "tools/list", json!({}))).await;
    assert_eq!(res.status(), StatusCode::OK);
    json_body(res).await["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .collect()
}

/// `remember` over POST /mcp; returns the stored atom's `agent_id` as
/// `(metadata, provenance)`.
async fn remember_as(
    app: &axum::Router,
    store: &Arc<dyn Store>,
    bearer: &str,
    title: &str,
) -> (Option<String>, Option<String>) {
    let res = send(
        app,
        rpc(
            bearer,
            "tools/call",
            json!({"name": "remember", "arguments": {
                "title": title,
                "summary": "Bearer validation writes carry the seat codename on the stored atom.",
            }}),
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let doc = json_body(res).await;
    let text = doc["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("remember failed: {doc}"));
    let id = text
        .strip_prefix("remembered atom id=")
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap_or_else(|| panic!("unexpected remember reply: {text}"));
    let atom = store.get(id).await.unwrap().expect("atom stored");
    (
        atom.metadata.get("agent_id").cloned(),
        atom.provenance.agent_id.clone(),
    )
}

/// Both transports answer 401 with the `invalid_token` challenge.
async fn assert_refused(app: &axum::Router, bearer: &str) {
    let header = format!("Bearer {bearer}");
    for req in [
        mcp_post(Some(&header)),
        sse_get(Some(&header)),
        mcp_get(Some(&header)),
    ] {
        let res = send(app, req).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(challenge(&res), Some(invalid_token_challenge()));
    }
}

#[tokio::test]
async fn oauth_access_token_reaches_full_surface_and_stamps_the_codename() {
    let (app, store) = app_and_store(Some("s3cr3t"), Some(oauth()));
    let (_, access, _) = sign_in(&app).await;
    let names = tool_names(&app, &access).await;
    assert!(names.iter().any(|n| n == "search"), "{names:?}");
    assert!(names.iter().any(|n| n == "remember"), "{names:?}");

    let codename = Some("claude-code".to_string());
    assert_eq!(
        remember_as(&app, &store, &access, "Written with OAuth").await,
        (codename.clone(), codename)
    );

    let res = send(&app, sse_get(Some(&format!("Bearer {access}")))).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()["content-type"], "text/event-stream");

    let res = send(&app, mcp_get(Some(&format!("Bearer {access}")))).await;
    assert_eq!(res.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(res.headers()["allow"], "POST");
}

#[tokio::test]
async fn oauth_resource_with_trailing_slash_is_accepted() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_access(
        &store,
        "slash-access",
        &format!("{ISSUER}/mcp/"),
        chrono::Utc::now(),
    )
    .await;
    let names = tool_names(&app, "slash-access").await;
    assert!(names.iter().any(|n| n == "remember"), "{names:?}");
}

#[tokio::test]
async fn expired_oauth_access_token_is_401() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_access(
        &store,
        "old-access",
        &format!("{ISSUER}/mcp"),
        chrono::Utc::now() - chrono::Duration::hours(25),
    )
    .await;
    assert_refused(&app, "old-access").await;
}

#[tokio::test]
async fn wrong_resource_oauth_access_token_is_401() {
    let (app, store) = app_and_store(None, Some(oauth()));
    seed_access(
        &store,
        "other-access",
        &format!("{PUBLIC}/mcp"),
        chrono::Utc::now(),
    )
    .await;
    assert!(resolves(&store, "other-access").await);
    assert_refused(&app, "other-access").await;
}

#[tokio::test]
async fn family_revoked_oauth_access_token_is_401() {
    let (app, store) = app_and_store(None, Some(oauth()));
    let (client_id, access, r1) = sign_in(&app).await;
    tool_names(&app, &access).await;
    // Rotate in the past so the replay below lands after the grace window.
    store
        .oauth_rotate_refresh(
            &sha256_hex(&r1),
            &client_id,
            &sha256_hex("a2"),
            &sha256_hex("r2"),
            chrono::Utc::now() - chrono::Duration::seconds(30),
        )
        .await
        .unwrap();
    assert_bad_grant(&app, &refresh_fields(&client_id, &r1)).await;
    assert_refused(&app, &access).await;
}

#[tokio::test]
async fn seat_revoked_oauth_access_token_is_401() {
    let (app, store) = app_and_store(None, Some(oauth()));
    let (_, access, _) = sign_in(&app).await;
    tool_names(&app, &access).await;
    store.revoke_agent("claude-code", None).await.unwrap();
    assert_refused(&app, &access).await;
}

#[tokio::test]
async fn legacy_seat_token_and_shared_secret_are_unchanged() {
    for cfg in [Some(oauth()), None] {
        let (app, store) = app_and_store(Some("s3cr3t"), cfg);
        let (_, seat) = store
            .issue_agent_seat_token("devin", "laptop", "test")
            .await
            .unwrap();

        let names = tool_names(&app, &seat).await;
        assert!(names.iter().any(|n| n == "remember"), "{names:?}");
        let codename = Some("devin".to_string());
        assert_eq!(
            remember_as(&app, &store, &seat, "Written with a seat token").await,
            (codename.clone(), codename)
        );
        let res = send(&app, sse_get(Some(&format!("Bearer {seat}")))).await;
        assert_eq!(res.status(), StatusCode::OK);

        let names = tool_names(&app, "s3cr3t").await;
        assert!(names.iter().any(|n| n == "search"), "{names:?}");
        assert!(!names.iter().any(|n| n == "remember"), "{names:?}");
    }
}

#[tokio::test]
async fn oauth_off_ignores_oauth_access_tokens() {
    let (app, store) = app_and_store(Some("s3cr3t"), None);
    seed_access(
        &store,
        "dormant-access",
        &format!("{ISSUER}/mcp"),
        chrono::Utc::now(),
    )
    .await;
    let res = send(&app, mcp_post(Some("Bearer dormant-access"))).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert!(challenge(&res).is_none());
}

#[tokio::test]
async fn oauth_lookup_store_error_is_500_and_never_falls_through() {
    let dir = std::env::temp_dir().join(format!("k-mcp-oauth-broken-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("store.db");
    let store: Arc<dyn Store> = Arc::new(SqliteVecStore::open(path.clone(), 4).unwrap());
    let app = build_app_with_mcp(
        BrainService::new(
            store.clone(),
            Arc::new(NullEmbedder::new(4)),
            Arc::new(NullReranker::new()),
            Arc::new(ExtractiveSynthesizer::new()),
        ),
        Arc::new(DaemonStatus::default()),
        HubGate::default(),
        None,
        Some(oauth()),
    );
    let (_, seat) = store
        .issue_agent_seat_token("devin", "laptop", "test")
        .await
        .unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE oauth_tokens")
        .unwrap();
    let res = send(&app, mcp_post(Some(&format!("Bearer {seat}")))).await;
    assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
}
