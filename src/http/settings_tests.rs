//! `/api/settings` scenarios. In-crate because `test_gate` / `sign_as` are
//! `#[cfg(test)] pub(crate)`. Every input is injected; no process env writes.

use super::SettingsDeps;
use crate::daemon::DaemonStatus;
use crate::embed::NullEmbedder;
use crate::http::auth::{HubAuth, HubGate, WriteAuthConfig};
use crate::http::cf_access::tests::{sign_as, test_gate, TestGate, AUD, TEAM};
use crate::mcp::brain::BrainService;
use crate::rerank::NullReranker;
use crate::security::KeyHolder;
use crate::settings::Overrides;
use crate::store::{NewOAuthTokens, SqliteVecStore, Store};
use crate::synthesize::ExtractiveSynthesizer;
use crate::types::{Config, SourceConfig, SourceKind};
use crate::write_policy::WriteMode;
use axum::body::Body;
use axum::extract::{ConnectInfo, Extension};
use axum::http::{header, Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt;

const ADMIN: &str = "owner@example.test";
const VIEWER: &str = "viewer@example.test";
const TOKEN: &str = "operator-token";
const HOST: &str = "kt.example.test";
const HUB_KEY: &str = "hub-master-secret";
const OR_KEY: &str = "sk-or-v1-0123456789abcdef0123";
const MCP_SECRET: &str = "mcp-shared-secret-value";
const SOURCE_SECRET: &str = "source-extra-secret-value";

struct Fixture {
    app: Router,
    store: Arc<dyn Store>,
    deps: SettingsDeps,
    jwt_key: jsonwebtoken::EncodingKey,
    dir: tempfile::TempDir,
}

fn config() -> Config {
    let extra = [
        ("root_path", "/srv/code"),
        ("repos", "acme/one"),
        ("api_token", SOURCE_SECRET),
    ];
    Config {
        ontology: Default::default(),
        environment: crate::environment::Environment::Dev,
        sources: vec![SourceConfig {
            name: "code".into(),
            kind: SourceKind::GitHub,
            enabled: true,
            poll_interval_secs: 60,
            extra: extra
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }],
        storage_path: "/tmp/x.db".into(),
        embed_model: "openai/text-embedding-3-large".into(),
        embed_dim: 4,
        embed_backend: None,
        reranker_model: None,
        poll_interval_secs: 300,
        nightly_full_sync_hour: None,
        inactivity_threshold_hours: None,
        mcp_http_secret: Some(MCP_SECRET.into()),
        banner: crate::art::BannerMode::Auto,
        tier_policy: crate::memory::TierPolicy::default(),
        judge_enabled: true,
        judge_model: None,
        broker: crate::config::FileBrokerConfig {
            upstream_url: Some("https://user:broker-password@up.example.test/x".into()),
            ..Default::default()
        },
        embed_late: Default::default(),
        governor: Default::default(),
    }
}

fn write_config(admin_token: Option<&str>) -> WriteAuthConfig {
    WriteAuthConfig {
        mode: WriteMode::Solo,
        admin_token: admin_token.map(str::to_string),
        admin_emails: vec![ADMIN.into()],
        public_url: None,
    }
}

async fn fixture_with(hub: HubGate, cloudflare: bool, write: WriteAuthConfig) -> Fixture {
    fixture_keyed(hub, cloudflare, write, false).await
}

/// `key_env`: the model key comes from the environment.
async fn fixture_keyed(
    hub: HubGate,
    cloudflare: bool,
    write: WriteAuthConfig,
    key_env: bool,
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn Store> =
        Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
    let brain = BrainService::new(
        Arc::clone(&store),
        Arc::new(NullEmbedder::new(4)),
        Arc::new(NullReranker::new()),
        Arc::new(ExtractiveSynthesizer::new()),
    )
    .with_config(Arc::new(config()));
    let TestGate { cf, enc } = test_gate();
    let key_file = dir.path().join("openrouter.key");
    std::fs::write(&key_file, OR_KEY).unwrap();
    let key = KeyHolder::default();
    key.set_file_key(OR_KEY);
    let deps = SettingsDeps {
        overrides: Overrides::default(),
        key,
        key_file: Some(key_file),
        key_env,
    };
    let hub = HubGate {
        cf_access: cloudflare.then(|| Arc::new(cf)),
        agent_store: Some(Arc::clone(&store)),
        ..hub
    };
    let app = crate::http::build_app_with_mcp(
        brain,
        Arc::new(DaemonStatus::default()),
        hub,
        Some(MCP_SECRET.into()),
        None,
    )
    .layer(Extension(write))
    .layer(Extension(deps.clone()));
    Fixture {
        app,
        store,
        deps,
        jwt_key: enc,
        dir,
    }
}

/// Cloudflare Access plus hub keys plus an admin token: the hosted shape.
async fn hosted() -> Fixture {
    let hub = HubGate {
        auth: HubAuth::ApiKey,
        api_keys: vec![HUB_KEY.into()],
        ..HubGate::default()
    };
    fixture_with(hub, true, write_config(Some(TOKEN))).await
}

async fn solo() -> Fixture {
    fixture_with(HubGate::default(), false, write_config(None)).await
}

impl Fixture {
    fn jwt(&self, email: &str) -> String {
        sign_as(&self.jwt_key, AUD, TEAM, email)
    }

    async fn send(&self, req: Request<Body>) -> (StatusCode, String) {
        let resp = self.app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024)
            .await
            .unwrap();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }
}

