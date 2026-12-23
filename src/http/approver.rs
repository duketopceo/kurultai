//! Who counts as a human approver.
//!
//! The pieces here are shared by `/connect`, the agent-token API and the OAuth
//! consent page. The consent page uses [`browser_approver`], which accepts only
//! what a browser can prove: a verified Cloudflare Access JWT, or a direct
//! loopback connection. Bearer tokens, hub API keys, the admin token and a
//! bare `cf-access-user-email` header are never enough.

use super::auth::HubAuth;
use super::cf_access::CfAccess;
use super::AppState;
use axum::http::{HeaderMap, StatusCode};
use std::net::SocketAddr;

/// Who is allowed to approve a `/connect` request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ApproverGate {
    /// Cloudflare Access configured — require a verified Access JWT.
    CfAccess,
    /// Hub API-key auth configured — require a valid hub/admin bearer.
    Hub,
    /// Nothing configured (default solo daemon) — loopback peers only.
    Loopback,
}

pub(crate) fn approver_gate(cf_configured: bool, auth: HubAuth) -> ApproverGate {
    if cf_configured {
        ApproverGate::CfAccess
    } else if auth == HubAuth::ApiKey {
        ApproverGate::Hub
    } else {
        ApproverGate::Loopback
    }
}

/// Why a browser request was not accepted as an approver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ApproverRefusal {
    /// Access is configured and the request carries no verified JWT.
    AccessRequired,
    /// The verified identity is not in `KURULTAI_ADMIN_EMAILS`.
    NotAdmin,
    /// Hub API-key auth without Access: a browser cannot identify itself.
    NoBrowserIdentity,
    /// Local mode and the request is not a direct loopback connection.
    NotLoopback,
}

impl ApproverRefusal {
    pub(crate) fn status(self) -> StatusCode {
        match self {
            Self::AccessRequired | Self::NotLoopback => StatusCode::UNAUTHORIZED,
            Self::NotAdmin | Self::NoBrowserIdentity => StatusCode::FORBIDDEN,
        }
    }

    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::AccessRequired => "Sign in through Cloudflare Access to approve an agent.",
            Self::NotAdmin => "Your account is not allowed to approve agents.",
            Self::NoBrowserIdentity => {
                "This server cannot identify a browser user. Configure Cloudflare Access to approve agents."
            }
            Self::NotLoopback => "Agents can only be approved from the machine running Kurultai.",
        }
    }
}

/// Identity from a verified Access JWT: the email, else `cf:<sub>`.
pub(crate) async fn cf_access_identity(cf: &CfAccess, headers: &HeaderMap) -> Option<String> {
    let identity = cf.verify_headers(headers).await?;
    Some(
        identity
            .email
            .unwrap_or_else(|| format!("cf:{}", identity.sub)),
    )
}

/// True for a loopback peer that did not arrive through a proxy. A reverse
/// proxy or tunnel sidecar makes remote clients appear loopback, so any
/// forwarding header disqualifies the request.
pub(crate) fn is_direct_loopback(headers: &HeaderMap, peer: Option<SocketAddr>) -> bool {
    let proxied = [
        "x-forwarded-for",
        "x-real-ip",
        "cf-connecting-ip",
        "forwarded",
    ]
    .iter()
    .any(|h| headers.contains_key(*h));
    !proxied && peer.is_some_and(|p| p.ip().is_loopback())
}

/// True when the admin list is empty or names this approver.
pub(crate) fn admin_permits(approver: &str, admins: &[String]) -> bool {
    admins.is_empty() || super::hey::email_in_admin_list(Some(approver), admins)
}

/// The human behind a browser request, checked against `admins` when Access is
/// configured.
pub(crate) async fn browser_approver_among(
    state: &AppState,
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
    admins: &[String],
) -> Result<String, ApproverRefusal> {
    match approver_gate(state.hub.cf_access.is_some(), state.hub.auth) {
        ApproverGate::CfAccess => {
            let cf = state
                .hub
                .cf_access
                .as_ref()
                .ok_or(ApproverRefusal::AccessRequired)?;
            let approver = cf_access_identity(cf, headers)
                .await
                .ok_or(ApproverRefusal::AccessRequired)?;
            if admin_permits(&approver, admins) {
                Ok(approver)
            } else {
                Err(ApproverRefusal::NotAdmin)
            }
        }
        ApproverGate::Hub => Err(ApproverRefusal::NoBrowserIdentity),
        ApproverGate::Loopback => {
            if is_direct_loopback(headers, peer) {
                Ok("loopback".to_string())
            } else {
                Err(ApproverRefusal::NotLoopback)
            }
        }
    }
}

/// [`browser_approver_among`] with the admin list from `KURULTAI_ADMIN_EMAILS`.
pub(crate) async fn browser_approver(
    state: &AppState,
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
) -> Result<String, ApproverRefusal> {
    let admins = super::hey::admin_emails_from_env();
    browser_approver_among(state, headers, peer, &admins).await
}
