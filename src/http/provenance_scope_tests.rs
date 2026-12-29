//! Two seats, `provenance_scope` on: REST and `/mcp` read paths, plus the
//! flag-off contract for seat writes.

use super::{app_state, mount_mcp, router, HubAuth, HubGate};
use crate::collections::{self, Collection, RowInput};
use crate::daemon::DaemonStatus;
use crate::embed::{Embedder, NullEmbedder};
use crate::mcp::brain::BrainService;
use crate::metrics::MetricsRegistry;
use crate::rerank::NullReranker;
use crate::store::{SqliteVecStore, Store};
use crate::synthesize::ExtractiveSynthesizer;
use crate::testutil::EnvGuard;
use crate::types::{AtomProvenance, KnowledgeAtom, TrustLane};
use crate::write_policy::{WriteContext, WriteTransport};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

const FLAG: &str = "KURULTAI_FEATURE_PROVENANCE_SCOPE";

fn scope_on() -> EnvGuard {
    EnvGuard::set(FLAG, "1")
}

fn scope_off() -> EnvGuard {
    EnvGuard::apply(&[(FLAG, None)])
}

struct Hub {
    app: Router,
    store: Arc<SqliteVecStore>,
    /// Seat token for agent `alpha` on `a-mac`.
    alpha: String,
    _dir: tempfile::TempDir,
}

fn atom(id: &str, seat: (&str, &str), title: &str, content: &str) -> KnowledgeAtom {
    let now = chrono::Utc::now();
    KnowledgeAtom {
        id: id.into(),
        source: "markdown".into(),
        source_id: format!("{id}.md"),
        title: title.into(),
        summary: content.into(),
        content: content.into(),
        source_updated_at: now,
        indexed_at: now,
        last_accessed_at: now,
        trust_lane: TrustLane::Trusted,
        provenance: AtomProvenance {
            capture_kind: "agent_write".into(),
            agent_id: Some(seat.0.into()),
            device_id: Some(seat.1.into()),
            ..Default::default()
        },
        ..Default::default()
    }
}

const ALPHA: (&str, &str) = ("alpha", "a-mac");
const BRAVO: (&str, &str) = ("bravo", "b-mac");

fn chunk(mut a: KnowledgeAtom, index: u32) -> KnowledgeAtom {
    a.metadata.insert("rel_path".into(), "shared.md".into());
    a.metadata.insert("chunk_index".into(), index.to_string());
    a
}

async fn hub() -> Hub {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap());
    let (_, alpha) = store
        .issue_agent_seat_token("alpha", "a-mac", "test")
        .await
        .unwrap();
    store
        .issue_agent_seat_token("bravo", "b-mac", "test")
        .await
        .unwrap();
    let mut held = atom("bravo-held", BRAVO, "Bravo held title", "bravo held note");
    held.trust_lane = TrustLane::Quarantine;
    for a in [
        chunk(
            atom("alpha-prev", ALPHA, "Alpha prev", "marimba appendix"),
            0,
        ),
        chunk(
            atom("alpha-hit", ALPHA, "Alpha title", "deploy checklist"),
            1,
        ),
        chunk(
            atom("bravo-next", BRAVO, "Bravo title", "xylophone appendix"),
            2,
        ),
        atom("alpha-other", ALPHA, "Alpha other", "second alpha note"),
        held,
    ] {
        store.upsert(&a).await.unwrap();
    }
    let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
    let brain = Arc::new(BrainService::new(
        store.clone() as Arc<dyn Store>,
        embedder,
        Arc::new(NullReranker::new()),
        Arc::new(ExtractiveSynthesizer::new()),
    ));
    let gate = HubGate {
        auth: HubAuth::ApiKey,
        agent_store: Some(store.clone() as Arc<dyn Store>),
        ..HubGate::default()
    };
    let app = router(app_state(
        brain.clone(),
        Arc::new(DaemonStatus::default()),
        MetricsRegistry::shared(),
        gate,
    ));
    let app = mount_mcp(
        app,
        brain,
        HubGate::default(),
        Some("shared-secret".into()),
        None,
    );
    Hub {
        app,
        store,
        alpha,
        _dir: dir,
    }
}

