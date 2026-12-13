use super::*;
use crate::embed::NullEmbedder;
use crate::http::{auth::HubGate, mcp, AppState};
use crate::mcp::BrainService;
use crate::metrics::MetricsRegistry;
use crate::rerank::NullReranker;
use crate::store::{SqliteVecStore, Store};
use crate::synthesize::{ExtractiveSynthesizer, Synthesizer};
use axum::body::Body;
use axum::http::Request;
use serde_json::Value;
use tower::ServiceExt;

const SECRET: &str = "test-mcp-secret";
const API_HOST: &str = "api-work.example.dev";
const REDIRECT: &str = "https://macro.example.dev/mcp/servers/auth/callback";
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";

struct TestApp {
    app: Router,
    store: Arc<SqliteVecStore>,
}

fn test_app_with(oauth_on: bool) -> TestApp {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "k-mcp-oauth-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let store = Arc::new(SqliteVecStore::open(dir.join("store.db"), 4).unwrap());
    let brain = Arc::new(BrainService::new(
        store.clone() as Arc<dyn Store>,
        Arc::new(NullEmbedder::new(4)),
        Arc::new(NullReranker::new()),
        Arc::new(ExtractiveSynthesizer) as Arc<dyn Synthesizer>,
    ));
    let hub = HubGate {
        agent_store: Some(brain.store()),
        ..HubGate::default()
    };
    let state = AppState {
        brain: Arc::clone(&brain),
        status: Arc::new(crate::daemon::DaemonStatus::default()),
        metrics: MetricsRegistry::shared(),
        #[cfg(feature = "postgres")]
        hub_activity: None,
        graph_cache: Arc::new(std::sync::Mutex::new(HashMap::new())),
        hub,
    };
    let mut app = Router::new();
    if oauth_on {
        app = app.merge(routes(OAuthState::new(state, SECRET)));
    }
    app = app.merge(mcp::routes(
        mcp::McpHttpState::new(brain, SECRET.into()).with_oauth(oauth_on),
    ));
    TestApp { app, store }
}

fn test_app() -> TestApp {
    test_app_with(true)
}

fn loopback() -> ConnectInfo<SocketAddr> {
    ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 50000)))
}

async fn send(app: &Router, mut req: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
    req.extensions_mut().insert(loopback());
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let body = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap()
        .to_vec();
    (status, headers, body)
}

fn json(body: &[u8]) -> Value {
    serde_json::from_slice(body).unwrap_or(Value::Null)
}

fn get(path: &str, host: &str) -> Request<Body> {
    Request::get(path)
        .header("host", host)
        .header("x-forwarded-proto", "https")
        .body(Body::empty())
        .unwrap()
}

fn form(path: &str, host: &str, body: String) -> Request<Body> {
    Request::post(path)
        .header("host", host)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(body))
        .unwrap()
}

