//! O3 ontology proposal queue endpoints (#118).
//!
//! Agents submit drafts (`POST /api/ontology/proposals`, agent bearer); humans
//! decide (`POST /api/ontology/proposals/{id}/decide`). A pending proposal is
//! inert — approval is the only path that mutates entities/links, and agent
//! keys are refused on the decide route so agents can't approve their own.

use super::auth::{self, HubCallerContext, MaybeHubPrincipal};
use super::hey::{is_agent_caller, proposer_label, require_agent_credential};
use super::{http_actor, json_error, scoped_ontology, AppState};
use crate::provenance::{apply_hints, hints_from_headers, provenance_from_write_context};
use crate::store::AgentCredential;
use crate::write_policy::{WriteContext, WriteTransport};
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Json;
use axum::routing::{get, post};
use axum::Router;
use serde::Deserialize;
use uuid::Uuid;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/ontology/proposals",
            get(list_proposals).post(submit_proposal),
        )
        .route("/api/ontology/proposals/decide-bulk", post(decide_bulk))
        .route(
            "/api/ontology/proposals/memory-link",
            post(submit_memory_link),
        )
        .route("/api/ontology/proposals/category", post(submit_category))
        .route("/api/ontology/proposals/{id}/decide", post(decide))
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    status: Option<String>,
    proposer: Option<String>,
    seat: Option<String>,
    kind: Option<String>,
    created_after: Option<String>,
    created_before: Option<String>,
    #[serde(default = "default_limit")]
    limit: usize,
}

fn default_limit() -> usize {
    50
}

/// Most proposals one bulk decide call will act on.
const BULK_DECIDE_CAP: usize = 500;

async fn list_proposals(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    Query(q): Query<ListQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    state.status.touch_client_activity();
    let status = q.status.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(s) = status {
        if !matches!(
            s,
            crate::ontology::PROPOSAL_PENDING
                | crate::ontology::PROPOSAL_APPROVED
                | crate::ontology::PROPOSAL_REJECTED
        ) {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                "status must be pending|approved|rejected",
                &request_id,
            ));
        }
    }
    let filter = crate::ontology::ProposalListFilter {
        proposer: q.proposer,
        seat: q.seat,
        kind: q.kind,
        created_after: q.created_after,
        created_before: q.created_before,
    };
    let limit = q.limit.clamp(1, 500);
    let view = scoped_ontology(&state, &principal, &caller_ctx);
    let proposals = crate::ontology::list_proposals_matching(
        state.brain.store().as_ref(),
        status,
        &filter,
        view.fetch_limit(limit),
    )
    .await
    .map_err(|e| {
        json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            e.to_string(),
            &request_id,
        )
    })?;
    let proposals = view.proposals_up_to(proposals, limit).await.map_err(|e| {
        json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            e.to_string(),
            &request_id,
        )
    })?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "request_id": request_id,
        "proposals": proposals,
    })))
}

#[derive(Debug, Deserialize)]
struct ProposeBody {
    kind: String,
    #[serde(default)]
    payload: serde_json::Value,
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MemoryLinkBody {
    from_atom_id: String,
    to_atom_id: String,
    #[serde(default)]
    rel: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

/// A seat may only propose over atoms it can see; anything else is "not found".
async fn ensure_payload_in_scope(
    state: &AppState,
    principal: &MaybeHubPrincipal,
    caller_ctx: &WriteContext,
    payload: &serde_json::Value,
    request_id: &str,
) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    match scoped_ontology(state, principal, caller_ctx)
        .payload_hidden(payload)
        .await
    {
        Ok(false) => Ok(()),
        Ok(true) => Err(json_error(
            StatusCode::NOT_FOUND,
            "atom not found",
            request_id,
        )),
        Err(e) => Err(json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            e.to_string(),
            request_id,
        )),
    }
}

#[derive(Debug, Deserialize)]
struct CategoryBody {
    name: String,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    attributes: Option<serde_json::Value>,
    #[serde(default)]
    reason: Option<String>,
}