impl Hub {
    async fn send(
        &self,
        method: &str,
        uri: &str,
        body: Option<Value>,
        headers: &[(&str, &str)],
    ) -> (StatusCode, String) {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", format!("Bearer {}", self.alpha))
            .header("content-type", "application/json");
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        let body = body.map_or_else(Body::empty, |b| Body::from(b.to_string()));
        let res = self
            .app
            .clone()
            .oneshot(req.body(body).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 4 * 1024 * 1024)
            .await
            .unwrap();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn get(&self, uri: &str) -> (StatusCode, String) {
        self.send("GET", uri, None, &[]).await
    }

    async fn post(&self, uri: &str, body: Value) -> (StatusCode, String) {
        self.send("POST", uri, Some(body), &[]).await
    }

    /// `tools/call` on `/mcp` as seat alpha; returns the raw JSON-RPC body.
    async fn tool(&self, name: &str, arguments: Value) -> String {
        let (status, body) = self
            .post(
                "/mcp",
                json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                       "params":{"name":name,"arguments":arguments}}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{name}: {body}");
        body
    }

    async fn seed_ontology(&self) {
        let store = self.store.as_ref();
        for id in ["alpha-hit", "bravo-next"] {
            crate::ontology::promote_atom_to_entity(store, id, "class:note", "test")
                .await
                .unwrap();
        }
        crate::ontology::create_link(
            store,
            "ent:alpha-hit",
            "ent:bravo-next",
            "associates_with",
            "test",
        )
        .await
        .unwrap();
        for id in ["alpha-other", "bravo-held"] {
            crate::ontology::submit_proposal(
                store,
                "promote_atom",
                json!({"atom_id": id, "class_id": "class:note"}),
                "seed",
                Some(format!("about {id}")),
                AtomProvenance::default(),
            )
            .await
            .unwrap();
        }
    }

    async fn seed_collection(&self) {
        let store = self.store.as_ref();
        let schema: Collection =
            serde_json::from_value(json!({"slug":"jobs","name":"Jobs","properties":[]})).unwrap();
        collections::create_collection(store, schema).await.unwrap();
        let mut ctx = WriteContext::from_env(WriteTransport::Mcp);
        ctx.agent_id = Some("bravo".into());
        ctx.device_id = Some("b-mac".into());
        let row: RowInput =
            serde_json::from_value(json!({"row_id":"r1","title":"Bravo row title"})).unwrap();
        collections::upsert_row(store, None, &ctx, None, "jobs", row)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn search_and_ask_stay_inside_the_seat() {
    let _flag = scope_on();
    let hub = hub().await;

    let (status, body) = hub.get("/api/search?q=appendix").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("marimba"), "{body}");
    assert!(!body.contains("xylophone"), "{body}");

    let body = hub.tool("search", json!({"query":"appendix"})).await;
    assert!(body.contains("marimba"), "{body}");
    assert!(!body.contains("xylophone"), "{body}");
}

#[tokio::test]
async fn neighbor_text_from_another_seat_is_not_merged_into_a_hit() {
    let _flag = scope_on();
    let hub = hub().await;

    let (status, rest) = hub.get("/api/search?q=deploy").await;
    assert_eq!(status, StatusCode::OK, "{rest}");
    let mcp = hub.tool("search", json!({"query":"deploy"})).await;
    let ask = hub.tool("ask", json!({"question":"deploy"})).await;
    // The seat's own neighbor is still expanded.
    assert!(rest.contains("marimba"), "{rest}");
    assert!(mcp.contains("marimba"), "{mcp}");
    for body in [rest, mcp, ask] {
        assert!(!body.contains("xylophone"), "{body}");
    }
}

#[tokio::test]
async fn atom_by_id_outside_the_seat_is_404() {
    let _flag = scope_on();
    let hub = hub().await;

    let (status, body) = hub.get("/api/atoms/alpha-hit").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = hub.get("/api/atoms/bravo-next").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(!body.contains("xylophone"), "{body}");
}

#[tokio::test]
async fn rest_writes_by_atom_id_refuse_another_seats_atom() {
    let _flag = scope_on();
    let hub = hub().await;

    for (uri, body) in [
        (
            "/api/ontology/promote",
            json!({"atom_id":"bravo-next","class_id":"class:note"}),
        ),
        ("/api/promote", json!({"atom_id":"bravo-held"})),
        ("/api/touch", json!({"atom_id":"bravo-next"})),
        (
            "/api/ontology/proposals",
            json!({"kind":"promote_atom",
                   "payload":{"atom_id":"bravo-next","class_id":"class:note"}}),
        ),
        (
            "/api/ontology/proposals/memory-link",
            json!({"from_atom_id":"alpha-hit","to_atom_id":"bravo-next"}),
        ),
    ] {
        let (status, text) = hub.post(uri, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {text}");
    }
    let held = hub.store.get("bravo-held").await.unwrap().unwrap();
    assert_eq!(held.trust_lane, TrustLane::Quarantine);
    assert!(hub
        .store
        .get_ontology_entity("ent:bravo-next")
        .await
        .unwrap()
        .is_none());

    let (status, text) = hub
        .post(
            "/api/ontology/promote",
            json!({"atom_id":"alpha-hit","class_id":"class:note"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
}

#[tokio::test]
async fn mcp_writes_by_atom_id_refuse_another_seats_atom() {
    let _flag = scope_on();
    let hub = hub().await;

    for (name, args) in [
        (
            "ontology_promote",
            json!({"atom_id":"bravo-next","class_id":"class:note"}),
        ),
        ("promote", json!({"atom_id":"bravo-held"})),
        (
            "propose_memory_link",
            json!({"from_atom_id":"alpha-hit","to_atom_id":"bravo-next"}),
        ),
        (
            "ontology_propose",
            json!({"kind":"promote_atom",
                   "payload":{"atom_id":"bravo-next","class_id":"class:note"}}),
        ),
    ] {
        let body = hub.tool(name, args).await;
        assert!(body.contains("not found"), "{name}: {body}");
        assert!(!body.contains("Bravo"), "{name}: {body}");
    }
    let held = hub.store.get("bravo-held").await.unwrap().unwrap();
    assert_eq!(held.trust_lane, TrustLane::Quarantine);
    assert!(hub
        .store
        .list_ontology_proposals(None, 50)
        .await
        .unwrap()
        .is_empty());

    let body = hub
        .tool(
            "ontology_promote",
            json!({"atom_id":"alpha-hit","class_id":"class:note"}),
        )
        .await;
    assert!(body.contains("ent:alpha-hit"), "{body}");
}

#[tokio::test]
async fn ontology_listings_omit_another_seats_atoms() {
    let _flag = scope_on();
    let hub = hub().await;
    hub.seed_ontology().await;

    for uri in [
        "/api/ontology",
        "/api/ontology/class/class:note/instances",
        "/api/ontology/proposals",
    ] {
        let (status, body) = hub.get(uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        assert!(body.contains("alpha-"), "{uri}: {body}");
        assert!(!body.contains("Bravo"), "{uri}: {body}");
        assert!(!body.contains("bravo-"), "{uri}: {body}");
    }
    for (name, args) in [
        ("ontology_get", json!({})),
        ("ontology_get", json!({"entity_id":"ent:alpha-hit"})),
        ("ontology_proposals", json!({})),
    ] {
        let body = hub.tool(name, args).await;
        assert!(body.contains("alpha-"), "{name}: {body}");
        assert!(!body.contains("Bravo"), "{name}: {body}");
        assert!(!body.contains("bravo-"), "{name}: {body}");
    }
    let body = hub
        .tool("ontology_get", json!({"entity_id":"ent:bravo-next"}))
        .await;
    assert!(!body.contains("Bravo"), "{body}");
}

#[tokio::test]
async fn collection_rows_and_activity_are_refused_to_a_scoped_seat() {
    let _flag = scope_on();
    let hub = hub().await;
    hub.seed_collection().await;

    for (method, uri, body) in [
        ("GET", "/api/collections/jobs/rows", None),
        ("GET", "/api/collections/jobs/rows/r1", None),
        (
            "POST",
            "/api/collections/jobs/rows",
            Some(json!({"row_id":"r1"})),
        ),
        ("DELETE", "/api/collections/jobs/rows/r1", None),
        ("GET", "/api/activity", None),
    ] {
        let (status, text) = hub.send(method, uri, body, &[]).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {text}");
        assert!(!text.contains("Bravo"), "{text}");
    }
    for (name, args) in [
        ("collection_query", json!({"collection":"jobs"})),
        (
            "row_upsert",
            json!({"collection":"jobs","row_id":"r1","properties":{}}),
        ),
    ] {
        let body = hub.tool(name, args).await;
        assert!(body.contains("not available"), "{name}: {body}");
        assert!(!body.contains("Bravo"), "{name}: {body}");
    }
}

#[tokio::test]
async fn flag_off_leaves_seat_reads_unrestricted() {
    let _flag = scope_off();
    let hub = hub().await;
    hub.seed_ontology().await;
    hub.seed_collection().await;

    for uri in [
        "/api/atoms/bravo-next",
        "/api/ontology",
        "/api/ontology/proposals",
        "/api/collections/jobs/rows",
        "/api/activity",
        "/api/search?q=appendix",
    ] {
        let (status, body) = hub.get(uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    }
    let body = hub
        .tool("collection_query", json!({"collection":"jobs"}))
        .await;
    assert!(body.contains("Bravo row title"), "{body}");
}

/// Remember over `/mcp` with a device header; returns the stored provenance.
async fn remember_with_device_header(hub: &Hub) -> AtomProvenance {
    let (status, body) = hub
        .send(
            "POST",
            "/mcp",
            Some(json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                        "params":{"name":"remember",
                                  "arguments":{"title":"t","summary":"device header note"}}})),
            &[("x-kurultai-device", "real-mac")],
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let text: Value = serde_json::from_str(&body).unwrap();
    let text = text["result"]["content"][0]["text"].as_str().unwrap();
    let id = text
        .split("id=")
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .unwrap();
    hub.store.get(id).await.unwrap().unwrap().provenance
}

#[tokio::test]
async fn flag_off_seat_write_takes_the_device_header() {
    let _flag = scope_off();
    let hub = hub().await;
    let p = remember_with_device_header(&hub).await;
    assert_eq!(p.device_id.as_deref(), Some("real-mac"));
    assert_eq!(p.agent_id.as_deref(), Some("alpha"));
}

#[tokio::test]
async fn flag_on_seat_instance_is_the_device() {
    let _flag = scope_on();
    let hub = hub().await;
    let p = remember_with_device_header(&hub).await;
    assert_eq!(p.device_id.as_deref(), Some("a-mac"));
    assert_eq!(p.agent_id.as_deref(), Some("alpha"));
}

#[tokio::test]
async fn second_seat_with_different_case_keeps_the_stored_codename() {
    let _flag = scope_off();
    let hub = hub().await;
    let (_, token) = hub
        .store
        .issue_agent_seat_token("Alpha", "second", "test")
        .await
        .unwrap();
    let cred = hub
        .store
        .resolve_agent_credential_by_key_hash(&crate::hashutil::sha256_hex(&token))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cred.scope_agent_id.as_deref(), Some("alpha"));
    assert_eq!(cred.provenance_scope().agent_id.as_deref(), Some("alpha"));
}

#[tokio::test]
async fn device_flow_lowercases_the_codename() {
    let _flag = scope_off();
    let hub = hub().await;
    let (status, body) = hub
        .post(
            "/api/device/code",
            json!({"codename":"Devin","instance_id":"x"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let code: Value = serde_json::from_str(&body).unwrap();
    let flow = hub
        .store
        .get_device_flow_by_device_code(code["code"].as_str().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(flow.codename, "devin");
}

async fn stored_proposal(hub: &Hub, body: &str) -> crate::types::OntologyProposal {
    let v: Value = serde_json::from_str(body).unwrap();
    let id = v["proposal"]["id"].as_str().expect(body).to_string();
    hub.store.get_ontology_proposal(&id).await.unwrap().unwrap()
}

async fn category_with_headers(hub: &Hub, name: &str) -> crate::types::OntologyProposal {
    let (status, body) = hub
        .send(
            "POST",
            "/api/ontology/proposals/category",
            Some(json!({ "name": name, "reason": "r" })),
            &[
                ("x-kurultai-device", "laptop"),
                ("x-kurultai-chat", "chat-7"),
                ("x-kurultai-message-id", "msg-3"),
            ],
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    stored_proposal(hub, &body).await
}

/// JSON-RPC tool body → the proposal row it created.
async fn tool_proposal(hub: &Hub, name: &str, args: Value) -> crate::types::OntologyProposal {
    let raw = hub.tool(name, args).await;
    let rpc: Value = serde_json::from_str(&raw).unwrap();
    let text = rpc["result"]["content"][0]["text"].as_str().expect(&raw);
    let v: Value = serde_json::from_str(text).unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    hub.store.get_ontology_proposal(&id).await.unwrap().unwrap()
}

#[tokio::test]
async fn category_endpoint_round_trips_provenance_and_approves_into_a_class() {
    let _flag = scope_off();
    let hub = hub().await;
    let p = category_with_headers(&hub, "Runbook").await;
    assert_eq!(p.kind, "propose_class");
    assert_eq!(p.proposed_by, "alpha@a-mac");
    let prov = &p.proposer_provenance;
    assert_eq!(prov.agent_id.as_deref(), Some("alpha"));
    assert_eq!(prov.conversation_id.as_deref(), Some("chat-7"));
    assert_eq!(prov.message_id.as_deref(), Some("msg-3"));
    assert_eq!(prov.write_transport.as_deref(), Some("http"));
    assert!(prov.captured_at.is_some());

    crate::ontology::decide_proposal(hub.store.as_ref(), &p.id, true, "luke")
        .await
        .unwrap();
    let class = hub
        .store
        .get_ontology_entity("class:runbook")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(class.kind, "class");
}

#[tokio::test]
async fn flag_off_proposal_provenance_takes_the_device_header() {
    let _flag = scope_off();
    let hub = hub().await;
    let p = category_with_headers(&hub, "Header device").await;
    assert_eq!(p.proposer_provenance.device_id.as_deref(), Some("laptop"));
}

#[tokio::test]
async fn flag_on_proposal_provenance_device_is_the_seat_instance() {
    let _flag = scope_on();
    let hub = hub().await;
    let p = category_with_headers(&hub, "Seat device").await;
    assert_eq!(p.proposer_provenance.device_id.as_deref(), Some("a-mac"));
}

#[tokio::test]
async fn mcp_proposals_are_attributed_to_the_seat_not_its_scope_grant() {
    let _flag = scope_on();
    let hub = hub().await;
    rusqlite::Connection::open(hub._dir.path().join("store.db"))
        .unwrap()
        .execute(
            "UPDATE agent_seats SET scope_agent_id = 'bravo' WHERE instance_id = 'a-mac'",
            [],
        )
        .unwrap();
    let category = tool_proposal(&hub, "propose_category", json!({ "name": "Playbook" })).await;
    let generic = tool_proposal(
        &hub,
        "ontology_propose",
        json!({ "kind": "new_entity",
                "payload": { "entity_kind": "metric", "name": "Uptime" } }),
    )
    .await;
    for p in [category, generic] {
        assert_eq!(p.proposed_by, "alpha@a-mac", "{}", p.kind);
        assert_eq!(p.proposer_provenance.agent_id.as_deref(), Some("alpha"));
        assert_eq!(
            p.proposer_provenance.write_transport.as_deref(),
            Some("mcp")
        );
    }
}

#[tokio::test]
async fn mcp_memory_link_proposal_carries_the_seat_label() {
    let _flag = scope_off();
    let hub = hub().await;
    let p = tool_proposal(
        &hub,
        "propose_memory_link",
        json!({ "from_atom_id": "alpha-hit", "to_atom_id": "alpha-other" }),
    )
    .await;
    assert_eq!(p.proposed_by, "alpha@a-mac");
    assert_eq!(p.proposer_provenance.agent_id.as_deref(), Some("alpha"));
}

#[tokio::test]
async fn seat_promotes_cannot_create_a_blocklisted_entity() {
    let _env = EnvGuard::apply(&[
        (FLAG, None),
        (
            crate::ontology::PROPOSAL_ID_BLOCKLIST_ENV,
            Some("alpha-title"),
        ),
    ]);
    let hub = hub().await;
    let args = json!({ "atom_id": "alpha-hit", "class_id": "class:note" });
    let (status, body) = hub.post("/api/ontology/promote", args.clone()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let rpc = hub.tool("ontology_promote", args).await;
    assert!(rpc.contains("blocklist"), "{rpc}");
    assert!(hub
        .store
        .get_ontology_entity("ent:alpha-hit")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn relations_cap_counts_only_what_the_seat_can_see() {
    let _flag = scope_on();
    let hub = hub().await;
    hub.seed_ontology().await;
    let store = hub.store.as_ref();
    let instance = |id: String, atom: &str| crate::types::OntologyEntity {
        id,
        kind: "instance".into(),
        name: "x".into(),
        atom_id: Some(atom.into()),
        attributes: json!({}),
    };
    let mut others: Vec<_> = (0..205)
        .map(|i| instance(format!("ent:b{i:03}"), "bravo-next"))
        .collect();
    others.push(instance("ent:zz-visible".into(), "alpha-hit"));
    for other in &others {
        store.upsert_ontology_entity(other).await.unwrap();
        crate::ontology::create_link(store, &other.id, "ent:alpha-hit", "references", "test")
            .await
            .unwrap();
    }
    let (status, body) = hub.get("/api/ontology/relations?id=ent:alpha-hit").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert!(body.contains("ent:zz-visible"), "{body}");
    assert!(!body.contains("ent:b0"), "{body}");
    assert_eq!(v["truncated"], false, "{body}");
}
