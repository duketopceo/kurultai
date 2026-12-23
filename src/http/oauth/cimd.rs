//! Client resolution, including the guarded fetch of Client ID Metadata
//! Documents (plan 2026-12-22-002, KTD5).
//!
//! No HTTP route calls into this module: the authorize unit resolves clients
//! only after it has verified the approver, so anonymous callers cannot make
//! the server fetch a URL.

use super::clients::{clean_client_name, is_public_client, parse_redirect_uris};
use crate::store::{NewOAuthClient, OAuthClient, Store};
use crate::KurultaiError;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::dns::{Name, Resolve, Resolving};
use reqwest::header::{HeaderMap, ACCEPT, CACHE_CONTROL};
use reqwest::Url;
use serde_json::{Map, Value};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

/// Largest metadata document accepted.
const MAX_DOCUMENT_BYTES: usize = 64 * 1024;
const FETCH_TIMEOUT: Duration = Duration::from_secs(5);
const MIN_CACHE_SECS: u64 = 5 * 60;
const MAX_CACHE_SECS: u64 = 24 * 60 * 60;
const DEFAULT_CACHE_SECS: u64 = 60 * 60;
const MAX_CIMD_CLIENTS: u64 = 500;
/// Longest URL accepted as a `client_id`.
const MAX_CLIENT_ID_BYTES: usize = 2048;

/// DNS lookup seam, so tests can script what a host resolves to.
#[async_trait]
pub trait HostResolver: Send + Sync {
    async fn resolve(&self, host: &str, port: u16) -> std::io::Result<Vec<IpAddr>>;
}

/// The operating system resolver.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemResolver;

#[async_trait]
impl HostResolver for SystemResolver {
    async fn resolve(&self, host: &str, port: u16) -> std::io::Result<Vec<IpAddr>> {
        Ok(tokio::net::lookup_host((host, port))
            .await?
            .map(|a| a.ip())
            .collect())
    }
}

/// Fails every lookup. Installed under the pinned override so that a name the
/// override does not cover can never reach the system resolver.
struct RefuseResolver;

impl Resolve for RefuseResolver {
    fn resolve(&self, _: Name) -> Resolving {
        Box::pin(async { Err("unpinned DNS lookup refused".into()) })
    }
}

/// Limits applied to a metadata fetch. Production code can only build the
/// strict default.
#[derive(Debug, Clone, Copy)]
pub struct FetchPolicy {
    timeout: Duration,
    #[cfg(test)]
    loopback_http: bool,
}

impl Default for FetchPolicy {
    fn default() -> Self {
        Self {
            timeout: FETCH_TIMEOUT,
            #[cfg(test)]
            loopback_http: false,
        }
    }
}

impl FetchPolicy {
    /// Also permit `http` and loopback addresses, for local test servers.
    #[cfg(test)]
    fn test_loopback_http(timeout: Duration) -> Self {
        Self {
            timeout,
            loopback_http: true,
        }
    }

    fn allows_loopback_http(&self) -> bool {
        #[cfg(test)]
        {
            self.loopback_http
        }
        #[cfg(not(test))]
        {
            false
        }
    }
}

/// Which registration path produced a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientKind {
    Cimd,
    Dcr,
}