fn request(method: &str, uri: &str, headers: &[(&str, &str)], body: &str) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/json");
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

fn loopback(method: &str, uri: &str, host: &str, body: &str) -> Request<Body> {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, host)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let addr: SocketAddr = "127.0.0.1:40000".parse().unwrap();
    req.extensions_mut().insert(ConnectInfo(addr));
    req
}

const PATCH_BODY: &str = r#"{"changes":{"judge.enabled":false}}"#;
const BEARER: &str = "authorization";

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

#[tokio::test]
async fn every_non_admin_caller_is_refused_on_read_and_write() {
    let f = hosted().await;
    let (_, agent) = f
        .store
        .issue_agent_seat_token("codex", "a", "test")
        .await
        .unwrap();
    let viewer = f.jwt(VIEWER);
    let admin = f.jwt(ADMIN);
    let agent = bearer(&agent);
    let hub_key = bearer(HUB_KEY);
    let shared = bearer(MCP_SECRET);
    let cases: Vec<(&str, Vec<(&str, &str)>)> = vec![
        ("anonymous", vec![]),
        ("agent bearer", vec![(BEARER, &agent)]),
        ("hub key", vec![(BEARER, &hub_key)]),
        ("mcp shared secret", vec![(BEARER, &shared)]),
        (
            "cloudflare viewer",
            vec![
                ("cf-access-jwt-assertion", &viewer),
                ("sec-fetch-site", "same-origin"),
            ],
        ),
        (
            "agent bearer riding an admin cookie",
            vec![
                (BEARER, &agent),
                ("cf-access-jwt-assertion", &admin),
                ("sec-fetch-site", "same-origin"),
            ],
        ),
        (
            "admin cross-origin",
            vec![
                ("cf-access-jwt-assertion", &admin),
                ("origin", "https://evil.example.test"),
            ],
        ),
        (
            "admin cross-site fetch",
            vec![
                ("cf-access-jwt-assertion", &admin),
                ("sec-fetch-site", "cross-site"),
            ],
        ),
    ];
    for (name, headers) in &cases {
        for (method, uri, body) in [
            ("GET", "/api/settings", ""),
            ("PATCH", "/api/settings", PATCH_BODY),
            ("DELETE", "/api/settings/openrouter-key", ""),
            (
                "POST",
                "/api/settings/openrouter-key",
                r#"{"key":"sk-or-v1-attackerattacker"}"#,
            ),
            (
                "DELETE",
                "/api/settings/oauth-clients",
                r#"{"client_id":"x"}"#,
            ),
        ] {
            let (status, text) = f.send(request(method, uri, headers, body)).await;
            assert!(
                matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
                "{name} {method} {uri}: {status} {text}"
            );
            assert!(!text.contains("acme/one"), "{name} {method} {uri}");
        }
    }
    assert!(f.store.settings_list().await.unwrap().is_empty());
    assert!(f.deps.key.is_set());
}

