//! RFC 9728 protected-resource metadata and RFC 8414 authorization-server metadata.

use super::OAuthConfig;
use crate::http::AppState;
use axum::extract::State;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/.well-known/oauth-protected-resource",
            get(protected_resource),
        )
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(protected_resource),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(authorization_server),
        )
}

pub(super) fn protected_resource_document(cfg: &OAuthConfig) -> Value {
    json!({
        "resource": cfg.resource(),
        "authorization_servers": [cfg.issuer],
        "bearer_methods_supported": ["header"],
    })
}

pub(super) fn authorization_server_document(cfg: &OAuthConfig) -> Value {
    json!({
        "issuer": cfg.issuer,
        "authorization_endpoint": cfg.authorization_endpoint(),
        "token_endpoint": cfg.token_endpoint(),
        "registration_endpoint": cfg.registration_endpoint(),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "client_id_metadata_document_supported": true,
    })
}

fn document_response(doc: Option<Value>) -> Response {
    match doc {
        Some(doc) => {
            let mut res = Json(doc).into_response();
            res.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            res
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn protected_resource(State(state): State<AppState>) -> Response {
    document_response(state.oauth.as_deref().map(protected_resource_document))
}

async fn authorization_server(State(state): State<AppState>) -> Response {
    document_response(state.oauth.as_deref().map(authorization_server_document))
}