fn agent_write_ctx(
    principal: &MaybeHubPrincipal,
    cred: &AgentCredential,
    headers: &HeaderMap,
) -> WriteContext {
    let header_agent = crate::provenance::header_str(headers, "x-kurultai-agent-id");
    let hub_agent = principal.agent_id();
    let agent_id = auth::resolve_write_agent_id(
        hub_agent,
        Some(&cred.agent.codename),
        header_agent.as_deref(),
    );
    // Same device precedence as other HTTP writes: the header hint applies
    // unless `provenance_scope` makes the seat instance the device.
    let device_id = crate::features::enabled(crate::provenance::FEATURE_PROVENANCE_SCOPE)
        .then(|| cred.provenance_scope().device_id)
        .flatten();
    let mut ctx = WriteContext {
        agent_id,
        namespace: None,
        transport: WriteTransport::Http,
        mode: crate::write_policy::WriteMode::from_env(),
        device_id,
        conversation_id: None,
        message_id: None,
        proposer: None,
        governor_bypass: crate::write_policy::governor_bypass_from_headers(headers)
            || crate::write_policy::governor_bypass_from_env(),
    };
    apply_hints(&mut ctx, &hints_from_headers(headers));
    ctx
}

/// Propose a link between two memory atoms (pending until human approve).
async fn submit_memory_link(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    headers: HeaderMap,
    Json(body): Json<MemoryLinkBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    state.status.touch_client_activity();
    let cred = require_agent_credential(&state, &headers)
        .await
        .map_err(|s| json_error(s, "agent bearer required", &request_id))?;
    let ids = serde_json::json!({
        "from_atom_id": body.from_atom_id,
        "to_atom_id": body.to_atom_id,
    });
    ensure_payload_in_scope(&state, &principal, &caller_ctx, &ids, &request_id).await?;
    let ctx = agent_write_ctx(&principal, &cred, &headers);
    let proposer = proposer_label(&cred);
    match crate::ontology::submit_memory_link_proposal(
        state.brain.store().as_ref(),
        body.from_atom_id.trim(),
        body.to_atom_id.trim(),
        body.rel.as_deref(),
        &proposer,
        body.reason,
        provenance_from_write_context(&ctx),
    )
    .await
    {
        Ok(p) => Ok(Json(serde_json::json!({
            "ok": true,
            "request_id": request_id,
            "proposal": p,
        }))),
        Err(e) => Err(json_error(
            StatusCode::BAD_REQUEST,
            e.to_string(),
            &request_id,
        )),
    }
}

/// Agent-only draft submission. Bearer must resolve to a registered agent;
/// the proposal is `pending` and mutates nothing until a human decides.
async fn submit_category(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    headers: HeaderMap,
    Json(body): Json<CategoryBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    state.status.touch_client_activity();
    let cred = require_agent_credential(&state, &headers)
        .await
        .map_err(|s| json_error(s, "agent bearer required", &request_id))?;
    let ctx = agent_write_ctx(&principal, &cred, &headers);
    match crate::ontology::submit_class_proposal(
        state.brain.store().as_ref(),
        body.name.trim(),
        body.id.as_deref(),
        body.attributes.clone(),
        &proposer_label(&cred),
        body.reason,
        provenance_from_write_context(&ctx),
    )
    .await
    {
        Ok(p) => Ok(Json(serde_json::json!({
            "ok": true,
            "request_id": request_id,
            "proposal": p,
        }))),
        Err(e) => Err(json_error(
            StatusCode::BAD_REQUEST,
            e.to_string(),
            &request_id,
        )),
    }
}