/// A client ready for the consent page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedClient {
    pub client_id: String,
    pub client_name: String,
    pub redirect_uris: Vec<String>,
    /// True for CIMD (the name is published at the `client_id` origin), false
    /// for self-registered DCR clients.
    pub verified: bool,
    pub kind: ClientKind,
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("invalid client_id: {0}")]
    InvalidClientId(&'static str),
    #[error("unknown client")]
    UnknownClient,
    #[error("client metadata host is not a public address")]
    AddressRefused,
    #[error("client metadata fetch failed: {0}")]
    Fetch(String),
    #[error("invalid client metadata document: {0}")]
    InvalidDocument(&'static str),
    #[error("client metadata cache is full")]
    CacheFull,
    #[error(transparent)]
    Store(#[from] KurultaiError),
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0
        || a == 10
        || a == 127
        || (a == 100 && (64..128).contains(&b))
        || (a == 169 && b == 254)
        || (a == 172 && (16..32).contains(&b))
        || (a == 192 && b == 0 && (c == 0 || c == 2))
        || (a == 192 && b == 88 && c == 99)
        || (a == 192 && b == 168)
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
        // Multicast, reserved and broadcast.
        || a >= 224)
}

fn embedded_v4(high: u16, low: u16) -> Ipv4Addr {
    let [a, b] = high.to_be_bytes();
    let [c, d] = low.to_be_bytes();
    Ipv4Addr::new(a, b, c, d)
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    match ip.segments() {
        // IPv4-mapped, IPv4-compatible (including `::` and `::1`) and NAT64.
        [0, 0, 0, 0, 0, 0 | 0xffff, h, l] | [0x64, 0xff9b, 0, 0, 0, 0, h, l] => {
            is_public_v4(embedded_v4(h, l))
        }
        // 6to4.
        [0x2002, h, l, ..] => is_public_v4(embedded_v4(h, l)),
        // IETF protocol assignments (Teredo, benchmarking) and documentation.
        [0x2001, b, ..] if b < 0x0200 || b == 0x0db8 => false,
        [0x3fff, b, ..] if b < 0x1000 => false,
        // Only global unicast (2000::/3) remains, which leaves out ULA,
        // link-local, multicast and the discard prefix.
        [a, ..] => a & 0xe000 == 0x2000,
    }
}

/// True only for globally routable unicast addresses.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

/// `max-age` from `Cache-Control`, clamped to [5 min, 24 h]; default 1 h.
fn cache_ttl_secs(headers: &HeaderMap) -> u64 {
    let directives: Vec<String> = headers
        .get_all(CACHE_CONTROL)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|d| d.trim().to_ascii_lowercase())
        .collect();
    if directives
        .iter()
        .any(|d| d == "no-store" || d == "no-cache")
    {
        return MIN_CACHE_SECS;
    }
    directives
        .iter()
        .find_map(|d| d.strip_prefix("max-age="))
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        // All digits, so a parse failure can only be overflow.
        .map(|n| n.parse().unwrap_or(u64::MAX))
        .unwrap_or(DEFAULT_CACHE_SECS)
        .clamp(MIN_CACHE_SECS, MAX_CACHE_SECS)
}

/// Single- or double-dot path segments, raw or percent-encoded.
fn has_dot_segments(raw: &str) -> bool {
    raw.split('?')
        .next()
        .unwrap_or_default()
        .split('/')
        .map(|s| s.to_ascii_lowercase().replace("%2e", "."))
        .any(|s| s == "." || s == "..")
}

fn transport_error(e: reqwest::Error) -> ClientError {
    ClientError::Fetch(e.without_url().to_string())
}

fn resolved_from_row(row: OAuthClient, kind: ClientKind) -> Result<ResolvedClient, ClientError> {
    let redirect_uris = serde_json::from_str(&row.redirect_uris_json).map_err(|e| {
        KurultaiError::Store(format!(
            "oauth client {}: redirect_uris: {e}",
            row.client_id
        ))
    })?;
    Ok(ResolvedClient {
        client_id: row.client_id,
        client_name: row.client_name,
        redirect_uris,
        verified: kind == ClientKind::Cimd,
        kind,
    })
}

fn fresh(row: &OAuthClient, now: DateTime<Utc>) -> bool {
    row.cache_expires_at
        .as_deref()
        .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
        .is_some_and(|expires| expires > now)
}

/// Resolves client IDs, fetching metadata documents when needed.
pub struct CimdFetcher {
    resolver: Arc<dyn HostResolver>,
    policy: FetchPolicy,
}

impl Default for CimdFetcher {
    fn default() -> Self {
        Self::new(Arc::new(SystemResolver), FetchPolicy::default())
    }
}

impl CimdFetcher {
    pub fn new(resolver: Arc<dyn HostResolver>, policy: FetchPolicy) -> Self {
        Self { resolver, policy }
    }

    fn is_cimd_id(&self, client_id: &str) -> bool {
        client_id.starts_with("https://")
            || (self.policy.allows_loopback_http() && client_id.starts_with("http://"))
    }

