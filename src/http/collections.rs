//! Typed collection REST routes (plan 2026-12-22-001 U1).
//!
//! Hub keys are refused on every collections route (#115): schemas are
//! store-global and these routes are not team-aware yet. Writes carry the same
//! write-provenance context as `/api/remember`, so in solo mode agents can
//! write rows over HTTP with per-agent attribution (R5). Under `SharedClosed`,
//! every mutating collection route requires the admin token.

use super::auth::{HubCallerContext, MaybeHubPrincipal};
use super::{json_error, refuse_hub_key_unscoped, refuse_scoped_seat, AppState};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Json;
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
use uuid::Uuid;

use crate::collections::{
    self, Collection, CollectionUpdate, CollectionsError, Row, RowFilter, RowInput, RowQuery,
    RowQueryResult,
};
use crate::receipts::{self, ReceiptImportReport, ReceiptInput, CONTEXT_TOMBSTONE_SLUG};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/collections", get(list).post(create))
        .route(
            "/api/collections/context_tombstone/receipts/import",
            axum::routing::post(import_receipts),
        )
        .route(
            "/api/collections/{slug}",
            get(get_one).patch(update).delete(delete_one),
        )
        .route(
            "/api/collections/{slug}/rows",
            get(list_rows).post(upsert_row),
        )
        .route(
            "/api/collections/{slug}/rows/{row_id}",
            get(get_row).delete(delete_row),
        )
}

type ApiError = (StatusCode, Json<serde_json::Value>);

