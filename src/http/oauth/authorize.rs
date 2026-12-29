//! `GET` and `POST /oauth/authorize`: the consent page.
//!
//! Order matters. The request must reach the human host, the caller must be a
//! browser approver, and only then is the client resolved (which may fetch a
//! URL). Nothing redirects until the `redirect_uri` is known to be registered.
//!
//! The form posts back only a single-use nonce, the decision and the codename.
//! Every OAuth parameter is read from the record the nonce points at.

use super::cimd::{resolve_client, ResolvedClient};
use super::clients::{is_native_redirect, redirect_uri_matches};
use super::{random_hex, OAuthConfig};
use crate::hashutil::sha256_hex;
use crate::http::agents::validate_codename;
use crate::http::approver::{browser_approver, browser_approver_among, ApproverRefusal};
use crate::http::device::{html_escape, same_origin_form_post};
use crate::http::AppState;
use crate::store::NewOAuthCode;
use axum::extract::rejection::{FormRejection, QueryRejection};
use axum::extract::{ConnectInfo, Form, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};
use chrono::{DateTime, Duration, Utc};
use reqwest::Url;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

/// How long a rendered consent page stays submittable.
const CONSENT_TTL: Duration = Duration::minutes(10);
const MAX_PENDING_CONSENTS: usize = 1000;
const MAX_CODENAME_CHARS: usize = 32;
/// An S256 challenge is 43 characters; 128 is the PKCE verifier ceiling.
const MAX_CODE_CHALLENGE_CHARS: usize = 128;
const FALLBACK_CODENAME: &str = "agent";

/// A consent page waiting for its decision.
#[derive(Debug, Clone)]
struct PendingConsent {
    approver: String,
    client: ResolvedClient,
    redirect_uri: String,
    code_challenge: String,
    state: Option<String>,
}

/// A consent and the time its nonce expires.
type ExpiringConsent = (PendingConsent, DateTime<Utc>);

/// Pending consents keyed by nonce, held in memory: a restart only means the
/// human reloads the page.
#[derive(Debug, Clone, Default)]
struct ConsentStore {
    pending: Arc<Mutex<HashMap<String, ExpiringConsent>>>,
}

impl ConsentStore {
    /// False when the store is full of unexpired entries.
    fn insert(&self, nonce: String, consent: PendingConsent, now: DateTime<Utc>) -> bool {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        if pending.len() >= MAX_PENDING_CONSENTS {
            pending.retain(|_, (_, expires_at)| *expires_at > now);
        }
        if pending.len() >= MAX_PENDING_CONSENTS {
            return false;
        }
        pending.insert(nonce, (consent, now + CONSENT_TTL));
        true
    }

    /// Consume an unexpired nonce issued to this approver.
    fn take(&self, nonce: &str, approver: &str, now: DateTime<Utc>) -> Option<PendingConsent> {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let (consent, expires_at) = pending.get(nonce)?;
        if *expires_at <= now {
            pending.remove(nonce);
            return None;
        }
        if consent.approver != approver {
            return None;
        }
        pending.remove(nonce).map(|(consent, _)| consent)
    }
}

#[derive(Debug, Clone, Default)]
struct ConsentState {
    consents: ConsentStore,
    /// Replaces `KURULTAI_ADMIN_EMAILS`, so tests need not touch the process
    /// environment.
    admins: Option<Arc<[String]>>,
}

pub(super) fn routes() -> Router<AppState> {
    routes_with(ConsentState::default())
}

fn routes_with(consent: ConsentState) -> Router<AppState> {
    Router::new()
        .route("/oauth/authorize", get(authorize_get).post(authorize_post))
        .route_layer(Extension(consent))
}

#[derive(Debug, Deserialize)]
struct AuthorizeQuery {
    response_type: Option<String>,
    client_id: Option<String>,
    redirect_uri: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    resource: Option<String>,
    state: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DecisionForm {
    #[serde(default)]
    nonce: String,
    #[serde(default)]
    action: String,
    #[serde(default)]
    codename: String,
    #[serde(default)]
    confirm_existing: String,
}

// ── Responses ───────────────────────────────────────────────────────────────

/// Headers every authorize response carries. `redirect` widens `form-action`,
/// which browsers also apply to the redirect that follows a form post.
fn guard(mut res: Response, redirect: Option<&Url>, referrer: &'static str) -> Response {
    let mut form_action = "'self'".to_string();
    if let Some(url) = redirect {
        form_action.push(' ');
        // CSP has no syntax for an IPv6 host, and an app scheme has no web
        // origin, so allow the scheme for both.
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_some_and(|h| h.starts_with('['))
        {
            form_action.push_str(url.scheme());
            form_action.push(':');
        } else {
            form_action.push_str(&url.origin().ascii_serialization());
        }
    }
    let csp = format!(
        "frame-ancestors 'none'; default-src 'none'; style-src 'unsafe-inline'; form-action {form_action}"
    );
    let csp = HeaderValue::from_str(&csp)
        .unwrap_or_else(|_| HeaderValue::from_static("frame-ancestors 'none'; default-src 'none'"));
    let headers = res.headers_mut();
    headers.insert(header::CONTENT_SECURITY_POLICY, csp);
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static(referrer));
    res
}