    /// Resolve a `client_id`. Call only after the approver has been verified:
    /// a URL client ID may trigger an outbound fetch.
    pub async fn resolve_client(
        &self,
        store: &dyn Store,
        client_id: &str,
        now: DateTime<Utc>,
    ) -> Result<ResolvedClient, ClientError> {
        if !self.is_cimd_id(client_id) {
            return match store.oauth_get_client(client_id).await? {
                Some(row) if row.kind == "dcr" => resolved_from_row(row, ClientKind::Dcr),
                _ => Err(ClientError::UnknownClient),
            };
        }
        let url = self.parse_client_url(client_id)?;
        let cached = store.oauth_get_client(client_id).await?;
        match cached {
            Some(row) if row.kind == "cimd" && fresh(&row, now) => {
                return resolved_from_row(row, ClientKind::Cimd);
            }
            Some(_) => {}
            None => {
                if store.oauth_count_clients("cimd").await? >= MAX_CIMD_CLIENTS {
                    return Err(ClientError::CacheFull);
                }
            }
        }
        let (client, record) = self.fetch_client(client_id, url, now).await?;
        store.oauth_upsert_client(&record, now).await?;
        Ok(client)
    }

    fn parse_client_url(&self, raw: &str) -> Result<Url, ClientError> {
        let invalid = ClientError::InvalidClientId;
        if raw.len() > MAX_CLIENT_ID_BYTES {
            return Err(invalid("too long"));
        }
        if raw
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        {
            return Err(invalid("contains whitespace or control characters"));
        }
        if raw.contains('#') {
            return Err(invalid("must not contain a fragment"));
        }
        if has_dot_segments(raw) {
            return Err(invalid("must not contain dot path segments"));
        }
        let url = Url::parse(raw).map_err(|_| invalid("not an absolute URL"))?;
        if url.scheme() != "https" && !self.policy.allows_loopback_http() {
            return Err(invalid("must use https"));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(invalid("must not contain userinfo"));
        }
        if url.path() == "/" || url.path().is_empty() {
            return Err(invalid("must have a path"));
        }
        Ok(url)
    }

    /// The address the fetch will connect to. Every address the host resolves
    /// to must be allowed; the first one is used.
    async fn checked_address(&self, url: &Url) -> Result<SocketAddr, ClientError> {
        let host = url
            .host_str()
            .ok_or(ClientError::InvalidClientId("missing host"))?;
        let port = url
            .port_or_known_default()
            .ok_or(ClientError::InvalidClientId("missing port"))?;
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        // A literal address is connected to directly, so check it as written.
        let addresses = match bare.parse::<IpAddr>() {
            Ok(ip) => vec![ip],
            Err(_) => self
                .resolver
                .resolve(host, port)
                .await
                .map_err(|e| ClientError::Fetch(format!("DNS lookup failed: {e}")))?,
        };
        let allowed = |ip: &IpAddr| {
            is_public_ip(*ip) || (self.policy.allows_loopback_http() && ip.is_loopback())
        };
        match addresses.first() {
            Some(first) if addresses.iter().all(allowed) => Ok(SocketAddr::new(*first, port)),
            _ => Err(ClientError::AddressRefused),
        }
    }