#[tokio::test]
async fn admin_session_needs_same_origin_evidence_to_write() {
    let f = hosted().await;
    let jwt = f.jwt(ADMIN);
    let (status, _) = f
        .send(request(
            "PATCH",
            "/api/settings",
            &[("cf-access-jwt-assertion", &jwt)],
            PATCH_BODY,
        ))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, text) = f
        .send(request(
            "PATCH",
            "/api/settings",
            &[
                ("cf-access-jwt-assertion", &jwt),
                ("origin", "https://kt.example.test"),
            ],
            PATCH_BODY,
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(
        f.store.settings_list().await.unwrap(),
        vec![("judge.enabled".to_string(), "false".to_string())]
    );
}

#[tokio::test]
async fn read_never_returns_a_secret() {
    let f = hosted().await;
    let token = bearer(TOKEN);
    let (status, text) = f
        .send(request("GET", "/api/settings", &[(BEARER, &token)], ""))
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    for secret in [
        TOKEN,
        HUB_KEY,
        OR_KEY,
        MCP_SECRET,
        SOURCE_SECRET,
        "broker-password",
        &OR_KEY[OR_KEY.len() - 4..],
    ] {
        assert!(!text.contains(secret), "leaked {secret}");
    }
    let body: Value = serde_json::from_str(&text).unwrap();
    let set = |id: &str| {
        body["secrets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .map(|s| s["set"].as_bool().unwrap())
    };
    assert_eq!(set("openrouter"), Some(true));
    assert_eq!(set("admin_token"), Some(true));
    assert_eq!(body["sources"][0]["repos"], json!(["acme/one"]));
}

#[tokio::test]
async fn patch_persists_overrides_and_null_resets() {
    let f = solo().await;
    let patch = |body: &str| loopback("PATCH", "/api/settings", "127.0.0.1:8421", body);
    let (status, text) = f
        .send(patch(
            r#"{"changes":{"synthesizer.model":"a/b","repos.code":"Acme/Two, acme/one"}}"#,
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["sources"][0]["repos"], json!(["acme/one", "acme/two"]));
    assert_eq!(
        f.deps.overrides.get("synthesizer.model").as_deref(),
        Some("a/b")
    );
    let reloaded = Overrides::default();
    reloaded.load(f.store.settings_list().await.unwrap());
    assert_eq!(
        reloaded.get("repos.code").as_deref(),
        Some("acme/one,acme/two")
    );

    let (status, _) = f
        .send(patch(r#"{"changes":{"synthesizer.model":null}}"#))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(f.deps.overrides.get("synthesizer.model"), None);
}

#[tokio::test]
async fn patch_refuses_unsafe_keys_bad_values_and_writes_nothing() {
    let f = solo().await;
    for body in [
        r#"{"changes":{"feature.shared_write":false}}"#,
        r#"{"changes":{"feature.shared_write":null}}"#,
        r#"{"changes":{"storage.path":"/tmp/other.db"}}"#,
        r#"{"changes":{"repos.nope":"a/b"}}"#,
        r#"{"changes":{"judge.enabled":"yes"}}"#,
        r#"{"changes":{"repos.code":"a"}}"#,
        r#"{"changes":{"judge.enabled":true,"judge.model":"sk-or-v1-leakedleaked"}}"#,
        r#"{"changes":{}}"#,
        r#"not json sk-or-v1-leakedleaked"#,
    ] {
        let (status, text) = f
            .send(loopback("PATCH", "/api/settings", "localhost:8421", body))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(!text.contains("leaked"), "{text}");
    }
    assert!(f.store.settings_list().await.unwrap().is_empty());
}

#[tokio::test]
async fn solo_loopback_is_refused_when_rebound_proxied_or_cross_origin() {
    let f = solo().await;
    let (status, _) = f
        .send(loopback("GET", "/api/settings", "localhost:8421", ""))
        .await;
    assert_eq!(status, StatusCode::OK);

    let rebound = loopback("GET", "/api/settings", "evil.example.test", "");
    assert_eq!(f.send(rebound).await.0, StatusCode::UNAUTHORIZED);

    for (name, value) in [
        ("x-forwarded-for", "203.0.113.9"),
        ("origin", "http://evil.example.test"),
    ] {
        let mut req = loopback("PATCH", "/api/settings", "localhost:8421", PATCH_BODY);
        req.headers_mut().insert(name, value.parse().unwrap());
        let (status, _) = f.send(req).await;
        assert!(
            matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
            "{name}: {status}"
        );
    }
}

#[tokio::test]
async fn clearing_the_openrouter_key_removes_the_file() {
    let f = solo().await;
    let (status, text) = f
        .send(loopback(
            "DELETE",
            "/api/settings/openrouter-key",
            "localhost:8421",
            "",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(!f.dir.path().join("openrouter.key").exists());
    assert!(!f.deps.key.is_set());
    assert!(!text.contains(OR_KEY));
}

fn mcp_call(token: &str) -> Request<Body> {
    request(
        "POST",
        "/mcp",
        &[(BEARER, &bearer(token))],
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
    )
}

#[tokio::test]
async fn revoking_a_seat_makes_the_next_mcp_call_401() {
    let f = solo().await;
    let (_, token) = f
        .store
        .issue_agent_seat_token("codex", "laptop", "test")
        .await
        .unwrap();
    assert_eq!(f.send(mcp_call(&token)).await.0, StatusCode::OK);

    let (status, text) = f
        .send(loopback(
            "POST",
            "/api/agents/revoke",
            "localhost:8421",
            r#"{"codename":"codex","instance_id":"laptop"}"#,
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(f.send(mcp_call(&token)).await.0, StatusCode::UNAUTHORIZED);

    let (_, list) = f
        .send(loopback("GET", "/api/agents", "localhost:8421", ""))
        .await;
    let list: Value = serde_json::from_str(&list).unwrap();
    assert_eq!(list["agents"][0]["seats"][0]["instance_id"], "laptop");
    assert_eq!(list["agents"][0]["seats"][0]["revoked"], true);
    assert!(list["agents"][0]["seats"][0].get("key_hash").is_none());
}

fn oauth_tokens(agent_id: &str) -> NewOAuthTokens {
    NewOAuthTokens {
        client_id: "client-a".into(),
        agent_id: agent_id.into(),
        instance_id: "web".into(),
        resource: "https://api.example.test/mcp".into(),
        access_hash: crate::hashutil::sha256_hex("access-1"),
        refresh_hash: crate::hashutil::sha256_hex("refresh-1"),
    }
}

async fn client_and_grant(store: &dyn Store) -> String {
    let now = chrono::Utc::now();
    store
        .oauth_upsert_client(
            &crate::store::NewOAuthClient {
                client_id: "client-a".into(),
                kind: "dcr".into(),
                client_name: "Client A".into(),
                redirect_uris_json: r#"["http://127.0.0.1/cb"]"#.into(),
                metadata_json: "{}".into(),
                cache_expires_at: None,
            },
            now,
        )
        .await
        .unwrap();
    let (agent, _) = store
        .issue_agent_seat_token("devin", "web", "test")
        .await
        .unwrap();
    store
        .oauth_issue_tokens(&oauth_tokens(&agent.id), now)
        .await
        .unwrap();
    agent.id
}

async fn live_grants(store: &dyn Store, agent_id: &str) -> u64 {
    store
        .agent_access(chrono::Utc::now())
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.agent_id == agent_id)
        .unwrap()
        .live_grants
}

#[tokio::test]
async fn removing_an_oauth_client_revokes_its_tokens() {
    let f = solo().await;
    let agent = client_and_grant(f.store.as_ref()).await;
    assert_eq!(live_grants(f.store.as_ref(), &agent).await, 1);
    let remove = || {
        loopback(
            "DELETE",
            "/api/settings/oauth-clients",
            "localhost:8421",
            r#"{"client_id":"client-a"}"#,
        )
    };
    let (status, text) = f.send(remove()).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(live_grants(f.store.as_ref(), &agent).await, 0);
    assert!(f.store.oauth_list_clients().await.unwrap().is_empty());
    assert_eq!(f.send(remove()).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn regrant_rekeys_a_revoked_codename_and_leaves_old_grants_dead() {
    let f = solo().await;
    let store = f.store.as_ref();
    let agent_id = client_and_grant(store).await;
    assert!(
        store.register_agent("devin").await.is_err(),
        "a live codename is not silently rotated"
    );
    store.revoke_agent("devin", None).await.unwrap();

    let (id, key) = store.register_agent("Devin").await.unwrap();
    assert_eq!(id, agent_id);
    assert_eq!(f.send(mcp_call(&key)).await.0, StatusCode::OK);
    assert_eq!(live_grants(store, &agent_id).await, 0);

    // Re-minting the seat clears the seat's revocation, not the token family's.
    store
        .issue_agent_seat_token("devin", "web", "test")
        .await
        .unwrap();
    assert!(!store.list_agent_seats().await.unwrap()[0].revoked);
    assert_eq!(live_grants(store, &agent_id).await, 0);
}

#[tokio::test]
async fn source_stats_count_per_source() {
    let f = solo().await;
    assert!(f.store.source_stats().await.unwrap().is_empty());
    let (status, text) = f
        .send(loopback("GET", "/api/db/atoms", "localhost:8421", ""))
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["source_stats"], json!([]));
}

#[tokio::test]
async fn legacy_connect_routes_refuse_agents_viewers_and_rebinding() {
    let body = r#"{"key":"nope"}"#;
    let f = hosted().await;
    let (_, agent) = f
        .store
        .issue_agent_seat_token("codex", "a", "test")
        .await
        .unwrap();
    let agent = bearer(&agent);
    let viewer = f.jwt(VIEWER);
    let admin = f.jwt(ADMIN);
    for uri in ["/api/openrouter/key", "/api/openrouter/connect"] {
        for headers in [
            vec![(BEARER, agent.as_str())],
            vec![("cf-access-jwt-assertion", viewer.as_str())],
        ] {
            let (status, _) = f.send(request("POST", uri, &headers, body)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{uri} {headers:?}");
        }
    }
    // The admin still reaches the handler, which rejects this key's shape.
    let (status, _) = f
        .send(request(
            "POST",
            "/api/openrouter/key",
            &[
                ("cf-access-jwt-assertion", &admin),
                ("sec-fetch-site", "same-origin"),
            ],
            body,
        ))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let solo = solo().await;
    let rebound = loopback("POST", "/api/openrouter/key", "evil.example.test", body);
    assert_eq!(solo.send(rebound).await.0, StatusCode::FORBIDDEN);
    let local = loopback("POST", "/api/openrouter/key", "localhost:8421", body);
    assert_eq!(solo.send(local).await.0, StatusCode::BAD_REQUEST);
}

#[test]
fn shown_urls_lose_credentials_and_query() {
    for (raw, shown) in [
        (
            "https://u:p@host.test/x?api_key=abc#f",
            "https://host.test/x",
        ),
        ("u:p@host.test/x?k=1", "host.test/x"),
    ] {
        assert_eq!(super::strip_userinfo(raw), shown);
    }
}

#[test]
fn a_repo_list_matching_no_checkout_is_detected() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("Acme/One")).unwrap();
    assert!(!super::matches_no_checkout(
        dir.path(),
        "acme/one,acme/gone"
    ));
    assert!(super::matches_no_checkout(dir.path(), "acme/tpyo"));
    assert!(!super::matches_no_checkout(
        &dir.path().join("missing"),
        "a/b"
    ));
}

#[tokio::test]
async fn replacing_the_openrouter_key_writes_the_file_without_echo() {
    let f = hosted().await;
    let token = bearer(TOKEN);
    let new_key = "sk-or-v1-replacementreplacement";
    let (status, text) = f
        .send(request(
            "POST",
            "/api/settings/openrouter-key",
            &[(BEARER, &token)],
            &json!({ "key": new_key }).to_string(),
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(!text.contains(new_key));
    let stored = std::fs::read_to_string(f.dir.path().join("openrouter.key")).unwrap();
    assert_eq!(stored.trim(), new_key);
}

/// `POST` to both model-key routes; `peer` sets the socket address.
async fn model_key_statuses(
    f: &Fixture,
    headers: &[(&str, &str)],
    peer: Option<&str>,
) -> Vec<(&'static str, StatusCode)> {
    let mut out = Vec::new();
    for uri in ["/api/openrouter/key", "/api/openrouter/connect"] {
        let mut req = request("POST", uri, headers, r#"{"key":"nope"}"#);
        if let Some(peer) = peer {
            let addr: SocketAddr = peer.parse().unwrap();
            req.extensions_mut().insert(ConnectInfo(addr));
        }
        out.push((uri, f.send(req).await.0));
    }
    out
}

fn refused(status: StatusCode) -> bool {
    matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
}

#[tokio::test]
async fn model_key_routes_admit_only_admins() {
    // Both hub auth modes: `hub_api_auth` must not be what saves us.
    let shared = || WriteAuthConfig {
        mode: WriteMode::SharedClosed,
        ..write_config(Some(TOKEN))
    };
    let api_key = || HubGate {
        auth: HubAuth::ApiKey,
        api_keys: vec![HUB_KEY.into()],
        ..HubGate::default()
    };
    let cf_only = fixture_with(HubGate::default(), true, write_config(Some(TOKEN))).await;
    for (mode, f) in [
        ("api_key", hosted().await),
        ("cf only", cf_only),
        (
            "api_key, shared_write",
            fixture_with(api_key(), true, shared()).await,
        ),
        (
            "cf only, shared_write",
            fixture_with(HubGate::default(), true, shared()).await,
        ),
    ] {
        let store = f.store.as_ref();
        client_and_grant(store).await;
        let (_, revoked) = store
            .issue_agent_seat_token("codex", "gone", "test")
            .await
            .unwrap();
        store.revoke_agent("codex", Some("gone")).await.unwrap();
        let viewer = f.jwt(VIEWER);
        let admin = f.jwt(ADMIN);
        let revoked = bearer(&revoked);
        let oauth = bearer("access-1");
        let hub_key = bearer(HUB_KEY);
        let junk = bearer("junk");
        let token = bearer(TOKEN);
        let same = ("sec-fetch-site", "same-origin");
        let cases: Vec<(&str, Vec<(&str, &str)>)> = vec![
            ("anonymous", vec![]),
            (
                "cloudflare viewer with a junk bearer",
                vec![("cf-access-jwt-assertion", &viewer), (BEARER, &junk), same],
            ),
            ("revoked seat key", vec![(BEARER, &revoked)]),
            ("oauth access token", vec![(BEARER, &oauth)]),
            ("hub key", vec![(BEARER, &hub_key)]),
            (
                "admin session without same-origin evidence",
                vec![("cf-access-jwt-assertion", &admin)],
            ),
            (
                "admin session cross-origin",
                vec![
                    ("cf-access-jwt-assertion", &admin),
                    ("origin", "https://evil.example.test"),
                ],
            ),
            (
                "admin token cross-origin",
                vec![(BEARER, &token), ("origin", "https://evil.example.test")],
            ),
        ];
        for (name, headers) in &cases {
            for (uri, status) in model_key_statuses(&f, headers, Some("203.0.113.9:4000")).await {
                assert!(refused(status), "{mode}: {name} {uri}: {status}");
            }
        }
        for (name, headers) in [
            ("admin token", vec![(BEARER, token.as_str())]),
            (
                "cloudflare admin",
                vec![("cf-access-jwt-assertion", admin.as_str()), same],
            ),
        ] {
            for (uri, status) in model_key_statuses(&f, &headers, Some("203.0.113.9:4000")).await {
                assert!(!refused(status), "{mode}: {name} {uri}: {status}");
            }
        }
    }
}

#[tokio::test]
async fn model_key_routes_on_zero_auth_need_a_direct_loopback_peer() {
    let f = solo().await;
    for (uri, status) in model_key_statuses(&f, &[], Some("100.64.0.9:4000")).await {
        assert!(refused(status), "tailnet peer {uri}: {status}");
    }
    let local = loopback(
        "POST",
        "/api/openrouter/key",
        "localhost:8421",
        r#"{"key":"nope"}"#,
    );
    assert_eq!(f.send(local).await.0, StatusCode::BAD_REQUEST);
    for (name, value) in [
        ("x-forwarded-for", "203.0.113.9"),
        ("origin", "http://evil.example.test"),
    ] {
        let mut req = loopback(
            "POST",
            "/api/openrouter/key",
            "localhost:8421",
            r#"{"key":"nope"}"#,
        );
        req.headers_mut().insert(name, value.parse().unwrap());
        let status = f.send(req).await.0;
        assert!(refused(status), "{name}: {status}");
    }
}

#[tokio::test]
async fn the_admin_token_does_not_excuse_a_cross_origin_browser() {
    let f = hosted().await;
    let token = bearer(TOKEN);
    let (status, text) = f
        .send(request(
            "PATCH",
            "/api/settings",
            &[(BEARER, &token), ("origin", "https://evil.example.test")],
            PATCH_BODY,
        ))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(f.store.settings_list().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_failed_write_leaves_no_change_behind() {
    let f = solo().await;
    rusqlite::Connection::open(f.dir.path().join("store.db"))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE INSERT ON settings_overrides \
             WHEN NEW.key = 'synthesizer.model' BEGIN SELECT RAISE(ABORT, 'boom'); END;",
        )
        .unwrap();
    let (status, _) = f
        .send(loopback(
            "PATCH",
            "/api/settings",
            "localhost:8421",
            r#"{"changes":{"judge.enabled":false,"synthesizer.model":"a/b"}}"#,
        ))
        .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(f.store.settings_list().await.unwrap().is_empty());
    assert_eq!(f.deps.overrides.get("judge.enabled"), None);
}

#[tokio::test]
async fn an_env_off_switch_beats_a_stored_on_and_is_reported() {
    let _off = crate::testutil::EnvGuard::set("KURULTAI_FEATURE_WEB_SEARCH", "false");
    let f = solo().await;
    f.deps
        .overrides
        .set("feature.web_search", Some("true"))
        .unwrap();
    let (_, text) = f
        .send(loopback("GET", "/api/settings", "localhost:8421", ""))
        .await;
    let body: Value = serde_json::from_str(&text).unwrap();
    let row = body["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["key"] == "feature.web_search")
        .unwrap();
    assert_eq!(row["value"], false);
    assert_eq!(row["source"], "env");
    assert_eq!(row["env"], false);
    assert_eq!(row["stored"], "true");
}

#[test]
fn shown_urls_never_show_a_password_with_delimiters() {
    for raw in [
        "https://user:se?cret@host.test/x",
        "https://user:se#cret@host.test/x",
        "https://user:se/cret@host.test/x",
        "https://user:1234?secret@host.test/x",
        "https://user:1234#secret@host.test/x",
        "https://user:1234/secret@host.test/x",
        "user:se/cret@host.test",
    ] {
        let shown = super::strip_userinfo(raw);
        for part in ["se?", "se#", "se/", "cret", "1234", "user"] {
            assert!(!shown.contains(part), "{raw} -> {shown}");
        }
    }
    assert_eq!(
        super::strip_userinfo("https://user:p%3F%23%2F@host.test:8443/x?k=1"),
        "https://host.test:8443/x"
    );
    assert_eq!(
        super::strip_userinfo("https://host.test"),
        "https://host.test"
    );
}

#[tokio::test]
async fn a_mixed_case_entry_matches_a_mixed_case_checkout() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("OpenAI/Whisper")).unwrap();
    let mut config = config();
    config.sources[0].extra.insert(
        "root_path".into(),
        dir.path().to_string_lossy().into_owned(),
    );
    for typed in ["OpenAI/Whisper", "openai/whisper", "OPENAI/WHISPER"] {
        let stored = super::checked(Some(&config), "repos.code", &json!(typed)).await;
        assert_eq!(stored, Ok(Some("openai/whisper".into())), "{typed}");
    }
}

#[tokio::test]
async fn an_environment_key_refuses_a_key_file_write() {
    let hub = HubGate {
        auth: HubAuth::ApiKey,
        api_keys: vec![HUB_KEY.into()],
        ..HubGate::default()
    };
    let f = fixture_keyed(hub, true, write_config(Some(TOKEN)), true).await;
    let token = bearer(TOKEN);
    let response = f
        .app
        .clone()
        .oneshot(request(
            "POST",
            "/api/settings/openrouter-key",
            &[(BEARER, &token)],
            &json!({ "key": "sk-or-v1-replacementreplacement" }).to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let body = String::from_utf8_lossy(&body);
    assert!(body.contains("OPENROUTER_API_KEY"), "{body}");
    let stored = std::fs::read_to_string(f.dir.path().join("openrouter.key")).unwrap();
    assert_eq!(stored, OR_KEY);
}

/// A route that never checks who is calling is still gated by the router.
#[tokio::test]
async fn every_settings_route_is_admin_gated_by_the_router() {
    let hub = HubGate {
        auth: HubAuth::ApiKey,
        api_keys: vec![HUB_KEY.into()],
        ..HubGate::default()
    };
    let unchecked = Router::new().route(
        "/api/settings/unchecked",
        axum::routing::get(|| async { "open" }).post(|| async { "open" }),
    );
    let app: Router = super::gated(unchecked, hub).layer(Extension(write_config(Some(TOKEN))));
    let status = |req: Request<Body>| {
        let app = app.clone();
        async move { app.oneshot(req).await.unwrap().status() }
    };
    for method in ["GET", "POST"] {
        let uri = "/api/settings/unchecked";
        for headers in [vec![], vec![(BEARER, bearer(HUB_KEY))]] {
            let headers: Vec<_> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let got = status(request(method, uri, &headers, "")).await;
            assert_eq!(got, StatusCode::UNAUTHORIZED, "{method}");
        }
        let token = bearer(TOKEN);
        let got = status(request(method, uri, &[(BEARER, &token)], "")).await;
        assert_eq!(got, StatusCode::OK, "{method}");
    }
}