async fn submit_proposal(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    HubCallerContext(caller_ctx): HubCallerContext,
    headers: HeaderMap,
    Json(body): Json<ProposeBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("api_ontology_propose", request_id=%request_id);
    state.status.touch_client_activity();
    let cred = require_agent_credential(&state, &headers)
        .await
        .map_err(|s| json_error(s, "agent bearer required", &request_id))?;
    ensure_payload_in_scope(&state, &principal, &caller_ctx, &body.payload, &request_id).await?;
    let ctx = agent_write_ctx(&principal, &cred, &headers);
    match crate::ontology::submit_proposal(
        state.brain.store().as_ref(),
        body.kind.trim(),
        body.payload,
        &proposer_label(&cred),
        body.reason,
        provenance_from_write_context(&ctx),
    )
    .await
    {
        Ok(p) => Ok(Json(serde_json::json!({
            "ok": true,
            "request_id": request_id,
            "proposal": p,
        }))),
        Err(e) => Err(json_error(
            StatusCode::BAD_REQUEST,
            e.to_string(),
            &request_id,
        )),
    }
}

#[derive(Debug, Deserialize)]
struct DecideBody {
    /// `approve` | `reject`.
    action: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct DecideBulkBody {
    #[serde(default)]
    ids: Vec<String>,
    #[serde(default)]
    filter: Option<crate::ontology::ProposalListFilter>,
    action: String,
    note: Option<String>,
}

fn parse_decide_action(
    action: &str,
    request_id: &str,
) -> Result<bool, (StatusCode, Json<serde_json::Value>)> {
    match action {
        "approve" => Ok(true),
        "reject" => Ok(false),
        other => Err(json_error(
            StatusCode::BAD_REQUEST,
            format!("action must be approve|reject, got {other}"),
            request_id,
        )),
    }
}

/// Registered agent keys are authorized callers in general, but deciding is
/// a human lane — refuse them here rather than letting agents self-approve.
async fn refuse_agent_decider(
    state: &AppState,
    principal: &MaybeHubPrincipal,
    headers: &HeaderMap,
    request_id: &str,
) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    if is_agent_caller(state, principal, headers).await {
        return Err(json_error(
            StatusCode::FORBIDDEN,
            "agents propose; humans decide",
            request_id,
        ));
    }
    Ok(())
}

/// Human-only decision. An agent bearer is explicitly refused — agents
/// propose, humans approve.
async fn decide(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<DecideBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("api_ontology_decide", request_id=%request_id);
    state.status.touch_client_activity();

    let approve = parse_decide_action(body.action.as_str(), &request_id)?;
    refuse_agent_decider(&state, &principal, &headers, &request_id).await?;

    let actor = http_actor(&principal);
    match crate::ontology::decide_proposal(state.brain.store().as_ref(), id.trim(), approve, &actor)
        .await
    {
        Ok(p) => {
            #[cfg(feature = "postgres")]
            super::log_hub_write(
                &state,
                &principal,
                "ontology_decide",
                "http",
                Some(body.action.as_str()),
                Some(&id),
            )
            .await;
            Ok(Json(serde_json::json!({
                "ok": true,
                "request_id": request_id,
                "proposal": p,
            })))
        }
        Err(e) => {
            let msg = e.to_string();
            let status = if msg.contains("not found") {
                StatusCode::NOT_FOUND
            } else if msg.contains("already decided") {
                StatusCode::CONFLICT
            } else {
                StatusCode::BAD_REQUEST
            };
            Err(json_error(status, msg, &request_id))
        }
    }
}

async fn resolve_bulk_proposals(
    state: &AppState,
    ids: &[String],
    filter: Option<crate::ontology::ProposalListFilter>,
    request_id: &str,
) -> Result<
    (
        Vec<crate::types::OntologyProposal>,
        Vec<crate::ontology::BulkDecideItem>,
        // More pending proposals matched the filter than the cap allows.
        bool,
    ),
    (StatusCode, Json<serde_json::Value>),