fn map_err(e: CollectionsError, request_id: &str) -> ApiError {
    let status = match &e {
        CollectionsError::Validation(_) => StatusCode::BAD_REQUEST,
        CollectionsError::NotFound(_) => StatusCode::NOT_FOUND,
        CollectionsError::Conflict(_) => StatusCode::CONFLICT,
        CollectionsError::Unsupported(_) => StatusCode::NOT_IMPLEMENTED,
        CollectionsError::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    let message = match &e {
        CollectionsError::Unsupported(_) => {
            "collections are not supported on this store".to_string()
        }
        CollectionsError::Store(inner) => {
            tracing::error!(error = %inner, "collection store error");
            "collection store error".to_string()
        }
        other => other.to_string(),
    };
    json_error(status, message, request_id)
}

async fn list(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
) -> Result<Json<serde_json::Value>, ApiError> {
    let request_id = Uuid::new_v4().to_string();
    refuse_hub_key_unscoped(&principal, "collections", &request_id)?;
    state.status.touch_client_activity();
    let defs = collections::list_collections(state.brain.store().as_ref())
        .await
        .map_err(|e| map_err(e, &request_id))?;
    Ok(Json(serde_json::json!({ "collections": defs })))
}

async fn create(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    Json(body): Json<Collection>,
) -> Result<Json<Collection>, ApiError> {
    let request_id = Uuid::new_v4().to_string();
    refuse_hub_key_unscoped(&principal, "collections", &request_id)?;
    state.status.touch_client_activity();
    let created = collections::create_collection(state.brain.store().as_ref(), body)
        .await
        .map_err(|e| map_err(e, &request_id))?;
    Ok(Json(created))
}

async fn get_one(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    Path(slug): Path<String>,
) -> Result<Json<Collection>, ApiError> {
    let request_id = Uuid::new_v4().to_string();
    refuse_hub_key_unscoped(&principal, "collections", &request_id)?;
    state.status.touch_client_activity();
    match collections::get_collection(state.brain.store().as_ref(), &slug)
        .await
        .map_err(|e| map_err(e, &request_id))?
    {
        Some(c) => Ok(Json(c)),
        None => Err(map_err(
            CollectionsError::NotFound(format!("collection '{slug}' not found")),
            &request_id,
        )),
    }
}

async fn update(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Json(body): Json<CollectionUpdate>,
) -> Result<Json<Collection>, ApiError> {
    let request_id = Uuid::new_v4().to_string();
    refuse_hub_key_unscoped(&principal, "collections", &request_id)?;
    state.status.touch_client_activity();
    let ctx = super::http_write_context(&principal, &headers, None);
    let embedder = state.brain.embedder();
    let updated = collections::update_collection(
        state.brain.store().as_ref(),
        Some(embedder.as_ref()),
        &ctx,
        &slug,
        body,
    )
    .await
    .map_err(|e| map_err(e, &request_id))?;
    Ok(Json(updated))
}

#[derive(Debug, Deserialize)]
struct DeleteQuery {
    #[serde(default)]
    force: Option<bool>,
}

async fn delete_one(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    Path(slug): Path<String>,
    Query(query): Query<DeleteQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let request_id = Uuid::new_v4().to_string();
    refuse_hub_key_unscoped(&principal, "collections", &request_id)?;
    state.status.touch_client_activity();
    collections::delete_collection(
        state.brain.store().as_ref(),
        &slug,
        query.force.unwrap_or(false),
        principal.team_id(),
    )
    .await
    .map_err(|e| map_err(e, &request_id))?;
    Ok(Json(serde_json::json!({ "deleted": true, "slug": slug })))
}

#[derive(Debug, Deserialize)]
struct RowQueryParams {
    limit: Option<usize>,
    offset: Option<usize>,
    sort_by: Option<String>,
    sort_dir: Option<String>,
    /// JSON array of `{property, op, value}` filters.
    filters: Option<String>,
    include_superseded: Option<bool>,
}

async fn list_rows(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Path(slug): Path<String>,
    Query(params): Query<RowQueryParams>,
) -> Result<Json<RowQueryResult>, ApiError> {
    let request_id = Uuid::new_v4().to_string();
    refuse_hub_key_unscoped(&principal, "collections", &request_id)?;
    refuse_scoped_seat(&caller_ctx, "collection rows", &request_id)?;
    state.status.touch_client_activity();
    let filters: Vec<RowFilter> = match params.filters.as_deref() {
        Some(raw) => serde_json::from_str(raw).map_err(|e| {
            map_err(
                CollectionsError::Validation(format!("filters must be a JSON array: {e}")),
                &request_id,
            )
        })?,
        None => Vec::new(),
    };
    let query = RowQuery {
        limit: params.limit,
        offset: params.offset,
        sort_by: params.sort_by,
        sort_dir: params.sort_dir,
        filters,
        include_superseded: params.include_superseded,
    };
    let result = collections::query_rows(
        state.brain.store().as_ref(),
        &slug,
        query,
        principal.team_id(),
    )
    .await
    .map_err(|e| map_err(e, &request_id))?;
    Ok(Json(result))
}

async fn get_row(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Path((slug, row_id)): Path<(String, String)>,
) -> Result<Json<Row>, ApiError> {
    let request_id = Uuid::new_v4().to_string();
    refuse_hub_key_unscoped(&principal, "collections", &request_id)?;
    refuse_scoped_seat(&caller_ctx, "collection rows", &request_id)?;
    state.status.touch_client_activity();
    match collections::get_row(
        state.brain.store().as_ref(),
        &slug,
        &row_id,
        principal.team_id(),
    )
    .await
    .map_err(|e| map_err(e, &request_id))?
    {
        Some(row) => Ok(Json(row)),
        None => Err(map_err(
            CollectionsError::NotFound(format!("row '{row_id}' not found in collection '{slug}'")),
            &request_id,
        )),
    }
}

async fn upsert_row(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Json(body): Json<RowInput>,
) -> Result<Json<Row>, ApiError> {
    let request_id = Uuid::new_v4().to_string();
    refuse_hub_key_unscoped(&principal, "collections", &request_id)?;
    refuse_scoped_seat(&caller_ctx, "collection rows", &request_id)?;
    let _span =
        tracing::info_span!("api_collection_row_upsert", request_id = %request_id, slug = %slug);
    state.status.touch_client_activity();
    let ctx = super::http_write_context(&principal, &headers, None);
    let embedder = state.brain.embedder();
    let row = collections::upsert_row(
        state.brain.store().as_ref(),
        Some(embedder.as_ref()),
        &ctx,
        principal.team_id(),
        &slug,
        body,
    )
    .await
    .map_err(|e| map_err(e, &request_id))?;
    Ok(Json(row))
}

async fn delete_row(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Path((slug, row_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let request_id = Uuid::new_v4().to_string();
    refuse_hub_key_unscoped(&principal, "collections", &request_id)?;
    refuse_scoped_seat(&caller_ctx, "collection rows", &request_id)?;
    state.status.touch_client_activity();
    collections::delete_row(
        state.brain.store().as_ref(),
        &slug,
        &row_id,
        principal.team_id(),
    )
    .await
    .map_err(|e| map_err(e, &request_id))?;
    Ok(Json(serde_json::json!({
        "deleted": true,
        "collection": slug,
        "row_id": row_id
    })))
}

/// Keep Receipts sync: bulk-import tombstone receipts into the
/// `context_tombstone` collection (created on first import).
/// Receipts only; the privacy guard in `crate::receipts` refuses
/// secret and verbatim-sized summaries per receipt.
#[derive(Deserialize)]
struct ReceiptImportBody {
    receipts: Vec<ReceiptInput>,
}

async fn import_receipts(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    headers: HeaderMap,
    Json(body): Json<ReceiptImportBody>,
) -> Result<Json<ReceiptImportReport>, ApiError> {
    let request_id = Uuid::new_v4().to_string();
    refuse_hub_key_unscoped(&principal, "collections", &request_id)?;
    refuse_scoped_seat(&caller_ctx, "collection rows", &request_id)?;
    let _span = tracing::info_span!(
        "api_receipts_import",
        request_id = %request_id,
        slug = CONTEXT_TOMBSTONE_SLUG
    );
    state.status.touch_client_activity();
    let ctx = super::http_write_context(&principal, &headers, None);
    let embedder = state.brain.embedder();
    let report = receipts::import_receipts(
        state.brain.store().as_ref(),
        Some(embedder.as_ref()),
        &ctx,
        principal.team_id(),
        body.receipts,
    )
    .await
    .map_err(|e| map_err(e, &request_id))?;
    Ok(Json(report))
}