fn tools_list(bearer: Option<&str>) -> Request<Body> {
    let mut b = Request::post("/mcp")
        .header("host", API_HOST)
        .header("x-forwarded-proto", "https")
        .header("content-type", "application/json");
    if let Some(t) = bearer {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    b.body(Body::from(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#,
    ))
    .unwrap()
}

fn tool_names(body: &Value) -> Vec<String> {
    body["result"]["tools"]
        .as_array()
        .map(|t| {
            t.iter()
                .filter_map(|t| t["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

async fn register_client(app: &Router, name: &str, redirects: &[&str]) -> (StatusCode, Value) {
    let body = serde_json::json!({
        "client_name": name,
        "redirect_uris": redirects,
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    let (status, _, body) = send(
        app,
        Request::post("/oauth/register")
            .header("host", API_HOST)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await;
    (status, json(&body))
}

fn authorize_query(client_id: &str, redirect: &str, challenge: &str) -> String {
    format!(
        "response_type=code&client_id={}&redirect_uri={}&state=xyz%20state&code_challenge={}&code_challenge_method=S256&resource={}",
        urlencode(client_id),
        urlencode(redirect),
        challenge,
        urlencode(&format!("https://{API_HOST}/mcp")),
    )
}

fn query_param(location: &str, key: &str) -> Option<String> {
    let query = location.split_once('?')?.1;
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

/// Register, consent (approve), and return the redirect `Location`.
async fn approve(app: &Router, client_id: &str) -> String {
    let q = authorize_query(client_id, REDIRECT, &pkce_s256(VERIFIER));
    let (status, _, _) = send(
        app,
        get(&format!("/oauth/authorize?{q}"), "work.example.dev"),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "consent page renders for a signed-in approver"
    );
    let (status, headers, _) = send(
        app,
        form(
            "/oauth/authorize",
            "work.example.dev",
            format!("{q}&action=approve"),
        ),
    )
    .await;
    assert!(status.is_redirection(), "approve redirects, got {status}");
    headers[header::LOCATION].to_str().unwrap().to_string()
}

async fn exchange(
    app: &Router,
    client_id: &str,
    code: &str,
    verifier: &str,
) -> (StatusCode, Value) {
    let body = format!(
        "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}&resource={}",
        code,
        urlencode(REDIRECT),
        urlencode(client_id),
        verifier,
        urlencode(&format!("https://{API_HOST}/mcp")),
    );
    let (status, _, body) = send(app, form("/oauth/token", API_HOST, body)).await;
    (status, json(&body))
}

// ── Discovery ────────────────────────────────────────────────────────────────

#[tokio::test]
async fn unauthenticated_mcp_gets_rfc9728_challenge() {
    let t = test_app();
    let expected = format!(
        "Bearer resource_metadata=\"https://{API_HOST}/.well-known/oauth-protected-resource/mcp\""
    );
    let (status, headers, _) = send(&t.app, tools_list(None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(headers[header::WWW_AUTHENTICATE], expected.as_str());

    // rmcp/TS SDK probe the resource with GET before the well-known guesses.
    let (status, headers, _) = send(&t.app, get("/mcp", API_HOST)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(headers[header::WWW_AUTHENTICATE], expected.as_str());

    // Unknown bearer → same challenge.
    let (status, headers, _) = send(&t.app, tools_list(Some("nope"))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(headers.contains_key(header::WWW_AUTHENTICATE));
}

#[tokio::test]
async fn protected_resource_and_as_metadata() {
    let t = test_app();
    for path in [
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-protected-resource/mcp",
    ] {
        let (status, _, body) = send(&t.app, get(path, API_HOST)).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        let prm = json(&body);
        assert_eq!(prm["resource"], format!("https://{API_HOST}/mcp"));
        assert_eq!(
            prm["authorization_servers"][0],
            format!("https://{API_HOST}")
        );
    }

    let (status, _, body) = send(
        &t.app,
        get("/.well-known/oauth-authorization-server", API_HOST),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let asm = json(&body);
    // Issuer must equal the authorization_servers entry (RFC 8414 §3.3).
    assert_eq!(asm["issuer"], format!("https://{API_HOST}"));
    // Consent happens on the human (Access-protected) host, `api-` stripped.
    assert_eq!(
        asm["authorization_endpoint"],
        "https://work.example.dev/oauth/authorize"
    );
    assert_eq!(
        asm["token_endpoint"],
        format!("https://{API_HOST}/oauth/token")
    );
    assert_eq!(
        asm["registration_endpoint"],
        format!("https://{API_HOST}/oauth/register")
    );
    assert_eq!(
        asm["code_challenge_methods_supported"],
        serde_json::json!(["S256"])
    );
    assert_eq!(asm["response_types_supported"], serde_json::json!(["code"]));
}

// ── Registration ─────────────────────────────────────────────────────────────

#[tokio::test]
async fn dynamic_registration_echoes_rfc7591_fields() {
    let t = test_app();
    let (status, reg) = register_client(&t.app, "Macro", &[REDIRECT]).await;
    assert_eq!(status, StatusCode::CREATED);
    let client_id = reg["client_id"].as_str().unwrap();
    assert!(client_id.starts_with(CLIENT_ID_PREFIX));
    // rmcp's ClientRegistrationResponse requires redirect_uris.
    assert_eq!(reg["redirect_uris"], serde_json::json!([REDIRECT]));
    assert_eq!(reg["token_endpoint_auth_method"], "none");
    assert!(reg.get("client_secret").is_none());
}

#[tokio::test]
async fn registration_rejects_unsafe_redirects() {
    let t = test_app();
    for bad in [
        "http://evil.example/cb",
        "javascript:alert(1)",
        "https://ok.example/cb#frag",
        "not a uri",
    ] {
        let (status, body) = register_client(&t.app, "x", &[bad]).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
        assert_eq!(body["error"], "invalid_redirect_uri", "{bad}");
    }
    let (status, _) = register_client(&t.app, "x", &[]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    for ok in [
        "http://127.0.0.1:33418/callback",
        "http://localhost/cb",
        "cursor://anysphere.cursor-retrieval/oauth/callback",
    ] {
        let (status, _) = register_client(&t.app, "x", &[ok]).await;
        assert_eq!(status, StatusCode::CREATED, "{ok}");
    }
}

// ── Authorization code + PKCE ────────────────────────────────────────────────

#[tokio::test]
async fn full_flow_issues_seat_token_that_mcp_accepts() {
    let t = test_app();
    let (_, reg) = register_client(&t.app, "Macro", &[REDIRECT]).await;
    let client_id = reg["client_id"].as_str().unwrap();

    let location = approve(&t.app, client_id).await;
    assert!(location.starts_with(REDIRECT));
    assert_eq!(
        query_param(&location, "state").as_deref(),
        Some("xyz state")
    );
    let code = query_param(&location, "code").expect("code in redirect");

    let (status, tok) = exchange(&t.app, client_id, &code, VERIFIER).await;
    assert_eq!(status, StatusCode::OK, "{tok}");
    assert_eq!(tok["token_type"], "Bearer");
    let access = tok["access_token"].as_str().unwrap();

    // The token is an ordinary seat key: resolvable, and /mcp accepts it.
    let agent = t
        .store
        .resolve_agent_by_key_hash(&crate::hashutil::sha256_hex(access))
        .await
        .unwrap()
        .expect("token resolves to an agent");
    assert_eq!(agent.codename, "macro");
    let (status, _, body) = send(&t.app, tools_list(Some(access))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(tool_names(&json(&body)).iter().any(|n| n == "search"));

    // Codes are single-use.
    let (status, again) = exchange(&t.app, client_id, &code, VERIFIER).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(again["error"], "invalid_grant");

    // Revoking the seat (existing agent tooling) kills the OAuth token.
    t.store
        .revoke_agent("macro", Some("oauth:loopback"))
        .await
        .unwrap();
    let (status, _, _) = send(&t.app, tools_list(Some(access))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn wrong_verifier_burns_the_code() {
    let t = test_app();
    let (_, reg) = register_client(&t.app, "Macro", &[REDIRECT]).await;
    let client_id = reg["client_id"].as_str().unwrap();
    let code = query_param(&approve(&t.app, client_id).await, "code").unwrap();

    let wrong = "x".repeat(43);
    let (status, body) = exchange(&t.app, client_id, &code, &wrong).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "invalid_grant");
    // Even the right verifier cannot reuse it afterwards.
    let (status, _) = exchange(&t.app, client_id, &code, VERIFIER).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn code_is_bound_to_its_client() {
    let t = test_app();
    let (_, a) = register_client(&t.app, "A", &[REDIRECT]).await;
    let (_, b) = register_client(&t.app, "B", &[REDIRECT]).await;
    let code = query_param(
        &approve(&t.app, a["client_id"].as_str().unwrap()).await,
        "code",
    )
    .unwrap();
    let (status, body) = exchange(&t.app, b["client_id"].as_str().unwrap(), &code, VERIFIER).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "invalid_grant");
}

#[tokio::test]
async fn basic_auth_client_id_is_accepted() {
    let t = test_app();
    let (_, reg) = register_client(&t.app, "Macro", &[REDIRECT]).await;
    let client_id = reg["client_id"].as_str().unwrap();
    let code = query_param(&approve(&t.app, client_id).await, "code").unwrap();
    let basic =
        base64::engine::general_purpose::STANDARD.encode(format!("{}:", urlencode(client_id)));
    let req = Request::post("/oauth/token")
        .header("host", API_HOST)
        .header("authorization", format!("Basic {basic}"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(format!(
            "grant_type=authorization_code&code={code}&redirect_uri={}&code_verifier={VERIFIER}",
            urlencode(REDIRECT)
        )))
        .unwrap();
    let (status, _, body) = send(&t.app, req).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
}

#[tokio::test]
async fn authorize_rejects_bad_client_and_redirect_without_redirecting() {
    let t = test_app();
    let (_, reg) = register_client(&t.app, "Macro", &[REDIRECT]).await;
    let client_id = reg["client_id"].as_str().unwrap();
    let challenge = pkce_s256(VERIFIER);

    // Redirect URI not registered → error page, never a redirect to it.
    let q = authorize_query(client_id, "https://evil.example/cb", &challenge);
    let (status, headers, _) = send(
        &t.app,
        get(&format!("/oauth/authorize?{q}"), "work.example.dev"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(!headers.contains_key(header::LOCATION));

    // Tampered client_id (claims edited, signature kept) → error page.
    let tampered = client_id.replacen(CLIENT_ID_PREFIX, &format!("{CLIENT_ID_PREFIX}A"), 1);
    let q = authorize_query(&tampered, REDIRECT, &challenge);
    let (status, _, _) = send(
        &t.app,
        get(&format!("/oauth/authorize?{q}"), "work.example.dev"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Missing PKCE → redirect back with invalid_request.
    let q = format!(
        "response_type=code&client_id={}&redirect_uri={}&state=s",
        urlencode(client_id),
        urlencode(REDIRECT)
    );
    let (status, headers, _) = send(
        &t.app,
        get(&format!("/oauth/authorize?{q}"), "work.example.dev"),
    )
    .await;
    assert!(status.is_redirection());
    let loc = headers[header::LOCATION].to_str().unwrap();
    assert_eq!(
        query_param(loc, "error").as_deref(),
        Some("invalid_request")
    );
    assert_eq!(query_param(loc, "state").as_deref(), Some("s"));
}

#[tokio::test]
async fn deny_redirects_access_denied() {
    let t = test_app();
    let (_, reg) = register_client(&t.app, "Macro", &[REDIRECT]).await;
    let q = authorize_query(
        reg["client_id"].as_str().unwrap(),
        REDIRECT,
        &pkce_s256(VERIFIER),
    );
    let (status, headers, _) = send(
        &t.app,
        form(
            "/oauth/authorize",
            "work.example.dev",
            format!("{q}&action=deny"),
        ),
    )
    .await;
    assert!(status.is_redirection());
    let loc = headers[header::LOCATION].to_str().unwrap();
    assert_eq!(query_param(loc, "error").as_deref(), Some("access_denied"));
    assert!(query_param(loc, "code").is_none());
}

#[tokio::test]
async fn consent_requires_a_human_identity() {
    let t = test_app();
    let (_, reg) = register_client(&t.app, "Macro", &[REDIRECT]).await;
    let q = authorize_query(
        reg["client_id"].as_str().unwrap(),
        REDIRECT,
        &pkce_s256(VERIFIER),
    );
    // Proxied request with no CF Access / hub key: the loopback gate refuses.
    let mut req = form(
        "/oauth/authorize",
        "work.example.dev",
        format!("{q}&action=approve"),
    );
    req.headers_mut()
        .insert("x-forwarded-for", HeaderValue::from_static("203.0.113.9"));
    let (status, headers, _) = send(&t.app, req).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(!headers.contains_key(header::LOCATION));

    // Cross-origin form post is refused before anything else.
    let mut req = form(
        "/oauth/authorize",
        "work.example.dev",
        format!("{q}&action=approve"),
    );
    req.headers_mut().insert(
        header::ORIGIN,
        HeaderValue::from_static("https://evil.example"),
    );
    let (status, _, _) = send(&t.app, req).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

// ── Existing clients keep working ────────────────────────────────────────────

#[tokio::test]
async fn shared_secret_and_seat_tokens_still_work() {
    let t = test_app();
    let (status, _, body) = send(&t.app, tools_list(Some(SECRET))).await;
    assert_eq!(status, StatusCode::OK);
    let names = tool_names(&json(&body));
    assert!(names.iter().any(|n| n == "search"));
    assert!(
        !names.iter().any(|n| n == "remember"),
        "secret stays read-only"
    );

    let (_agent, seat) = t
        .store
        .issue_agent_seat_token("devin", "laptop", "test")
        .await
        .unwrap();
    let (status, _, body) = send(&t.app, tools_list(Some(&seat))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(tool_names(&json(&body)).iter().any(|n| n == "remember"));
}

#[tokio::test]
async fn oauth_off_keeps_plain_401() {
    let t = test_app_with(false);
    let (status, headers, _) = send(&t.app, tools_list(None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(!headers.contains_key(header::WWW_AUTHENTICATE));
    let (status, _, _) = send(
        &t.app,
        get("/.well-known/oauth-protected-resource", API_HOST),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = send(&t.app, tools_list(Some(SECRET))).await;
    assert_eq!(status, StatusCode::OK);
}

// ── Pure helpers ─────────────────────────────────────────────────────────────

#[test]
fn hmac_matches_rfc4231_case_2() {
    let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
    let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        hex,
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
}

#[test]
fn pkce_matches_rfc7636_appendix_b() {
    assert_eq!(
        pkce_s256(VERIFIER),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[test]
fn client_ids_from_another_secret_are_rejected() {
    let a = OAuthState::new(test_app_state_stub(), "one");
    let b = OAuthState::new(test_app_state_stub(), "two");
    let claims = ClientClaims {
        r: vec![REDIRECT.into()],
        n: "Macro".into(),
    };
    let id = mint_client_id(&a.signing_key, &claims);
    assert_eq!(verify_client_id(&a.signing_key, &id), Some(claims));
    assert!(verify_client_id(&b.signing_key, &id).is_none());
}

fn test_app_state_stub() -> AppState {
    let dir = std::env::temp_dir().join(format!("k-mcp-oauth-stub-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let store = Arc::new(SqliteVecStore::open(dir.join("store.db"), 4).unwrap());
    AppState {
        brain: Arc::new(BrainService::new(
            store as Arc<dyn Store>,
            Arc::new(NullEmbedder::new(4)),
            Arc::new(NullReranker::new()),
            Arc::new(ExtractiveSynthesizer) as Arc<dyn Synthesizer>,
        )),
        status: Arc::new(crate::daemon::DaemonStatus::default()),
        metrics: MetricsRegistry::shared(),
        #[cfg(feature = "postgres")]
        hub_activity: None,
        graph_cache: Arc::new(std::sync::Mutex::new(HashMap::new())),
        hub: HubGate::default(),
    }
}

#[test]
fn codenames_slug_client_names() {
    assert_eq!(codename_for("Macro"), "macro");
    assert_eq!(
        codename_for("Claude Code (my laptop)"),
        "claude-code-my-laptop"
    );
    assert_eq!(codename_for(""), DEFAULT_CODENAME);
    assert_eq!(
        codename_for("Luke"),
        DEFAULT_CODENAME,
        "reserved admin codename"
    );
}