    /// GET the document from the checked address: no proxy, no redirects, no
    /// second DNS lookup, and a capped body.
    async fn download(&self, url: Url) -> Result<(HeaderMap, Vec<u8>), ClientError> {
        let address = self.checked_address(&url).await?;
        let host = url
            .host_str()
            .ok_or(ClientError::InvalidClientId("missing host"))?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .https_only(!self.policy.allows_loopback_http())
            .dns_resolver(Arc::new(RefuseResolver))
            .resolve(host, address)
            .build()
            .map_err(transport_error)?;
        let mut response = client
            .get(url)
            .header(ACCEPT, "application/json")
            .send()
            .await
            .map_err(transport_error)?;
        if response.status() != reqwest::StatusCode::OK {
            return Err(ClientError::Fetch(format!(
                "unexpected status {}",
                response.status().as_u16()
            )));
        }
        let too_large = || ClientError::Fetch("document is larger than 64 KB".into());
        if response
            .content_length()
            .is_some_and(|n| n > MAX_DOCUMENT_BYTES as u64)
        {
            return Err(too_large());
        }
        let headers = response.headers().clone();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
            if body.len() + chunk.len() > MAX_DOCUMENT_BYTES {
                return Err(too_large());
            }
            body.extend_from_slice(&chunk);
        }
        Ok((headers, body))
    }

    async fn fetch_client(
        &self,
        client_id: &str,
        url: Url,
        now: DateTime<Utc>,
    ) -> Result<(ResolvedClient, NewOAuthClient), ClientError> {
        let (headers, body) = tokio::time::timeout(self.policy.timeout, self.download(url))
            .await
            .map_err(|_| ClientError::Fetch("timed out".into()))??;
        let invalid = ClientError::InvalidDocument;
        let doc: Map<String, Value> =
            serde_json::from_slice(&body).map_err(|_| invalid("not a JSON object"))?;
        if doc.get("client_id").and_then(Value::as_str) != Some(client_id) {
            return Err(invalid("client_id does not match the document URL"));
        }
        let client_name = doc
            .get("client_name")
            .and_then(Value::as_str)
            .and_then(clean_client_name)
            .ok_or(invalid("client_name is required"))?;
        let redirect_uris = parse_redirect_uris(doc.get("redirect_uris")).map_err(invalid)?;
        if !is_public_client(&doc) {
            return Err(invalid("token_endpoint_auth_method must be \"none\""));
        }
        let ttl = chrono::Duration::seconds(cache_ttl_secs(&headers) as i64);
        let record = NewOAuthClient {
            client_id: client_id.to_string(),
            kind: "cimd".into(),
            client_name: client_name.clone(),
            redirect_uris_json: Value::from(redirect_uris.clone()).to_string(),
            metadata_json: Value::Object(doc).to_string(),
            cache_expires_at: Some(now + ttl),
        };
        let client = ResolvedClient {
            client_id: client_id.to_string(),
            client_name,
            redirect_uris,
            verified: true,
            kind: ClientKind::Cimd,
        };
        Ok((client, record))
    }
}

