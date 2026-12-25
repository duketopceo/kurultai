//! Admin-write guard scenarios (R1, R2): Cloudflare admin sign-in, same-origin
//! evidence, refusal codes and the `/api/status` `can_write` flag.
//!
//! In-crate because `test_gate` / `sign_as` are `#[cfg(test)] pub(crate)`.
//! Every input is injected through [`WriteAuthConfig`]; no process env writes.

use super::auth::{HubGate, WriteAuthConfig};
use super::cf_access::tests::{sign_as, test_gate, TestGate, AUD, TEAM};
use super::{app_state, router};
use crate::daemon::DaemonStatus;
use crate::embed::{Embedder, NullEmbedder};
use crate::mcp::brain::BrainService;
use crate::metrics::MetricsRegistry;
use crate::rerank::NullReranker;
use crate::store::{SqliteVecStore, Store};
use crate::synthesize::ExtractiveSynthesizer;
use crate::write_policy::WriteMode;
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
        ..HubGate::default()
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

#[tokio::test]
async fn status_can_write_on_zero_auth_loopback_only() {
    let f = fixture_with(
        WriteAuthConfig {
            mode: WriteMode::Solo,
            admin_token: None,
            admin_emails: vec![],
            public_url: None,
        },
        false,
    );
    assert_eq!(can_write(&f, &[], "127.0.0.1:5000").await, true);
    assert_eq!(can_write(&f, &[], "100.64.0.9:5000").await, false);
}
