//! Admin-write guard scenarios: Cloudflare admin sign-in, same-origin
//! evidence, refusal codes and the `/api/status` `can_write` flag.
//!
//! In-crate because `test_gate` / `sign_as` are `#[cfg(test)] pub(crate)`.
//! Every input is injected through [`WriteAuthConfig`]; no process env writes.

use super::auth::{HubAuth, HubGate, WriteAuthConfig};
use super::cf_access::tests::{sign_as, test_gate, TestGate, AUD, TEAM};
use super::{app_state, router};
use crate::daemon::DaemonStatus;
use crate::embed::{Embedder, NullEmbedder};
use crate::mcp::brain::BrainService;
use crate::metrics::MetricsRegistry;
use crate::rerank::NullReranker;
use crate::store::{SqliteVecStore, Store};
use crate::synthesize::ExtractiveSynthesizer;
use crate::types::TrustLane;
use crate::write_policy::{WriteMode, CONTAINED_REASON};
use axum::body::Body;
use axum::extract::{ConnectInfo, Extension};
use axum::http::{header, Request, StatusCode};
use axum::Router;
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt;

const ADMIN: &str = "owner@example.test";
const VIEWER: &str = "viewer@example.test";
const TOKEN: &str = "operator-token";
const HOST: &str = "kt.example.test";

struct Fixture {
    app: Router,
    store: Arc<dyn Store>,
    gate_key: jsonwebtoken::EncodingKey,
    _dir: tempfile::TempDir,
}

fn config() -> WriteAuthConfig {
    WriteAuthConfig {
        mode: WriteMode::SharedClosed,
        admin_token: Some(TOKEN.into()),
        admin_emails: vec![ADMIN.into()],
        public_url: None,
    }
}

fn fixture_with(config: WriteAuthConfig, cloudflare: bool) -> Fixture {
    fixture_hub(config, cloudflare, HubGate::default())
}

fn fixture_hub(config: WriteAuthConfig, cloudflare: bool, hub: HubGate) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn Store> =
        Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
    let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
    let brain = BrainService::new(
        Arc::clone(&store),
        embedder,
        Arc::new(NullReranker::new()),
        Arc::new(ExtractiveSynthesizer::new()),
    );
    let TestGate { cf, enc } = test_gate();
    let hub = HubGate {
        cf_access: cloudflare.then(|| Arc::new(cf)),
        ..hub
    };
    let app = router(app_state(
        Arc::new(brain),
        Arc::new(DaemonStatus::default()),
        MetricsRegistry::shared(),
        hub,
    ))
    .layer(Extension(config));
    Fixture {
        app,
        store,
        gate_key: enc,
        _dir: dir,
    }
}

fn fixture() -> Fixture {
    fixture_with(config(), true)
}

impl Fixture {
    fn jwt(&self, email: &str) -> String {
        sign_as(&self.gate_key, AUD, TEAM, email)
    }

    async fn send(&self, req: Request<Body>) -> (StatusCode, serde_json::Value) {
        let resp = self.app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let body = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, body)
    }
}