/// Resolve a `client_id` with the system resolver and the strict fetch policy.
/// Call only after the approver has been verified.
pub async fn resolve_client(
    store: &dyn Store,
    client_id: &str,
    now: DateTime<Utc>,
) -> Result<ResolvedClient, ClientError> {
    CimdFetcher::default()
        .resolve_client(store, client_id, now)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::SqliteVecStore;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::routing::get;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const PUBLIC_V4: IpAddr = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));
    const PRIVATE_V4: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5));
    const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

    #[test]
    fn is_public_ip_table() {
        let blocked = [
            "0.0.0.0",
            "0.1.2.3",
            "127.0.0.1",
            "127.255.255.254",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "100.127.255.255",
            "192.0.0.8",
            "192.0.2.1",
            "198.51.100.1",
            "203.0.113.1",
            "192.88.99.1",
            "198.18.0.1",
            "198.19.255.255",
            "224.0.0.1",
            "239.255.255.255",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:100.64.0.1",
            "::10.0.0.1",
            "64:ff9b::10.0.0.1",
            "64:ff9b:1::1",
            "100::1",
            "fc00::1",
            "fd7a:115c:a1e0::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
            "2001::1",
            "2001:2::1",
            "2001:db8::1",
            "2002:0a00:0001::1",
            "3fff::1",
            "4000::1",
        ];
        for raw in blocked {
            assert!(!is_public_ip(raw.parse().unwrap()), "{raw} must be blocked");
        }
        let public = [
            "1.1.1.1",
            "8.8.8.8",
            "93.184.216.34",
            "100.63.255.255",
            "100.128.0.1",
            "172.32.0.1",
            "2606:4700:4700::1111",
            "2a00:1450:4009::200e",
            "::ffff:8.8.8.8",
            "64:ff9b::8.8.8.8",
        ];
        for raw in public {
            assert!(is_public_ip(raw.parse().unwrap()), "{raw} must be public");
        }
    }

    /// Resolver that returns a scripted answer per call (the last repeats).
    struct Scripted {
        answers: Vec<Vec<IpAddr>>,
        calls: AtomicUsize,
        hosts: Mutex<Vec<String>>,
    }

    impl Scripted {
        fn new(answers: Vec<Vec<IpAddr>>) -> Arc<Self> {
            Arc::new(Self {
                answers,
                calls: AtomicUsize::new(0),
                hosts: Mutex::new(Vec::new()),
            })
        }
        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl HostResolver for Scripted {
        async fn resolve(&self, host: &str, _port: u16) -> std::io::Result<Vec<IpAddr>> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            self.hosts.lock().unwrap().push(host.to_string());
            Ok(self.answers[n.min(self.answers.len() - 1)].clone())
        }
    }

    fn fetcher(resolver: Arc<Scripted>) -> CimdFetcher {
        CimdFetcher::new(
            resolver,
            FetchPolicy::test_loopback_http(Duration::from_millis(500)),
        )
    }

    fn store() -> (SqliteVecStore, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteVecStore::open(dir.path().join("cimd.db"), 4).unwrap();
        (store, dir)
    }

    fn t0() -> DateTime<Utc> {
        "2026-12-22T12:00:00Z".parse().unwrap()
    }

    fn document(client_id: &str) -> Value {
        serde_json::json!({
            "client_id": client_id,
            "client_name": "Example MCP",
            "redirect_uris": ["http://127.0.0.1/callback", "https://example.com/cb"],
            "token_endpoint_auth_method": "none",
        })
    }

    /// Serve `respond(client_id_url)` at `/client.json`, counting hits.
    async fn serve<F, R>(respond: F) -> (String, Arc<AtomicUsize>)
    where
        F: Fn(String) -> R + Clone + Send + Sync + 'static,
        R: IntoResponse + Send + 'static,
    {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let url = format!("http://cimd.test:{port}/client.json");
        let hits = Arc::new(AtomicUsize::new(0));
        let (counter, id) = (Arc::clone(&hits), url.clone());
        let app = axum::Router::new()
            .route(
                "/client.json",
                get(move || {
                    counter.fetch_add(1, Ordering::SeqCst);
                    let res = respond(id.clone());
                    async move { res }
                }),
            )
            .route(
                "/elsewhere",
                get(|| async { "redirect target must never be requested" }),
            );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (url, hits)
    }

    async fn serve_document(
        patch: impl Fn(&mut Value) + Clone + Send + Sync + 'static,
    ) -> (String, Arc<AtomicUsize>) {
        serve(move |url| {
            let mut doc = document(&url);
            patch(&mut doc);
            doc.to_string()
        })
        .await
    }

    async fn resolve_once(url: &str) -> Result<ResolvedClient, ClientError> {
        let (store, _dir) = store();
        fetcher(Scripted::new(vec![vec![LOOPBACK]]))
            .resolve_client(&store, url, t0())
            .await
    }

    #[tokio::test]
    async fn valid_document_resolves_verified_and_is_cached_until_expiry() {
        let (url, hits) = serve_document(|_| {}).await;
        let (store, _dir) = store();
        let resolver = Scripted::new(vec![vec![LOOPBACK]]);
        let fetcher = fetcher(Arc::clone(&resolver));

        let client = fetcher.resolve_client(&store, &url, t0()).await.unwrap();
        assert!(client.verified);
        assert_eq!(client.kind, ClientKind::Cimd);
        assert_eq!(client.client_id, url);
        assert_eq!(client.client_name, "Example MCP");
        assert_eq!(client.redirect_uris.len(), 2);
        assert_eq!(resolver.hosts.lock().unwrap()[0], "cimd.test");

        let later = t0() + chrono::Duration::minutes(59);
        let cached = fetcher.resolve_client(&store, &url, later).await.unwrap();
        assert_eq!(cached, client);
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        let expired = t0() + chrono::Duration::minutes(61);
        fetcher.resolve_client(&store, &url, expired).await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn cache_control_max_age_is_clamped() {
        let ttl = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(CACHE_CONTROL, value.parse().unwrap());
            cache_ttl_secs(&headers)
        };
        assert_eq!(ttl("public, max-age=7200"), 7200);
        assert_eq!(ttl("max-age=1"), MIN_CACHE_SECS);
        assert_eq!(ttl("max-age=99999999999999999999"), MAX_CACHE_SECS);
        assert_eq!(ttl("no-store"), MIN_CACHE_SECS);
        assert_eq!(ttl("public"), DEFAULT_CACHE_SECS);
        assert_eq!(cache_ttl_secs(&HeaderMap::new()), DEFAULT_CACHE_SECS);
    }

    #[tokio::test]
    async fn invalid_documents_are_rejected() {
        let patches: [fn(&mut Value); 7] = [
            |d| d["client_id"] = "https://other.example.com/client.json".into(),
            |d| {
                d.as_object_mut().unwrap().remove("redirect_uris");
            },
            |d| d["redirect_uris"] = serde_json::json!([]),
            |d| d["redirect_uris"] = serde_json::json!(["http://example.com/cb"]),
            |d| {
                d.as_object_mut().unwrap().remove("client_name");
            },
            |d| d["client_name"] = "\u{0007}".into(),
            |d| d["token_endpoint_auth_method"] = "private_key_jwt".into(),
        ];
        for (i, patch) in patches.into_iter().enumerate() {
            let (url, _) = serve_document(patch).await;
            let err = resolve_once(&url).await.unwrap_err();
            assert!(
                matches!(err, ClientError::InvalidDocument(_)),
                "patch {i}: {err}"
            );
        }
        let (url, _) = serve(|_| "[1,2]").await;
        assert!(matches!(
            resolve_once(&url).await,
            Err(ClientError::InvalidDocument(_))
        ));
    }

    #[tokio::test]
    async fn bad_urls_are_refused_without_resolving_or_fetching() {
        let (store, _dir) = store();
        let resolver = Scripted::new(vec![vec![PUBLIC_V4]]);
        let production = CimdFetcher::new(resolver.clone(), FetchPolicy::default());
        for url in [
            "http://example.com/client.json",
            "https://example.com",
            "https://example.com/",
            "https://example.com/client.json#frag",
            "https://user:pw@example.com/client.json",
            "https://example.com/a/../client.json",
            "https://example.com/a/%2e%2e/client.json",
            "https://exa mple.com/client.json",
        ] {
            let err = production
                .resolve_client(&store, url, t0())
                .await
                .unwrap_err();
            assert!(
                matches!(
                    err,
                    ClientError::InvalidClientId(_) | ClientError::UnknownClient
                ),
                "{url}: {err}"
            );
        }
        assert_eq!(resolver.calls(), 0);
    }

    #[tokio::test]
    async fn redirect_response_is_refused() {
        let (url, hits) = serve(|_| (StatusCode::FOUND, [("location", "/elsewhere")])).await;
        let err = resolve_once(&url).await.unwrap_err();
        assert!(
            matches!(&err, ClientError::Fetch(m) if m.contains("302")),
            "{err}"
        );
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn oversized_body_is_refused() {
        let (url, _) =
            serve_document(|d| d["padding"] = "x".repeat(MAX_DOCUMENT_BYTES).into()).await;
        let err = resolve_once(&url).await.unwrap_err();
        assert!(
            matches!(&err, ClientError::Fetch(m) if m.contains("64 KB")),
            "{err}"
        );
    }

    #[tokio::test]
    async fn oversized_body_without_content_length_is_refused_while_streaming() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 1024];
            let _ = socket.read(&mut request).await;
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n")
                .await;
            let chunk = [b'x'; 8192];
            while socket.write_all(&chunk).await.is_ok() {}
        });
        let err = resolve_once(&format!("http://cimd.test:{port}/client.json"))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, ClientError::Fetch(m) if m.contains("64 KB")),
            "{err}"
        );
    }

    #[tokio::test]
    async fn slow_server_times_out() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let url = format!("http://cimd.test:{port}/client.json");
        let started = std::time::Instant::now();
        let err = resolve_once(&url).await.unwrap_err();
        assert!(
            matches!(&err, ClientError::Fetch(m) if m.contains("timed out")),
            "{err}"
        );
        assert!(started.elapsed() < Duration::from_secs(4));
        drop(listener);
    }

    #[tokio::test]
    async fn non_public_resolution_is_refused() {
        let (url, hits) = serve_document(|_| {}).await;
        let (store, _dir) = store();
        for answer in [
            vec![PRIVATE_V4],
            vec![PUBLIC_V4, PRIVATE_V4],
            vec![LOOPBACK, PRIVATE_V4],
            vec![],
        ] {
            let err = fetcher(Scripted::new(vec![answer.clone()]))
                .resolve_client(&store, &url, t0())
                .await
                .unwrap_err();
            assert!(
                matches!(err, ClientError::AddressRefused),
                "{answer:?}: {err}"
            );
        }
        assert_eq!(hits.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn production_policy_refuses_loopback_and_literal_private_hosts() {
        let resolver = Scripted::new(vec![vec![LOOPBACK]]);
        let production = CimdFetcher::new(resolver.clone(), FetchPolicy::default());
        let (store, _dir) = store();
        for url in [
            "https://rebind.example.com/client.json",
            "https://127.0.0.1/client.json",
            "https://2130706433/client.json",
            "https://[::1]/client.json",
            "https://[::ffff:169.254.169.254]/client.json",
        ] {
            let err = production
                .resolve_client(&store, url, t0())
                .await
                .unwrap_err();
            assert!(matches!(err, ClientError::AddressRefused), "{url}: {err}");
        }
        assert_eq!(resolver.calls(), 1, "IP literals are never resolved");
    }

    #[tokio::test]
    async fn checked_address_is_the_first_resolved_one_on_the_url_port() {
        let second: IpAddr = "1.1.1.1".parse().unwrap();
        let production = CimdFetcher::new(
            Scripted::new(vec![vec![PUBLIC_V4, second]]),
            FetchPolicy::default(),
        );
        for (url, port) in [
            ("https://example.com/c.json", 443),
            ("https://example.com:8443/c.json", 8443),
        ] {
            let url = Url::parse(url).unwrap();
            assert_eq!(
                production.checked_address(&url).await.unwrap(),
                SocketAddr::new(PUBLIC_V4, port)
            );
        }
    }

    #[tokio::test]
    async fn rebinding_resolver_cannot_move_the_connection() {
        // `cimd.test` has no real DNS entry, so reaching the server proves the
        // connection used the checked address rather than a second lookup.
        let (url, hits) = serve_document(|_| {}).await;
        let (store, _dir) = store();
        let resolver = Scripted::new(vec![vec![LOOPBACK], vec![PRIVATE_V4]]);
        fetcher(Arc::clone(&resolver))
            .resolve_client(&store, &url, t0())
            .await
            .unwrap();
        assert_eq!(resolver.calls(), 1);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn full_cache_refuses_new_clients_but_refreshes_known_ones() {
        let (known, known_hits) = serve_document(|_| {}).await;
        let (fresh, fresh_hits) = serve_document(|_| {}).await;
        let (store, _dir) = store();
        let fetcher = fetcher(Scripted::new(vec![vec![LOOPBACK]]));
        fetcher.resolve_client(&store, &known, t0()).await.unwrap();
        for i in 1..MAX_CIMD_CLIENTS {
            let client = NewOAuthClient {
                client_id: format!("https://seed.example.com/{i}"),
                kind: "cimd".into(),
                client_name: "seed".into(),
                redirect_uris_json: "[]".into(),
                metadata_json: "{}".into(),
                cache_expires_at: None,
            };
            store.oauth_upsert_client(&client, t0()).await.unwrap();
        }
        let later = t0() + chrono::Duration::days(2);
        assert!(matches!(
            fetcher.resolve_client(&store, &fresh, later).await,
            Err(ClientError::CacheFull)
        ));
        assert_eq!(fresh_hits.load(Ordering::SeqCst), 0);
        fetcher.resolve_client(&store, &known, later).await.unwrap();
        assert_eq!(known_hits.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn dcr_client_resolves_unverified_and_unknown_ids_fail() {
        let (store, _dir) = store();
        let client = NewOAuthClient {
            client_id: "dcr_abc".into(),
            kind: "dcr".into(),
            client_name: "Claude Code".into(),
            redirect_uris_json: r#"["http://127.0.0.1/cb"]"#.into(),
            metadata_json: "{}".into(),
            cache_expires_at: None,
        };
        store.oauth_upsert_client(&client, t0()).await.unwrap();

        let resolved = resolve_client(&store, "dcr_abc", t0()).await.unwrap();
        assert!(!resolved.verified);
        assert_eq!(resolved.kind, ClientKind::Dcr);
        assert_eq!(resolved.client_name, "Claude Code");
        assert_eq!(resolved.redirect_uris, vec!["http://127.0.0.1/cb"]);

        assert!(matches!(
            resolve_client(&store, "dcr_missing", t0()).await,
            Err(ClientError::UnknownClient)
        ));
    }
}