fn page(title: &str, body: &str) -> String {
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<style>
  :root {{ color-scheme: dark; --bg:#000; --fg:#ececf1; --mute:#8b8b99; --line:#26262e; --pur:#a78bfa; --card:#0b0b10; }}
  * {{ box-sizing: border-box; }}
  body {{ margin:0; background:var(--bg); color:var(--fg); font:15px/1.55 system-ui,-apple-system,Segoe UI,sans-serif; }}
  main {{ max-width: 560px; margin: 0 auto; padding: 40px 16px 80px; }}
  h1 {{ font-size: 24px; margin: 0 0 4px; letter-spacing: -.01em; }}
  p {{ margin: 8px 0; color: var(--mute); }}
  p strong, code {{ color: var(--fg); }}
  code {{ overflow-wrap: anywhere; }}
  section {{ background:var(--card); border:1px solid var(--line); border-radius:12px; padding:18px; margin:14px 0; }}
  .tag {{ font-size:11px; color:var(--pur); text-transform:uppercase; letter-spacing:.06em; }}
  .warn {{ color:#fbbf24; }}
  .err, .error {{ color:#f87171; }}
  input[type=text] {{ width:100%; background:#000; color:var(--fg); border:1px solid var(--line); border-radius:8px; padding:9px 10px; font:inherit; margin:6px 0 12px; }}
  button {{ background:var(--pur); color:#000; border:1px solid var(--pur); border-radius:8px; padding:9px 14px; font:inherit; font-weight:600; cursor:pointer; margin-right:8px; }}
  button.ghost {{ background:transparent; color:var(--fg); border-color:var(--line); }}
  button:focus-visible, input:focus-visible {{ outline:2px solid var(--pur); outline-offset:2px; }}
</style>
</head>
<body>
<main>
{body}
</main>
</body>
</html>"#
    )
}

fn html_response(status: StatusCode, html: String, redirect: Option<&Url>) -> Response {
    let res = (
        status,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response();
    // `same-origin`, not `no-referrer`: under `no-referrer` browsers send
    // `Origin: null` with the form post and the origin check would fail.
    guard(res, redirect, "same-origin")
}

/// A page that never redirects. `message` must be a fixed or trusted string.
fn error_page(status: StatusCode, message: &str) -> Response {
    let body = format!(
        "<h1>Cannot authorize this agent</h1>\n<p class=\"err\">{}</p>",
        html_escape(message)
    );
    html_response(status, page("Authorization error", &body), None)
}

fn refusal_page(refusal: ApproverRefusal) -> Response {
    error_page(refusal.status(), refusal.message())
}

/// 302 back to the client with `params`, `state` and `iss` appended.
fn redirect_back(
    redirect_uri: &str,
    params: &[(&str, &str)],
    state: Option<&str>,
    issuer: &str,
) -> Response {
    let target = Url::parse(redirect_uri).map(|mut url| {
        {
            let mut query = url.query_pairs_mut();
            query.extend_pairs(params);
            if let Some(state) = state {
                query.append_pair("state", state);
            }
            query.append_pair("iss", issuer);
        }
        url
    });
    let location = target
        .ok()
        .and_then(|url| Some((HeaderValue::from_str(url.as_str()).ok()?, url)));
    let Some((location, url)) = location else {
        tracing::warn!("oauth redirect_uri cannot be used as a Location");
        return error_page(
            StatusCode::BAD_REQUEST,
            "The redirect address is not valid.",
        );
    };
    let res = (StatusCode::FOUND, [(header::LOCATION, location)]).into_response();
    guard(res, Some(&url), "no-referrer")
}

// ── Request checks ──────────────────────────────────────────────────────────

/// True when `Host` names the human-facing host from configuration.
fn on_human_host(headers: &HeaderMap, cfg: &OAuthConfig) -> bool {
    let Some(host) = headers.get(header::HOST).and_then(|h| h.to_str().ok()) else {
        return false;
    };
    let Ok(public) = Url::parse(&cfg.public_url) else {
        return false;
    };
    let Some(name) = public.host_str() else {
        return false;
    };
    let authority = match public.port() {
        Some(port) => format!("{name}:{port}"),
        None => name.to_string(),
    };
    host.eq_ignore_ascii_case(&authority)
}

/// The configuration, once the request is known to be on the human host.
fn human_host_config<'a>(
    state: &'a AppState,
    headers: &HeaderMap,
) -> Result<&'a OAuthConfig, Box<Response>> {
    let Some(cfg) = state.oauth.as_deref() else {
        return Err(Box::new(error_page(
            StatusCode::NOT_FOUND,
            "OAuth is not configured.",
        )));
    };
    if !on_human_host(headers, cfg) {
        return Err(Box::new(error_page(
            StatusCode::BAD_REQUEST,
            "Authorization is not served on this host.",
        )));
    }
    Ok(cfg)
}

async fn approver_for(
    state: &AppState,
    consent: &ConsentState,
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
) -> Result<String, ApproverRefusal> {
    match consent.admins.as_deref() {
        Some(admins) => browser_approver_among(state, headers, peer, admins).await,
        None => browser_approver(state, headers, peer).await,
    }
}

/// The redirect error for bad request parameters, or `None` when they are fine.
fn parameter_error(
    query: &AuthorizeQuery,
    cfg: &OAuthConfig,
) -> Option<(&'static str, &'static str)> {
    if query.response_type.as_deref() != Some("code") {
        return Some((
            "unsupported_response_type",
            "response_type must be \"code\"",
        ));
    }
    let challenge = query.code_challenge.as_deref().unwrap_or_default();
    if challenge.is_empty() || challenge.len() > MAX_CODE_CHALLENGE_CHARS {
        return Some(("invalid_request", "a PKCE code_challenge is required"));
    }
    if query.code_challenge_method.as_deref() != Some("S256") {
        return Some(("invalid_request", "code_challenge_method must be \"S256\""));
    }
    if !query
        .resource
        .as_deref()
        .is_some_and(|r| cfg.is_resource(r))
    {
        return Some((
            "invalid_target",
            "resource must be this server's MCP endpoint",
        ));
    }
    None
}

// ── Codenames and secrets ───────────────────────────────────────────────────

/// Lowercase `[a-z0-9]` runs joined by `-`, at most 32 characters.
fn slugify(name: &str) -> String {
    let joined = name
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let cut: String = joined.chars().take(MAX_CODENAME_CHARS).collect();
    cut.trim_end_matches('-').to_string()
}

/// The slug of `client_name`, suffixed `-2`, `-3`, … while `taken` has it.
fn default_codename(client_name: &str, taken: &HashSet<String>) -> String {
    let slug =
        validate_codename(&slugify(client_name)).unwrap_or_else(|_| FALLBACK_CODENAME.to_string());
    if !taken.contains(&slug) {
        return slug;
    }
    let mut n: u64 = 2;
    loop {
        let suffix = format!("-{n}");
        let room = MAX_CODENAME_CHARS.saturating_sub(suffix.len());
        let base: String = slug.chars().take(room).collect();
        let candidate = format!("{}{suffix}", base.trim_end_matches('-'));
        if !taken.contains(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// The seat every grant from this approver to this client lives in.
fn seat_instance_id(client_id: &str, approver: &str) -> String {
    let digest = sha256_hex(&format!("{client_id}\n{approver}"));
    format!("oauth-{}", &digest[..16])
}

async fn agent_codenames(state: &AppState) -> crate::Result<HashSet<String>> {
    Ok(state
        .brain
        .store()
        .list_agents()
        .await?
        .into_iter()
        .map(|a| a.codename.to_ascii_lowercase())
        .collect())
}

fn store_failure(context: &str, e: crate::KurultaiError) -> Response {
    tracing::warn!(error = %e, context, "oauth authorization failed");
    error_page(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Something went wrong. Start the connection again.",
    )
}

// ── Consent page ────────────────────────────────────────────────────────────

/// What a re-rendered consent page adds to the first one.
#[derive(Default)]
struct Retry<'a> {
    codename: Option<&'a str>,
    error: Option<&'a str>,
    confirm_existing: Option<&'a str>,
}

fn consent_body(
    consent: &PendingConsent,
    nonce: &str,
    codename: &str,
    reenables: bool,
    retry: &Retry<'_>,
) -> String {
    let client = &consent.client;
    let redirect = Url::parse(&consent.redirect_uri).ok();
    let native = is_native_redirect(&consent.redirect_uri);

    let badge = if client.verified() {
        let origin = Url::parse(&client.client_id)
            .map(|u| u.origin().ascii_serialization())
            .unwrap_or_else(|_| client.client_id.clone());
        format!("Verified (CIMD: {})", html_escape(&origin))
    } else {
        "Unverified, self-registered".to_string()
    };

    let mut notices = String::new();
    if let Some(error) = retry.error {
        notices.push_str(&format!("<p class=\"error\">{}</p>\n", html_escape(error)));
    }
    if let Some(existing) = retry.confirm_existing {
        notices.push_str(&format!(
            "<p class=\"warn\">{} already exists — this client will share its identity and history. Approve again to confirm.</p>\n",
            html_escape(existing)
        ));
    }
    if reenables {
        notices.push_str(
            "<p class=\"warn\">You approved this client before and its seat is revoked; approving re-enables it.</p>\n",
        );
    }
    if native {
        notices.push_str(
            "<p class=\"warn\">Warning: this app runs on your computer; only approve if you just started this connection.</p>\n",
        );
    } else if !client.verified() {
        let host = redirect
            .as_ref()
            .and_then(Url::host_str)
            .unwrap_or("the redirect address");
        notices.push_str(&format!(
            "<p class=\"warn\">Warning: anyone can register this name; only approve if you recognize {}</p>\n",
            html_escape(host)
        ));
    }

    let confirm_field = retry.confirm_existing.map_or_else(String::new, |existing| {
        format!(
            "<input type=\"hidden\" name=\"confirm_existing\" value=\"{}\">\n",
            html_escape(existing)
        )
    });

    format!(
        r#"<h1>Authorize an agent</h1>
<p>Signed in as <strong>{approver}</strong></p>
<section>
<p><strong>{name}</strong></p>
<p class="tag">{badge}</p>
<p>Redirects to <code>{redirect_uri}</code></p>
<p>This agent gets <strong>read and write access</strong> to the knowledge base.</p>
{notices}</section>
<form method="post" action="/oauth/authorize">
<input type="hidden" name="nonce" value="{nonce}">
{confirm_field}<label for="codename">Agent codename</label>
<input type="text" id="codename" name="codename" maxlength="32" autocomplete="off" spellcheck="false" value="{codename}">
<button type="submit" name="action" value="approve">Approve</button>
<button type="submit" name="action" value="deny" class="ghost">Deny</button>
</form>"#,
        approver = html_escape(&consent.approver),
        name = html_escape(&client.client_name),
        redirect_uri = html_escape(&consent.redirect_uri),
        nonce = html_escape(nonce),
        codename = html_escape(codename),
    )
}

/// Render the consent page under a fresh nonce.
async fn render_consent(
    state: &AppState,
    consents: &ConsentStore,
    consent: PendingConsent,
    retry: Retry<'_>,
) -> Response {
    let seats = match state
        .brain
        .store()
        .oauth_seats_for_instance(&seat_instance_id(
            &consent.client.client_id,
            &consent.approver,
        ))
        .await
    {
        Ok(seats) => seats,
        Err(e) => return store_failure("seat lookup", e),
    };
    let previous = seats.first();
    // A returning client is offered the codename it already holds.
    let codename = match (retry.codename, previous) {
        (Some(typed), _) => typed.to_string(),
        (None, Some(seat)) => seat.codename.clone(),
        (None, None) => match agent_codenames(state).await {
            Ok(taken) => default_codename(&consent.client.client_name, &taken),
            Err(e) => return store_failure("agent list", e),
        },
    };
    let reenables = previous.is_some_and(|seat| seat.revoked);

    let now = Utc::now();
    let nonce = random_hex();
    let body = consent_body(&consent, &nonce, &codename, reenables, &retry);
    let redirect = Url::parse(&consent.redirect_uri).ok();
    if !consents.insert(nonce, consent, now) {
        return error_page(
            StatusCode::SERVICE_UNAVAILABLE,
            "Too many authorizations are waiting. Try again in a few minutes.",
        );
    }
    html_response(
        StatusCode::OK,
        page("Authorize an agent", &body),
        redirect.as_ref(),
    )
}

// ── Handlers ────────────────────────────────────────────────────────────────

async fn authorize_get(
    State(state): State<AppState>,
    Extension(consent): Extension<ConsentState>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    query: Result<Query<AuthorizeQuery>, QueryRejection>,
) -> Response {
    let cfg = match human_host_config(&state, &headers) {
        Ok(cfg) => cfg,
        Err(res) => return *res,
    };
    let peer = peer.map(|Extension(c)| c.0);
    let approver = match approver_for(&state, &consent, &headers, peer).await {
        Ok(approver) => approver,
        Err(refusal) => return refusal_page(refusal),
    };

    let Ok(Query(query)) = query else {
        return error_page(
            StatusCode::BAD_REQUEST,
            "The authorization request is malformed.",
        );
    };
    let (Some(client_id), Some(redirect_uri)) = (&query.client_id, &query.redirect_uri) else {
        return error_page(
            StatusCode::BAD_REQUEST,
            "The request is missing client_id or redirect_uri.",
        );
    };
    let store = state.brain.store();
    let client = match resolve_client(store.as_ref(), client_id, Utc::now()).await {
        Ok(client) => client,
        Err(e) => {
            tracing::warn!(error = %e, "oauth client could not be resolved");
            return error_page(
                StatusCode::BAD_REQUEST,
                "This client could not be identified.",
            );
        }
    };
    if !client
        .redirect_uris
        .iter()
        .any(|registered| redirect_uri_matches(registered, redirect_uri))
    {
        return error_page(
            StatusCode::BAD_REQUEST,
            "The redirect address is not registered for this client.",
        );
    }
    if let Some((error, description)) = parameter_error(&query, cfg) {
        // Anyone can register a remote address, so sending a browser there
        // without a decision would be an open redirect (RFC 9700 §4.11.2).
        if !client.verified() && !is_native_redirect(redirect_uri) {
            return error_page(
                StatusCode::BAD_REQUEST,
                &format!("The authorization request is not valid: {description}."),
            );
        }
        return redirect_back(
            redirect_uri,
            &[("error", error), ("error_description", description)],
            query.state.as_deref(),
            &cfg.issuer,
        );
    }

    let pending = PendingConsent {
        approver,
        client,
        redirect_uri: redirect_uri.clone(),
        code_challenge: query.code_challenge.unwrap_or_default(),
        state: query.state,
    };
    render_consent(&state, &consent.consents, pending, Retry::default()).await
}

async fn authorize_post(
    State(state): State<AppState>,
    Extension(consent): Extension<ConsentState>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    form: Result<Form<DecisionForm>, FormRejection>,
) -> Response {
    let cfg = match human_host_config(&state, &headers) {
        Ok(cfg) => cfg,
        Err(res) => return *res,
    };
    let peer = peer.map(|Extension(c)| c.0);
    let approver = match approver_for(&state, &consent, &headers, peer).await {
        Ok(approver) => approver,
        Err(refusal) => return refusal_page(refusal),
    };
    if !same_origin_form_post(&headers) {
        return error_page(StatusCode::FORBIDDEN, "Cross-origin request rejected.");
    }
    let Ok(Form(form)) = form else {
        return error_page(StatusCode::BAD_REQUEST, "The form is malformed.");
    };
    let approve = match form.action.as_str() {
        "approve" => true,
        "deny" => false,
        _ => return error_page(StatusCode::BAD_REQUEST, "Unknown decision."),
    };
    let Some(pending) = consent.consents.take(&form.nonce, &approver, Utc::now()) else {
        return error_page(
            StatusCode::BAD_REQUEST,
            "This authorization page expired or was already used. Start the connection again.",
        );
    };
    if !approve {
        return redirect_back(
            &pending.redirect_uri,
            &[
                ("error", "access_denied"),
                ("error_description", "the request was denied"),
            ],
            pending.state.as_deref(),
            &cfg.issuer,
        );
    }
    grant(&state, &consent.consents, cfg, pending, &form).await
}

/// Issue the seat and a single-use code, or ask again about the codename.
async fn grant(
    state: &AppState,
    consents: &ConsentStore,
    cfg: &OAuthConfig,
    pending: PendingConsent,
    form: &DecisionForm,
) -> Response {
    let codename = match validate_codename(&form.codename) {
        Ok(codename) => codename,
        Err(message) => {
            let retry = Retry {
                codename: Some(form.codename.trim()),
                error: Some(message),
                confirm_existing: None,
            };
            return render_consent(state, consents, pending, retry).await;
        }
    };
    let taken = match agent_codenames(state).await {
        Ok(taken) => taken,
        Err(e) => return store_failure("agent list", e),
    };
    let store = state.brain.store();
    let client_id = pending.client.client_id.as_str();
    let instance_id = seat_instance_id(client_id, &pending.approver);
    let seats = match store.oauth_seats_for_instance(&instance_id).await {
        Ok(seats) => seats,
        Err(e) => return store_failure("seat lookup", e),
    };
    // This approver's own seat for this client is not "another agent". A
    // revoked one qualifies only when the page announced its re-enabling.
    let own = seats.iter().enumerate().any(|(i, seat)| {
        seat.codename.eq_ignore_ascii_case(&codename) && (i == 0 || !seat.revoked)
    });
    if !own && taken.contains(&codename) && form.confirm_existing != codename {
        let retry = Retry {
            codename: Some(&codename),
            error: None,
            confirm_existing: Some(&codename),
        };
        return render_consent(state, consents, pending, retry).await;
    }

    // The seat key is discarded: OAuth tokens stand in for it.
    let agent = match store
        .issue_agent_seat_token(&codename, &instance_id, &pending.approver)
        .await
    {
        Ok((agent, _)) => agent,
        Err(e) => return store_failure("seat issue", e),
    };
    let now = Utc::now();
    if let Err(e) = store.oauth_mark_client_approved(client_id, now).await {
        return store_failure("mark approved", e);
    }
    let code = random_hex();
    let record = NewOAuthCode {
        code_hash: sha256_hex(&code),
        client_id: client_id.to_string(),
        agent_id: agent.id,
        instance_id,
        redirect_uri: pending.redirect_uri.clone(),
        code_challenge: pending.code_challenge.clone(),
        resource: cfg.resource(),
    };
    if let Err(e) = store.oauth_create_code(&record, now).await {
        return store_failure("code insert", e);
    }
    tracing::info!(
        approver = %pending.approver,
        codename = %codename,
        client_id = %client_id,
        "oauth client approved"
    );
    redirect_back(
        &pending.redirect_uri,
        &[("code", &code)],
        pending.state.as_deref(),
        &cfg.issuer,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::DaemonStatus;
    use crate::embed::NullEmbedder;
    use crate::http::cf_access::tests::{sign_as, test_gate, AUD, TEAM};
    use crate::http::{app_state, HubAuth, HubGate};
    use crate::mcp::brain::BrainService;
    use crate::metrics::MetricsRegistry;
    use crate::rerank::NullReranker;
    use crate::store::{NewOAuthClient, SqliteVecStore};
    use crate::synthesize::ExtractiveSynthesizer;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    const HOST: &str = "app.example.test";
    const REDIRECT: &str = "https://client.example.com/cb";

    fn pending(approver: &str) -> PendingConsent {
        PendingConsent {
            approver: approver.into(),
            client: ResolvedClient {
                client_id: "https://client.example.com/meta.json".into(),
                client_name: "Claude Code".into(),
                redirect_uris: vec![REDIRECT.into()],
                kind: crate::store::ClientKind::Cimd,
            },
            redirect_uri: REDIRECT.into(),
            code_challenge: "c".into(),
            state: None,
        }
    }

    #[test]
    fn slug_collapses_and_truncates() {
        assert_eq!(slugify("Claude Code"), "claude-code");
        assert_eq!(slugify("  --My  App (v2)!-- "), "my-app-v2");
        assert_eq!(slugify("日本語"), "");
        assert_eq!(slugify(&"a".repeat(40)), "a".repeat(32));
        assert_eq!(slugify(&format!("{} b", "a".repeat(31))), "a".repeat(31));
    }

    #[test]
    fn default_codename_falls_back_and_numbers() {
        let mut taken = HashSet::new();
        assert_eq!(default_codename("日本語", &taken), "agent");
        assert_eq!(default_codename("Luke", &taken), "agent");
        taken.insert("cursor".to_string());
        taken.insert("cursor-2".to_string());
        assert_eq!(default_codename("Cursor", &taken), "cursor-3");
        let long = "a".repeat(32);
        taken.insert(long.clone());
        let next = default_codename(&long, &taken);
        assert_eq!(next, format!("{}-2", "a".repeat(30)));
        assert!(validate_codename(&next).is_ok());
    }

    #[test]
    fn nonce_is_single_use_bound_and_expiring() {
        let store = ConsentStore::default();
        let now = Utc::now();
        assert!(store.insert("n".into(), pending("a@x"), now));
        assert!(store.take("n", "b@x", now).is_none());
        assert!(store.take("n", "a@x", now).is_some());
        assert!(store.take("n", "a@x", now).is_none());
        assert!(store.insert("m".into(), pending("a@x"), now));
        assert!(store.take("m", "a@x", now + CONSENT_TTL).is_none());
    }

    #[test]
    fn full_consent_store_evicts_expired_before_refusing() {
        let store = ConsentStore::default();
        let now = Utc::now();
        for i in 0..MAX_PENDING_CONSENTS {
            assert!(store.insert(i.to_string(), pending("a"), now));
        }
        assert!(!store.insert("x".into(), pending("a"), now));
        let later = now + CONSENT_TTL;
        assert!(store.insert("x".into(), pending("a"), later));
    }

    #[test]
    fn verified_client_page_names_its_origin_without_dcr_warning() {
        let html = consent_body(
            &pending("a@x"),
            "n",
            "claude-code",
            false,
            &Retry::default(),
        );
        assert!(html.contains("Verified (CIMD: https://client.example.com)"));
        assert!(!html.contains("anyone can register this name"));
        assert!(!html.contains("Unverified"));
    }

    #[test]
    fn ipv6_loopback_redirect_is_allowed_by_scheme() {
        let url = Url::parse("http://[::1]:9/cb").unwrap();
        let res = guard(StatusCode::OK.into_response(), Some(&url), "no-referrer");
        let csp = res.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap();
        assert!(csp.ends_with("form-action 'self' http:"), "{csp}");
    }

    // ── Cloudflare Access approver ────────────────────────────────────────

    struct AccessApp {
        app: Router,
        jwt: String,
        /// A second verified identity, `second@example.test`.
        other_jwt: String,
        store: Arc<dyn crate::store::Store>,
        _dir: tempfile::TempDir,
    }

    async fn access_app(admins: &[&str], auth: HubAuth) -> AccessApp {
        let consent = ConsentState {
            admins: Some(admins.iter().map(|a| a.to_string()).collect()),
            ..ConsentState::default()
        };
        access_app_with(routes_with(consent), auth).await
    }

    async fn access_app_with(router: Router<AppState>, auth: HubAuth) -> AccessApp {
        let dir = tempfile::tempdir().unwrap();
        let store: Arc<dyn crate::store::Store> =
            Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
        store
            .oauth_upsert_client(
                &NewOAuthClient {
                    client_id: "dcr_a".into(),
                    kind: "dcr".into(),
                    client_name: "Claude Code".into(),
                    redirect_uris_json: format!("[\"{REDIRECT}\"]"),
                    metadata_json: "{}".into(),
                    cache_expires_at: None,
                },
                Utc::now(),
            )
            .await
            .unwrap();
        let brain = BrainService::new(
            Arc::clone(&store),
            Arc::new(NullEmbedder::new(4)),
            Arc::new(NullReranker::new()),
            Arc::new(ExtractiveSynthesizer::new()),
        );
        let gate = test_gate();
        let jwt = sign_as(&gate.enc, AUD, TEAM, "owner@example.test");
        let other_jwt = sign_as(&gate.enc, AUD, TEAM, "second@example.test");
        let hub = HubGate {
            auth,
            cf_access: Some(Arc::new(gate.cf)),
            ..HubGate::default()
        };
        let mut state = app_state(
            Arc::new(brain),
            Arc::new(DaemonStatus::default()),
            MetricsRegistry::shared(),
            hub,
        );
        state.oauth = Some(Arc::new(OAuthConfig {
            issuer: "https://api.example.test".into(),
            public_url: format!("https://{HOST}"),
        }));
        AccessApp {
            app: router.with_state(state),
            jwt,
            other_jwt,
            store,
            _dir: dir,
        }
    }

    fn get_request(headers: &[(&str, &str)]) -> Request<Body> {
        let mut url = Url::parse("http://x.test/oauth/authorize").unwrap();
        url.query_pairs_mut().extend_pairs([
            ("response_type", "code"),
            ("client_id", "dcr_a"),
            ("redirect_uri", REDIRECT),
            ("code_challenge", "challenge"),
            ("code_challenge_method", "S256"),
            ("resource", "https://api.example.test/mcp"),
        ]);
        let mut builder = Request::get(format!(
            "/oauth/authorize?{}",
            url.query().unwrap_or_default()
        ))
        .header("host", HOST);
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        builder.body(Body::empty()).unwrap()
    }

    async fn read(res: Response) -> String {
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
            .await
            .unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    async fn assert_refused(app: &Router, req: Request<Body>, status: StatusCode) {
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), status);
        assert!(res.headers().get(header::LOCATION).is_none());
        assert_eq!(res.headers()[header::X_FRAME_OPTIONS], "DENY");
        assert!(!read(res).await.contains("name=\"nonce\""));
    }

    #[tokio::test]
    async fn access_requires_a_verified_jwt() {
        let t = access_app(&[], HubAuth::None).await;
        for headers in [
            &[][..],
            &[("cf-access-user-email", "owner@example.test")][..],
            &[("cf-access-jwt-assertion", "not.a.jwt")][..],
            &[("authorization", "Bearer hub-key")][..],
        ] {
            assert_refused(&t.app, get_request(headers), StatusCode::UNAUTHORIZED).await;
        }
        // A loopback peer is not an identity once Access is configured.
        let mut req = get_request(&[]);
        req.extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 1))));
        assert_refused(&t.app, req, StatusCode::UNAUTHORIZED).await;
    }

    #[tokio::test]
    async fn access_identity_outside_admin_list_is_forbidden() {
        let t = access_app(&["someone-else@example.test"], HubAuth::ApiKey).await;
        let req = get_request(&[("cf-access-jwt-assertion", &t.jwt)]);
        assert_refused(&t.app, req, StatusCode::FORBIDDEN).await;
    }

    #[tokio::test]
    async fn listed_admin_sees_consent_and_post_is_rechecked() {
        let t = access_app(&["owner@example.test"], HubAuth::ApiKey).await;
        let req = get_request(&[("cf-access-jwt-assertion", &t.jwt)]);
        let res = t.app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let html = read(res).await;
        assert!(html.contains("owner@example.test"));
        let nonce = html
            .split("name=\"nonce\" value=\"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .unwrap()
            .to_string();

        let post = |jwt: Option<&str>| {
            let mut builder = Request::post("/oauth/authorize")
                .header("host", HOST)
                .header("origin", format!("https://{HOST}"))
                .header("content-type", "application/x-www-form-urlencoded");
            if let Some(jwt) = jwt {
                builder = builder.header("cf-access-jwt-assertion", jwt);
            }
            builder
                .body(Body::from(format!(
                    "nonce={nonce}&action=approve&codename=claude-code"
                )))
                .unwrap()
        };
        assert_refused(&t.app, post(None), StatusCode::UNAUTHORIZED).await;
        assert!(t.store.list_agents().await.unwrap().is_empty());
        let res = t.app.clone().oneshot(post(Some(&t.jwt))).await.unwrap();
        assert_eq!(res.status(), StatusCode::FOUND);
    }

    fn hidden_value(html: &str, name: &str) -> String {
        html.split(&format!("name=\"{name}\""))
            .nth(1)
            .and_then(|s| s.split("value=\"").nth(1))
            .and_then(|s| s.split('"').next())
            .unwrap()
            .to_string()
    }

    #[tokio::test]
    async fn each_approver_gets_a_separate_seat_on_the_same_client() {
        let t = access_app(&[], HubAuth::None).await;
        let page_for = |jwt: String| {
            let app = t.app.clone();
            async move {
                let req = get_request(&[("cf-access-jwt-assertion", &jwt)]);
                read(app.oneshot(req).await.unwrap()).await
            }
        };
        let approve = |jwt: String, html: String, codename: &'static str| {
            let app = t.app.clone();
            async move {
                let req = Request::post("/oauth/authorize")
                    .header("host", HOST)
                    .header("origin", format!("https://{HOST}"))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cf-access-jwt-assertion", jwt)
                    .body(Body::from(format!(
                        "nonce={}&action=approve&codename={codename}",
                        hidden_value(&html, "nonce")
                    )))
                    .unwrap();
                app.oneshot(req).await.unwrap()
            }
        };
        let instance_of = |res: Response| {
            let store = Arc::clone(&t.store);
            async move {
                assert_eq!(res.status(), StatusCode::FOUND);
                let location = res.headers()[header::LOCATION].to_str().unwrap();
                let code = Url::parse(location)
                    .unwrap()
                    .query_pairs()
                    .find(|(k, _)| k == "code")
                    .unwrap()
                    .1
                    .into_owned();
                store
                    .oauth_take_code(&sha256_hex(&code), Utc::now())
                    .await
                    .unwrap()
                    .unwrap()
                    .instance_id
            }
        };

        let html = page_for(t.jwt.clone()).await;
        let first = instance_of(approve(t.jwt.clone(), html, "first-agent").await).await;

        let html = page_for(t.other_jwt.clone()).await;
        assert!(!html.contains("first-agent"), "{html}");
        assert_eq!(hidden_value(&html, "codename"), "claude-code");
        let second = instance_of(approve(t.other_jwt.clone(), html, "claude-code").await).await;

        assert_ne!(first, second);
        assert_eq!(
            hidden_value(&page_for(t.jwt.clone()).await, "codename"),
            "first-agent"
        );
    }

    /// The mounted [`routes`] read the admin list from the environment. It is
    /// set on a child copy of this test binary, never on this process.
    #[tokio::test]
    async fn production_routes_enforce_the_admin_env_list() {
        const CHILD: &str = "KURULTAI_TEST_ADMIN_ENV_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "http::oauth::authorize::tests::production_routes_enforce_the_admin_env_list",
                ])
                .env(CHILD, "1")
                .env("KURULTAI_ADMIN_EMAILS", "someone-else@example.test")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "{stdout}");
            assert!(stdout.contains("1 passed"), "{stdout}");
            return;
        }
        let t = access_app_with(routes(), HubAuth::None).await;
        let req = get_request(&[("cf-access-jwt-assertion", &t.jwt)]);
        assert_refused(&t.app, req, StatusCode::FORBIDDEN).await;
    }
}