/// A POST with the given headers; `Host` is always the public hostname.
fn post(uri: &str, headers: &[(&str, &str)], body: &str) -> Request<Body> {
    let mut builder = Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/json");
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

/// A guarded write route whose handler answers 400 to this body, so reaching
/// it is observable without storing a key.
fn key_post(headers: &[(&str, &str)]) -> Request<Body> {
    post("/api/openrouter/key", headers, r#"{"key":"nope"}"#)
}

fn same_origin() -> (&'static str, &'static str) {
    ("origin", "https://kt.example.test")
}

#[tokio::test]
async fn verified_admin_same_origin_passes_guard() {
    let f = fixture();
    let jwt = f.jwt(ADMIN);
    for evidence in [
        same_origin(),
        ("origin", "https://kt.example.test:443"),
        ("sec-fetch-site", "same-origin"),
    ] {
        let (status, _) = f
            .send(key_post(&[("cf-access-jwt-assertion", &jwt), evidence]))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{evidence:?}");
    }
}

#[tokio::test]
async fn verified_admin_origin_matching_public_url_passes_guard() {
    let f = fixture_with(
        WriteAuthConfig {
            public_url: Some("https://public.example.test/base".into()),
            ..config()
        },
        true,
    );
    let jwt = f.jwt(ADMIN);
    let (status, _) = f
        .send(key_post(&[
            ("cf-access-jwt-assertion", &jwt),
            ("origin", "https://public.example.test"),
        ]))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn non_admin_is_refused_as_read_only() {
    let f = fixture();
    let jwt = f.jwt(VIEWER);
    let (status, body) = f
        .send(key_post(&[
            ("cf-access-jwt-assertion", &jwt),
            same_origin(),
        ]))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"], "read_only");
    assert!(body["message"].as_str().unwrap().contains("read-only"));
}

#[tokio::test]
async fn admin_without_same_origin_evidence_is_403() {
    let f = fixture();
    let jwt = f.jwt(ADMIN);
    let cases: [&[(&str, &str)]; 5] = [
        &[("origin", "https://evil.example.test")],
        &[("origin", "null")],
        &[("sec-fetch-site", "cross-site")],
        &[("referer", "https://kt.example.test/ui/")],
        &[],
    ];
    for extra in cases {
        let mut headers = vec![("cf-access-jwt-assertion", jwt.as_str())];
        headers.extend_from_slice(extra);
        let (status, body) = f.send(key_post(&headers)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{extra:?}");
        assert_eq!(body["error"], "read_only", "{extra:?}");
    }
}

#[tokio::test]
async fn shared_write_without_admin_token_still_admits_admin() {
    let f = fixture_with(
        WriteAuthConfig {
            admin_token: None,
            ..config()
        },
        true,
    );
    let jwt = f.jwt(ADMIN);
    let (status, _) = f
        .send(key_post(&[
            ("cf-access-jwt-assertion", &jwt),
            same_origin(),
        ]))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = f.send(key_post(&[same_origin()])).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"], "read_only");

    let viewer = f.jwt(VIEWER);
    let (status, _) = f
        .send(key_post(&[
            ("cf-access-jwt-assertion", &viewer),
            same_origin(),
        ]))
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn empty_admin_list_refuses_everyone() {
    let f = fixture_with(
        WriteAuthConfig {
            admin_emails: vec![],
            ..config()
        },
        true,
    );
    let jwt = f.jwt(ADMIN);
    let (status, _) = f
        .send(key_post(&[
            ("cf-access-jwt-assertion", &jwt),
            same_origin(),
        ]))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn admin_token_bearer_passes_and_wrong_token_does_not() {
    let f = fixture();
    let (status, _) = f
        .send(key_post(&[("authorization", "Bearer operator-token")]))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = f.send(key_post(&[("authorization", "Bearer wrong")])).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn expired_or_wrong_audience_jwt_is_401() {
    #[derive(serde::Serialize)]
    struct Claims<'a> {
        sub: &'a str,
        email: &'a str,
        aud: &'a str,
        iss: &'a str,
        exp: i64,
    }
    let f = fixture();
    let mut head = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256);
    head.kid = Some("test-kid".into());
    let expired = jsonwebtoken::encode(
        &head,
        &Claims {
            sub: "u1",
            email: ADMIN,
            aud: AUD,
            iss: TEAM,
            exp: chrono::Utc::now().timestamp() - 3600,
        },
        &f.gate_key,
    )
    .unwrap();
    let wrong_aud = sign_as(&f.gate_key, "other-aud", TEAM, ADMIN);
    for jwt in [expired, wrong_aud] {
        let (status, body) = f
            .send(key_post(&[
                ("cf-access-jwt-assertion", &jwt),
                same_origin(),
            ]))
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["error"], "read_only");
    }
}

#[tokio::test]
async fn admin_decides_proposal_and_agent_bearer_stays_refused() {
    let f = fixture();
    let proposal = crate::ontology::submit_proposal(
        f.store.as_ref(),
        "new_entity",
        serde_json::json!({ "entity_kind": "class", "name": "Widget" }),
        "scout",
        None,
        Default::default(),
    )
    .await
    .unwrap();
    let uri = format!("/api/ontology/proposals/{}/decide", proposal.id);
    let approve = r#"{"action":"approve"}"#;

    let (_, agent_key) = f.store.register_agent("scout").await.unwrap();
    let bearer = format!("Bearer {agent_key}");
    let (status, _) = f
        .send(post(&uri, &[("authorization", &bearer)], approve))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let jwt = f.jwt(ADMIN);
    let (status, body) = f
        .send(post(
            &uri,
            &[("cf-access-jwt-assertion", &jwt), same_origin()],
            approve,
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["proposal"]["status"], "approved");
}

/// Hey reads the peer address, which `serve_with` supplies in production.
fn from_peer(mut req: Request<Body>, peer: &str) -> Request<Body> {
    let addr: SocketAddr = peer.parse().unwrap();
    req.extensions_mut().insert(ConnectInfo(addr));
    req
}

fn hey_post(headers: &[(&str, &str)], peer: &str) -> Request<Body> {
    from_peer(
        post(
            "/api/hey/threads/default/messages",
            headers,
            r#"{"content":"hello"}"#,
        ),
        peer,
    )
}

#[tokio::test]
async fn hey_admits_admin_and_refuses_non_admin_as_read_only() {
    let f = fixture();
    let jwt = f.jwt(ADMIN);
    let (status, body) = f
        .send(hey_post(
            &[("cf-access-jwt-assertion", &jwt), same_origin()],
            "127.0.0.1:5000",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["instance_id"], ADMIN);

    let viewer = f.jwt(VIEWER);
    let (status, body) = f
        .send(hey_post(
            &[("cf-access-jwt-assertion", &viewer), same_origin()],
            "127.0.0.1:5000",
        ))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"], "read_only");
}

async fn can_write(f: &Fixture, headers: &[(&str, &str)], peer: &str) -> serde_json::Value {
    let mut builder = Request::builder()
        .uri("/api/status")
        .header(header::HOST, HOST);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let req = from_peer(builder.body(Body::empty()).unwrap(), peer);
    let (status, body) = f.send(req).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["can_write"].clone()
}

#[tokio::test]
async fn status_reports_can_write_per_request() {
    let f = fixture();
    let admin = f.jwt(ADMIN);
    let viewer = f.jwt(VIEWER);
    let (_, agent_key) = f.store.register_agent("scout").await.unwrap();
    let agent = format!("Bearer {agent_key}");
    let peer = "127.0.0.1:5000";

    // No Origin on a GET: the flag is about identity, not this request.
    assert_eq!(
        can_write(&f, &[("cf-access-jwt-assertion", &admin)], peer).await,
        true
    );
    assert_eq!(
        can_write(&f, &[("authorization", "Bearer operator-token")], peer).await,
        true
    );
    assert_eq!(
        can_write(&f, &[("cf-access-jwt-assertion", &viewer)], peer).await,
        false
    );
    assert_eq!(
        can_write(&f, &[("authorization", &agent)], peer).await,
        false
    );
    assert_eq!(can_write(&f, &[], peer).await, false);
}

/// `(can_write, can_post)` from `/api/status`.
async fn flags(f: &Fixture, headers: &[(&str, &str)], peer: &str) -> (bool, bool) {
    let (status, body) = f.send(get_from("/api/status", headers, peer)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (
        body["can_write"].as_bool().expect("can_write"),
        body["can_post"].as_bool().expect("can_post"),
    )
}

fn solo() -> WriteAuthConfig {
    WriteAuthConfig {
        mode: WriteMode::Solo,
        admin_token: None,
        admin_emails: vec![],
        public_url: None,
    }
}

/// Solo mode leaves guarded routes open; Hey still has its own rule.
#[tokio::test]
async fn status_flags_in_solo_zero_auth() {
    let f = fixture_with(solo(), false);
    assert_eq!(flags(&f, &[], "127.0.0.1:5000").await, (true, true));
    assert_eq!(flags(&f, &[], REMOTE).await, (true, false));

    let (status, _) = f.send(from_peer(key_post(&[]), REMOTE)).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "the model key still needs an admin"
    );
    let (status, _) = f.send(hey_post(&[], REMOTE)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn status_flags_for_a_solo_hub_key_user() {
    let f = fixture_hub(
        WriteAuthConfig {
            admin_token: Some(TOKEN.into()),
            ..solo()
        },
        false,
        HubGate {
            auth: HubAuth::ApiKey,
            api_keys: vec!["hub-key".into()],
            ..HubGate::default()
        },
    );
    let hub = [("authorization", "Bearer hub-key")];
    assert_eq!(flags(&f, &hub, REMOTE).await, (true, false));
    let (status, _) = f.send(key_post(&hub)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "not the model key");
    let (status, _) = f.send(hey_post(&hub, REMOTE)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// Agents propose, humans write: false on every mode, though agents may post.
#[tokio::test]
async fn status_flags_for_an_agent_bearer() {
    for config in [solo(), config()] {
        let f = fixture_with(config, false);
        let (_, agent_key) = f.store.register_agent("scout").await.unwrap();
        let agent = format!("Bearer {agent_key}");
        let headers = [("authorization", agent.as_str())];
        assert_eq!(flags(&f, &headers, REMOTE).await, (false, true));
        let (status, _) = f
            .send(post(
                "/api/ontology/entity",
                &headers,
                r#"{"kind":"class","name":"Widget"}"#,
            ))
            .await;
        assert!(!status.is_success(), "{status}");
    }
}

#[tokio::test]
async fn shared_write_loopback_without_token_cannot_write() {
    let f = fixture_with(
        WriteAuthConfig {
            mode: WriteMode::SharedClosed,
            ..solo()
        },
        false,
    );
    assert_eq!(flags(&f, &[], "127.0.0.1:5000").await, (false, true));
    let (status, _) = f.send(key_post(&[same_origin()])).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn status_flags_for_the_admin_token_and_status_does_not_register_a_writer() {
    for config in [
        WriteAuthConfig {
            admin_token: Some(TOKEN.into()),
            ..solo()
        },
        config(),
    ] {
        let f = fixture_with(config, false);
        let admin = [("authorization", "Bearer operator-token")];
        assert_eq!(flags(&f, &admin, REMOTE).await, (true, true));
        assert!(
            f.store.list_agents().await.unwrap().is_empty(),
            "a status read must not create the admin agent row"
        );
    }
}

/// Production's work instance has a 64-hex admin token: it is a literal secret,
/// not the SHA-256 of one, on every admin-token path.
const HEX_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn hex_fixture(token: &str) -> Fixture {
    fixture_with(
        WriteAuthConfig {
            admin_token: Some(token.into()),
            ..config()
        },
        false,
    )
}

fn get_from(uri: &str, headers: &[(&str, &str)], peer: &str) -> Request<Body> {
    let mut builder = Request::builder().uri(uri).header(header::HOST, HOST);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    from_peer(builder.body(Body::empty()).unwrap(), peer)
}

/// Not loopback, so no zero-auth arm can stand in for the token.
const REMOTE: &str = "100.64.0.9:5000";

#[tokio::test]
async fn hex_admin_token_passes_guarded_write() {
    let f = hex_fixture(HEX_TOKEN);
    let bearer = format!("Bearer {HEX_TOKEN}");
    let (status, body) = f.send(key_post(&[("authorization", &bearer)])).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn hex_admin_token_posts_to_hey() {
    let f = hex_fixture(HEX_TOKEN);
    let bearer = format!("Bearer {HEX_TOKEN}");
    let (status, body) = f
        .send(hey_post(&[("authorization", &bearer)], REMOTE))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["instance_id"], "admin");
}

#[tokio::test]
async fn hex_admin_token_lists_agents() {
    let f = hex_fixture(HEX_TOKEN);
    let bearer = format!("Bearer {HEX_TOKEN}");
    let (status, body) = f
        .send(get_from(
            "/api/agents",
            &[("authorization", &bearer)],
            REMOTE,
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn hex_admin_token_reports_can_write() {
    let f = hex_fixture(HEX_TOKEN);
    let bearer = format!("Bearer {HEX_TOKEN}");
    assert_eq!(
        can_write(&f, &[("authorization", &bearer)], REMOTE).await,
        true
    );
}

/// The guard never hash-compares, so no other admin lane may either.
#[tokio::test]
async fn preimage_of_a_hex_admin_token_is_refused_everywhere() {
    let configured = crate::hashutil::sha256_hex("plain-secret");
    let f = hex_fixture(&configured);
    let bearer = "Bearer plain-secret";
    let (status, _) = f.send(key_post(&[("authorization", bearer)])).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = f.send(hey_post(&[("authorization", bearer)], REMOTE)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = f
        .send(get_from(
            "/api/agents",
            &[("authorization", bearer)],
            REMOTE,
        ))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        can_write(&f, &[("authorization", bearer)], REMOTE).await,
        false
    );
}

/// Starts a legacy device flow and returns its user code.
async fn legacy_user_code(f: &Fixture) -> String {
    let (status, body) = f
        .send(from_peer(
            post("/auth/device/code", &[], r#"{"codename":"intruder"}"#),
            REMOTE,
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["user_code"].as_str().unwrap().to_string()
}

/// A form approval of `code` on the legacy `/auth/device` page.
fn legacy_approve(code: &str, headers: &[(&str, &str)]) -> Request<Body> {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/auth/device")
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("origin", "https://kt.example.test");
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    from_peer(
        builder
            .body(Body::from(format!("user_code={code}")))
            .unwrap(),
        REMOTE,
    )
}

/// A forged `cf-access-user-email` header must not approve a device flow: on a
/// host Access does not front, anyone could otherwise mint an agent token.
#[tokio::test]
async fn legacy_device_approval_ignores_a_forged_access_email() {
    let f = fixture_hub(
        config(),
        false,
        HubGate {
            auth: HubAuth::ApiKey,
            api_keys: vec!["hub-key".into()],
            ..HubGate::default()
        },
    );
    let code = legacy_user_code(&f).await;
    let resp = f
        .app
        .clone()
        .oneshot(legacy_approve(&code, &[("cf-access-user-email", ADMIN)]))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    let flow = f
        .store
        .get_device_flow_by_user_code(&code)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(flow.status, "approved");
}

/// A verified Access sign-in still approves on the legacy page.
#[tokio::test]
async fn legacy_device_approval_accepts_a_verified_access_jwt() {
    let f = fixture();
    let code = legacy_user_code(&f).await;
    let jwt = f.jwt(ADMIN);
    let resp = f
        .app
        .clone()
        .oneshot(legacy_approve(&code, &[("cf-access-jwt-assertion", &jwt)]))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let flow = f
        .store
        .get_device_flow_by_user_code(&code)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(flow.status, "approved");
    assert_eq!(flow.approved_by.as_deref(), Some(ADMIN));
}

/// Long enough to pass the quality gate, so only containment can quarantine it.
const REMEMBER: &str = r#"{"title":"Guarded","summary":"the deployment runs nine concurrent agent sessions against a single SQLite file on one host, and quarantined atoms are kept thirty days before compaction sweeps them out","tags":["security"]}"#;
const FORGED: (&str, &str) = ("x-kurultai-agent-id", "forged");

fn remember(headers: &[(&str, &str)]) -> Request<Body> {
    from_peer(post("/api/remember", headers, REMEMBER), REMOTE)
}

async fn stored_atom(f: &Fixture, response: &serde_json::Value) -> crate::types::KnowledgeAtom {
    let id = response["atom_id"].as_str().expect("atom_id");
    f.store.get(id).await.unwrap().expect("stored atom")
}

#[tokio::test]
async fn remember_refuses_anonymous_wrong_token_and_viewer_under_shared_closed() {
    let f = fixture();
    let viewer = f.jwt(VIEWER);
    let cases: [&[(&str, &str)]; 3] = [
        &[FORGED],
        &[("authorization", "Bearer wrong"), FORGED],
        &[("cf-access-jwt-assertion", &viewer), same_origin(), FORGED],
    ];
    for headers in cases {
        let (status, response) = f.send(remember(headers)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{headers:?}");
        assert_eq!(response["error"], "read_only", "{headers:?}");
    }
    assert_eq!(f.store.count().await.unwrap(), 0);
}

#[tokio::test]
async fn remember_admits_admins_under_shared_closed() {
    let f = fixture();
    let token = format!("Bearer {TOKEN}");
    let jwt = f.jwt(ADMIN);
    let cases: [&[(&str, &str)]; 2] = [
        &[("authorization", &token)],
        &[("cf-access-jwt-assertion", &jwt), same_origin()],
    ];
    for headers in cases {
        let (status, response) = f.send(remember(headers)).await;
        assert_eq!(status, StatusCode::OK, "{response}");
    }
}

#[tokio::test]
async fn remember_quarantines_agent_bearer_writes_under_shared_closed() {
    // With and without an operator token configured.
    for admin_token in [Some(TOKEN.to_string()), None] {
        let f = fixture_with(
            WriteAuthConfig {
                admin_token,
                ..config()
            },
            true,
        );
        let (_, key) = f.store.register_agent("scout").await.unwrap();
        let agent = format!("Bearer {key}");
        let (status, response) = f.send(remember(&[("authorization", &agent), FORGED])).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        let atom = stored_atom(&f, &response).await;
        assert_eq!(atom.trust_lane, TrustLane::Quarantine);
        assert_eq!(atom.quarantine_reason.as_deref(), Some(CONTAINED_REASON));
        assert_eq!(atom.provenance.agent_id.as_deref(), Some("scout"));
    }
}

#[tokio::test]
async fn remember_refuses_an_unknown_bearer_instead_of_trusting_the_header() {
    let f = fixture_with(solo(), false);
    let (status, response) = f
        .send(remember(&[("authorization", "Bearer revoked"), FORGED]))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{response}");
    assert_eq!(f.store.count().await.unwrap(), 0);
}

#[tokio::test]
async fn remember_keeps_the_header_agent_id_for_non_agent_callers() {
    let hub = HubGate {
        auth: HubAuth::ApiKey,
        api_keys: vec!["hub-key".into()],
        ..HubGate::default()
    };
    let admin = format!("Bearer {TOKEN}");
    let solo_admin = WriteAuthConfig {
        mode: WriteMode::Solo,
        ..config()
    };
    for (f, headers) in [
        (
            fixture_hub(solo(), false, hub),
            vec![("authorization", "Bearer hub-key"), FORGED],
        ),
        (
            fixture_with(solo_admin, false),
            vec![("authorization", admin.as_str()), FORGED],
        ),
        (fixture_with(solo(), false), vec![FORGED]),
    ] {
        let (status, response) = f.send(remember(&headers)).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        let atom = stored_atom(&f, &response).await;
        assert_eq!(atom.provenance.agent_id.as_deref(), Some("forged"));
    }
}

#[tokio::test]
async fn remember_reports_a_failed_key_lookup_as_a_server_error() {
    for config in [config(), solo()] {
        let mode = config.mode;
        let f = fixture_with(config, false);
        rusqlite::Connection::open(f._dir.path().join("store.db"))
            .unwrap()
            .execute_batch("DROP TABLE agents")
            .unwrap();
        let (status, response) = f
            .send(remember(&[("authorization", "Bearer any"), FORGED]))
            .await;
        assert_eq!(
            status,
            StatusCode::INTERNAL_SERVER_ERROR,
            "{mode:?} {response}"
        );
        assert_eq!(f.store.count().await.unwrap(), 0);
    }
}

#[cfg(feature = "postgres")]
#[tokio::test]
async fn remember_refuses_an_issued_hub_key_under_shared_closed() {
    let url = match std::env::var("KURULTAI_TEST_DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ if std::env::var("CI").is_ok() => {
            panic!("KURULTAI_TEST_DATABASE_URL must be set in CI for hub key tests");
        }
        _ => return,
    };
    let keys = crate::hub::HubKeyStore::connect(&url).await.unwrap();
    let (key, id) = keys
        .issue("hub-scout", "eng", crate::hub::HubRole::Admin)
        .await
        .unwrap();
    let keys = Arc::new(keys);
    let hub = HubGate {
        auth: HubAuth::ApiKey,
        key_store: Some(Arc::clone(&keys)),
        ..HubGate::default()
    };
    let f = fixture_hub(config(), false, hub);
    let bearer = format!("Bearer {key}");

    let (status, response) = f
        .send(remember(&[("authorization", &bearer), FORGED]))
        .await;
    keys.revoke_by_id(id).await.unwrap();

    assert_eq!(status, StatusCode::FORBIDDEN, "{response}");
    assert_eq!(f.store.count().await.unwrap(), 0);
}

// ── Who may approve a device flow ────────────────────────────────────────────

const LOOPBACK: &str = "127.0.0.1:5000";

fn hub_keys() -> HubGate {
    HubGate {
        auth: HubAuth::ApiKey,
        api_keys: vec!["hub-key".into()],
        ..HubGate::default()
    }
}

/// A pending `kurultai connect` flow for the codename `scout`.
async fn connect_user_code(f: &Fixture) -> String {
    let (status, body) = f
        .send(from_peer(
            post("/api/device/code", &[], r#"{"codename":"scout"}"#),
            REMOTE,
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["user_code"].as_str().unwrap().to_string()
}

fn form_approve(uri: &str, body: String, headers: &[(&str, &str)], peer: &str) -> Request<Body> {
    let mut builder = Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("origin", "https://kt.example.test");
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    from_peer(builder.body(Body::from(body)).unwrap(), peer)
}

async fn flow_status(f: &Fixture, code: &str) -> String {
    f.store
        .get_device_flow_by_user_code(code)
        .await
        .unwrap()
        .unwrap()
        .status
}

/// Tries to approve a fresh flow on `/connect` and on `/auth/device`, returning
/// each page's HTTP status and the resulting flow status.
async fn approve_on_both_pages(
    f: &Fixture,
    headers: &[(&str, &str)],
    peer: &str,
) -> [(StatusCode, String); 2] {
    let code = connect_user_code(f).await;
    let (connect, _) = f
        .send(form_approve(
            "/connect",
            format!("code={code}&action=approve"),
            headers,
            peer,
        ))
        .await;
    let connect = (connect, flow_status(f, &code).await);

    let code = legacy_user_code(f).await;
    let (legacy, _) = f
        .send(form_approve(
            "/auth/device",
            format!("user_code={code}"),
            headers,
            peer,
        ))
        .await;
    [connect, (legacy, flow_status(f, &code).await)]
}

async fn assert_approval_refused(f: &Fixture, headers: &[(&str, &str)], peer: &str) {
    for (status, flow) in approve_on_both_pages(f, headers, peer).await {
        assert!(
            status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN,
            "{status}"
        );
        assert_eq!(flow, "pending");
    }
}

async fn assert_approval_accepted(f: &Fixture, headers: &[(&str, &str)], peer: &str) {
    for (status, flow) in approve_on_both_pages(f, headers, peer).await {
        assert_eq!(status, StatusCode::OK);
        assert_eq!(flow, "approved");
    }
}

#[tokio::test]
async fn device_approval_refuses_a_non_admin_access_sign_in() {
    let f = fixture();
    let jwt = f.jwt(VIEWER);
    assert_approval_refused(&f, &[("cf-access-jwt-assertion", &jwt)], REMOTE).await;
}

#[tokio::test]
async fn device_approval_refuses_a_static_hub_key() {
    let f = fixture_hub(config(), false, hub_keys());
    assert_approval_refused(&f, &[("authorization", "Bearer hub-key")], REMOTE).await;
}

#[tokio::test]
async fn device_approval_refuses_loopback_when_an_admin_token_is_configured() {
    let f = fixture_with(config(), false);
    assert_approval_refused(&f, &[], LOOPBACK).await;
}

#[tokio::test]
async fn device_approval_accepts_an_admin_access_sign_in() {
    let f = fixture();
    let jwt = f.jwt(ADMIN);
    assert_approval_accepted(&f, &[("cf-access-jwt-assertion", &jwt)], REMOTE).await;
}

#[tokio::test]
async fn device_approval_accepts_the_admin_token() {
    let bearer = format!("Bearer {TOKEN}");
    let headers = [("authorization", bearer.as_str())];
    for f in [
        fixture(),
        fixture_with(config(), false),
        fixture_hub(config(), false, hub_keys()),
    ] {
        assert_approval_accepted(&f, &headers, REMOTE).await;
    }
}

#[tokio::test]
async fn device_approval_accepts_loopback_only_on_a_zero_auth_instance() {
    let f = fixture_with(solo(), false);
    assert_approval_accepted(&f, &[], LOOPBACK).await;
    assert_approval_refused(&f, &[], REMOTE).await;
    assert_approval_refused(&f, &[("x-forwarded-for", "203.0.113.9")], LOOPBACK).await;
}

// ── Bearers the daemon does not know ─────────────────────────────────────────

#[tokio::test]
async fn remember_refuses_a_static_hub_key_under_shared_closed() {
    let f = fixture_hub(config(), false, hub_keys());
    let (status, response) = f
        .send(remember(&[("authorization", "Bearer hub-key"), FORGED]))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{response}");
    assert_eq!(f.store.count().await.unwrap(), 0);
}

#[tokio::test]
async fn remember_refuses_a_revoked_seat_key() {
    for config in [config(), solo()] {
        let f = fixture_with(config, false);
        let (_, key) = f
            .store
            .issue_agent_seat_token("scout", "laptop", ADMIN)
            .await
            .unwrap();
        f.store.revoke_agent("scout", Some("laptop")).await.unwrap();
        let bearer = format!("Bearer {key}");
        let (status, response) = f.send(remember(&[("authorization", &bearer)])).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{response}");
    }
}

#[tokio::test]
async fn remember_still_admits_an_admin_sign_in_carrying_a_stale_bearer() {
    for hub in [HubGate::default(), hub_keys()] {
        let f = fixture_hub(config(), true, hub);
        let jwt = f.jwt(ADMIN);
        let (status, response) = f
            .send(remember(&[
                ("authorization", "Bearer stale"),
                ("cf-access-jwt-assertion", &jwt),
                same_origin(),
            ]))
            .await;
        assert_eq!(status, StatusCode::OK, "{response}");
    }
}

/// A brain store with no agent registry (Postgres) knows no agent keys, so an
/// unknown bearer is refused rather than reported as a server error.
#[tokio::test]
async fn store_without_an_agent_registry_refuses_unknown_bearers_with_401() {
    for hub in [HubGate::default(), hub_keys()] {
        let TestGate { cf, enc } = test_gate();
        let brain = BrainService::new(
            Arc::new(super::tests::FailCountStore),
            Arc::new(NullEmbedder::new(4)),
            Arc::new(NullReranker::new()),
            Arc::new(ExtractiveSynthesizer::new()),
        );
        let app = router(app_state(
            Arc::new(brain),
            Arc::new(DaemonStatus::default()),
            MetricsRegistry::shared(),
            HubGate {
                cf_access: Some(Arc::new(cf)),
                ..hub
            },
        ))
        .layer(Extension(config()));
        let resp = app
            .clone()
            .oneshot(remember(&[("authorization", "Bearer unknown")]))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

        let jwt = sign_as(&enc, AUD, TEAM, ADMIN);
        let resp = app
            .oneshot(remember(&[
                ("authorization", "Bearer stale"),
                ("cf-access-jwt-assertion", &jwt),
                same_origin(),
            ]))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }
}

#[cfg(feature = "postgres")]
fn hub_request(
    method: &str,
    uri: &str,
    body: &str,
    role: Option<crate::hub::HubRole>,
) -> Request<Body> {
    let bearer = format!("Bearer {TOKEN}");
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/json");
    if role.is_none() {
        builder = builder.header(header::AUTHORIZATION, bearer);
    }
    let mut req = builder.body(Body::from(body.to_string())).unwrap();
    if let Some(role) = role {
        req.extensions_mut().insert(super::HubPrincipal {
            key_id: 1,
            agent_id: "agent".into(),
            team_id: "red".into(),
            key_prefix: "kt_test".into(),
            role,
        });
    }
    from_peer(req, REMOTE)
}

#[cfg(feature = "postgres")]
const COLLECTION_CALLS: [(&str, &str, &str); 9] = [
    (
        "POST",
        "/api/collections",
        r#"{"slug":"deals","name":"Deals","properties":[]}"#,
    ),
    ("GET", "/api/collections", ""),
    ("GET", "/api/collections/deals", ""),
    (
        "POST",
        "/api/collections/deals/rows",
        r#"{"row_id":"r1","title":"One"}"#,
    ),
    ("GET", "/api/collections/deals/rows", ""),
    ("GET", "/api/collections/deals/rows/r1", ""),
    ("PATCH", "/api/collections/deals", r#"{"name":"Renamed"}"#),
    ("DELETE", "/api/collections/deals/rows/r1", ""),
    ("DELETE", "/api/collections/deals?force=true", ""),
];

/// Solo write mode, so only the collections handlers stand between a
/// contributor key and a write.
#[cfg(feature = "postgres")]
#[tokio::test]
async fn hub_keys_are_refused_on_every_collections_route() {
    use crate::hub::HubRole;

    let f = fixture_with(solo(), false);
    for (method, uri, body) in &COLLECTION_CALLS[..4] {
        let (status, json) = f.send(hub_request(method, uri, body, None)).await;
        if *method == "POST" {
            assert_eq!(status, StatusCode::OK, "seed {method} {uri}: {json}");
        }
    }
    let mut served = Vec::new();
    for role in [HubRole::Viewer, HubRole::Contributor] {
        for (method, uri, body) in COLLECTION_CALLS {
            let (status, _) = f.send(hub_request(method, uri, body, Some(role))).await;
            if status != StatusCode::FORBIDDEN {
                served.push(format!("{role} {method} {uri} -> {status}"));
            }
        }
    }
    assert!(served.is_empty(), "{served:#?}");
}

#[cfg(feature = "postgres")]
#[tokio::test]
async fn admin_token_still_reaches_every_collections_route() {
    for config in [solo_with_token(), config()] {
        let f = fixture_with(config, false);
        for (method, uri, body) in COLLECTION_CALLS {
            let (status, json) = f.send(hub_request(method, uri, body, None)).await;
            assert_eq!(status, StatusCode::OK, "{method} {uri}: {json}");
        }
    }
}

#[cfg(feature = "postgres")]
fn solo_with_token() -> WriteAuthConfig {
    WriteAuthConfig {
        admin_token: Some(TOKEN.into()),
        ..solo()
    }
}

/// Surfaces that hold other teams' text, or that a team-scoped key cannot use.
#[cfg(feature = "postgres")]
const HUB_KEY_REFUSED: [(&str, &str, &str); 3] = [
    ("GET", "/api/activity?since=0", ""),
    (
        "POST",
        "/api/remember",
        r#"{"title":"Note","summary":"A note worth keeping","tags":["hub"]}"#,
    ),
    (
        "POST",
        "/api/onboarding/note",
        r#"{"title":"Note","body":"A first note worth keeping","tags":["hub"]}"#,
    ),
];

#[cfg(feature = "postgres")]
#[tokio::test]
async fn hub_keys_are_refused_on_activity_and_note_writes() {
    use crate::hub::HubRole;

    let f = fixture_with(solo(), false);
    let mut served = Vec::new();
    for role in [HubRole::Viewer, HubRole::Contributor, HubRole::Admin] {
        for (method, uri, body) in HUB_KEY_REFUSED {
            let (status, json) = f.send(hub_request(method, uri, body, Some(role))).await;
            if status != StatusCode::FORBIDDEN {
                served.push(format!("{role} {method} {uri} -> {status} {json}"));
            }
        }
    }
    assert!(served.is_empty(), "{served:#?}");
}

#[cfg(feature = "postgres")]
#[tokio::test]
async fn admin_token_still_reaches_activity_and_note_writes() {
    for config in [solo_with_token(), config()] {
        let f = fixture_with(config, false);
        for (method, uri, body) in HUB_KEY_REFUSED {
            let (status, json) = f.send(hub_request(method, uri, body, None)).await;
            assert_eq!(status, StatusCode::OK, "{method} {uri}: {json}");
        }
    }
}

#[tokio::test]
async fn shared_write_guards_bulk_decide() {
    let f = fixture_with(config(), false);
    let body = r#"{"action":"approve","ids":["prop:none"]}"#;
    let uri = "/api/ontology/proposals/decide-bulk";
    let (status, text) = f.send(post(uri, &[], body)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{text}");
    let bearer = format!("Bearer {TOKEN}");
    let (status, text) = f.send(post(uri, &[("authorization", &bearer)], body)).await;
    assert_eq!(status, StatusCode::OK, "{text}");
}