> {
    let store = state.brain.store();
    let mut proposals = Vec::new();
    let mut skipped = Vec::new();
    if ids.len() > BULK_DECIDE_CAP {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            format!("decide-bulk accepts at most {BULK_DECIDE_CAP} ids"),
            request_id,
        ));
    }
    if !ids.is_empty() {
        for id in ids {
            let trimmed = id.trim();
            if trimmed.is_empty() {
                continue;
            }
            match store.get_ontology_proposal(trimmed).await {
                Ok(Some(p)) => {
                    if p.status == crate::ontology::PROPOSAL_PENDING {
                        proposals.push(p);
                    } else {
                        skipped.push(crate::ontology::BulkDecideItem {
                            id: trimmed.to_string(),
                            outcome: "failed".into(),
                            error: Some(format!(
                                "ontology_decide: proposal {trimmed} already decided ({})",
                                p.status
                            )),
                        });
                    }
                }
                Ok(None) => {
                    skipped.push(crate::ontology::BulkDecideItem {
                        id: trimmed.to_string(),
                        outcome: "failed".into(),
                        error: Some(format!("ontology_decide: proposal {trimmed} not found")),
                    });
                }
                Err(e) => {
                    return Err(json_error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        e.to_string(),
                        request_id,
                    ));
                }
            }
        }
        return Ok((proposals, skipped, false));
    }
    let Some(f) = filter.filter(|f| f.has_criterion()) else {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "decide-bulk requires ids or a filter with at least one non-empty criterion",
            request_id,
        ));
    };
    let mut matched = crate::ontology::list_proposals_matching(
        store.as_ref(),
        Some(crate::ontology::PROPOSAL_PENDING),
        &f,
        i64::MAX as usize,
    )
    .await
    .map_err(|e| json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string(), request_id))?;
    // Cut in apply order so a capped batch keeps dependencies ahead of links.
    crate::ontology::sort_proposals_for_decide(&mut matched);
    let truncated = matched.len() > BULK_DECIDE_CAP;
    matched.truncate(BULK_DECIDE_CAP);
    Ok((matched, Vec::new(), truncated))
}

/// Human-only bulk decision — same agent refusal as single decide, ordered
/// class → entity → link within the batch.
async fn decide_bulk(
    State(state): State<AppState>,
    principal: MaybeHubPrincipal,
    headers: HeaderMap,
    body: Result<Json<DecideBulkBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let request_id = Uuid::new_v4().to_string();
    let _span = tracing::info_span!("api_ontology_decide_bulk", request_id=%request_id);
    state.status.touch_client_activity();

    let Json(body) =
        body.map_err(|e| json_error(StatusCode::BAD_REQUEST, e.body_text(), &request_id))?;
    let approve = parse_decide_action(body.action.as_str(), &request_id)?;
    refuse_agent_decider(&state, &principal, &headers, &request_id).await?;
    let action_label = body.action.as_str();
    tracing::info!(
        action = action_label,
        note = ?body.note,
        "ontology bulk decide"
    );

    let (proposals, mut skipped, truncated) =
        resolve_bulk_proposals(&state, &body.ids, body.filter.clone(), &request_id).await?;
    if proposals.is_empty() && skipped.is_empty() {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "no pending proposals matched",
            &request_id,
        ));
    }

    let actor = http_actor(&principal);
    #[cfg(feature = "postgres")]
    let audit_reason = body
        .note
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|note| format!("{action_label}: {note}"))
        .or_else(|| Some(action_label.to_string()));

    let mut summary = if proposals.is_empty() {
        crate::ontology::BulkDecideSummary {
            approved: 0,
            rejected: 0,
            failed: 0,
            items: Vec::new(),
        }
    } else {
        crate::ontology::decide_proposals_bulk(
            state.brain.store().as_ref(),
            proposals,
            approve,
            &actor,
        )
        .await
    };
    summary.failed += skipped.len();
    summary.items.append(&mut skipped);

    #[cfg(feature = "postgres")]
    for item in &summary.items {
        if item.error.is_none() {
            super::log_hub_write(
                &state,
                &principal,
                "ontology_decide",
                "http",
                audit_reason.as_deref(),
                Some(&item.id),
            )
            .await;
        }
    }

    Ok(Json(serde_json::json!({
        "ok": true,
        "request_id": request_id,
        "approved": summary.approved,
        "rejected": summary.rejected,
        "failed": summary.failed,
        "results": summary.items,
        "truncated": truncated,
    })))
}
