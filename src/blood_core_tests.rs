//! Phase 1 differential oracle: actual Rust functions vs actual Blood sidecar.
//!
//! Runs every JSON fixture in `blood/fixtures/*.input.json` through both the
//! Rust implementation and the compiled Blood binary, comparing JSON values.
//! BloodQL fixtures validate the typed sidecar plan against the raw sidecar result.

use crate::blood_core::{BloodCore, BloodCoreError, BloodQlError, BloodQlPlan, BloodQlResult};
use crate::brain::{AgentAtomView, DEFAULT_EXCERPT_CAP};
use crate::config::validate as rust_config_validate;
use crate::environment::Environment;
use crate::ingest::dump;
use crate::mcp::brain::diversify_by_source;
use crate::mcp::init::{init_walkthrough, AgentTarget, DocsProvision};
use crate::memory::{classify, TierPolicy};
use crate::project::{normalize_project, resolve_project_from};
use crate::quality::gate::{evaluate as rust_gate, GateOutcome};
use crate::quality::merge::{
    bodies_similar, has_merge_conflict, jaccard, merge_additive, normalize_body, survivor_loser,
};
use crate::query::{
    apply_quality_score_boost, apply_soft_label_boost, candidate_limit, chunk_coords, fuse_rrf_ids,
    hit_excerpt, merge_budgeted, neighbor_snippet, RRF_K,
};
use crate::rerank::apply_rerank_order;
use crate::security::redact_secrets;
use crate::store::{sanitize_fts_query, SqliteVecStore, Store};
use crate::synthesize::{extractive_answer, graph_chain_from_hits, who_knows_from_hits};
use crate::types::{
    normalize_soft_labels, Config, KnowledgeAtom, SearchResult, SoftLabel, TrustLane,
};
use crate::write_policy::{
    actor_transport, promote_allowed, WriteContext, WriteMode, WriteTransport,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn test_core() -> BloodCore {
    let path = crate::blood_core::default_binary_path();
    assert!(
        path.is_file(),
        "Blood sidecar binary missing at {}; build it with: cd blood && blood build --release -o kurultai-core",
        path.display()
    );
    BloodCore::new(path)
}

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("blood")
        .join("fixtures")
}

fn read_json(path: &Path) -> Value {
    let text =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn str_field<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("missing string field {key} in {v}"))
}

fn opt_str_field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn i64_field_or(v: &Value, key: &str, def: i64) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or(def)
}

fn f64_field_or(v: &Value, key: &str, def: f64) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(def)
}

fn parse_str_list(v: Option<&Value>) -> Vec<String> {
    match v {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .unwrap_or_else(|| panic!("expected string in list, got {item}"))
                    .to_string()
            })
            .collect(),
        Some(other) => panic!("expected string list, got {other}"),
    }
}

fn parse_metadata(v: Option<&Value>) -> HashMap<String, String> {
    match v {
        None | Some(Value::Null) => HashMap::new(),
        Some(Value::Object(obj)) => obj
            .iter()
            .map(|(k, val)| {
                let s = val
                    .as_str()
                    .unwrap_or_else(|| panic!("metadata {k} is not a string: {val}"));
                (k.clone(), s.to_string())
            })
            .collect(),
        Some(other) => panic!("expected metadata object, got {other}"),
    }
}

fn parse_soft_labels(v: Option<&Value>) -> Vec<SoftLabel> {
    match v {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| SoftLabel {
                label_id: item.get("label_id").and_then(Value::as_i64).unwrap_or(0),
                name: opt_str_field(item, "name").unwrap_or("").to_string(),
                score: item.get("score").and_then(Value::as_f64).unwrap_or(0.0) as f32,
                aliases: parse_str_list(item.get("aliases")),
            })
            .collect(),
        Some(other) => panic!("expected soft_labels array, got {other}"),
    }
}

fn parse_timestamp(raw: &str) -> DateTime<Utc> {
    if raw.is_empty() {
        return DateTime::<Utc>::from_timestamp(0, 0).expect("epoch timestamp");
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return dt.with_timezone(&Utc);
    }
    if let Ok(date) = NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        return date
            .and_hms_opt(0, 0, 0)
            .expect("midnight exists")
            .and_utc();
    }
    panic!("unsupported fixture timestamp: {raw}");
}

fn parse_lane(v: Option<&Value>) -> TrustLane {
    match v.and_then(Value::as_str).unwrap_or("trusted") {
        "quarantine" => TrustLane::Quarantine,
        _ => TrustLane::Trusted,
    }
}

fn parse_atom(v: &Value) -> KnowledgeAtom {
    let indexed_at = parse_timestamp(opt_str_field(v, "indexed_at").unwrap_or(""));
    KnowledgeAtom {
        id: opt_str_field(v, "id").unwrap_or("").to_string(),
        source: opt_str_field(v, "source").unwrap_or("").to_string(),
        source_id: opt_str_field(v, "source_id").unwrap_or("").to_string(),
        title: opt_str_field(v, "title").unwrap_or("").to_string(),
        summary: opt_str_field(v, "summary").unwrap_or("").to_string(),
        content: opt_str_field(v, "content").unwrap_or("").to_string(),
        resolution: opt_str_field(v, "resolution").map(str::to_string),
        tags: parse_str_list(v.get("tags")),
        metadata: parse_metadata(v.get("metadata")),
        soft_labels: parse_soft_labels(v.get("soft_labels")),
        trust_lane: parse_lane(v.get("trust_lane")),
        indexed_at,
        source_updated_at: indexed_at,
        last_accessed_at: indexed_at,
        ..Default::default()
    }
}

fn parse_result(v: &Value) -> SearchResult {
    let atom = KnowledgeAtom {
        id: opt_str_field(v, "id").unwrap_or("").to_string(),
        metadata: parse_metadata(v.get("metadata")),
        soft_labels: parse_soft_labels(v.get("soft_labels")),
        trust_lane: parse_lane(v.get("trust_lane")),
        ..Default::default()
    };
    SearchResult {
        atom,
        score: v.get("score").and_then(Value::as_f64).unwrap_or(0.0),
        rank: v.get("rank").and_then(Value::as_u64).unwrap_or(0) as usize,
        matched_by: parse_str_list(v.get("matched_by")),
        degraded: Vec::new(),
    }
}

fn parse_results(v: &Value) -> Vec<SearchResult> {
    v.as_array()
        .unwrap_or_else(|| panic!("expected results array, got {v}"))
        .iter()
        .map(parse_result)
        .collect()
}

fn parse_search_result(v: &Value) -> SearchResult {
    let atom = v
        .get("atom")
        .unwrap_or_else(|| panic!("missing atom in search hit: {v}"));
    SearchResult {
        atom: parse_atom(atom),
        score: v.get("score").and_then(Value::as_f64).unwrap_or(0.0),
        rank: v.get("rank").and_then(Value::as_u64).unwrap_or(0) as usize,
        matched_by: parse_str_list(v.get("matched_by")),
        degraded: Vec::new(),
    }
}

fn parse_search_results(v: &Value) -> Vec<SearchResult> {
    v.as_array()
        .unwrap_or_else(|| panic!("expected hits array, got {v}"))
        .iter()
        .map(parse_search_result)
        .collect()
}

fn format_timestamp(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true)
}

fn wire_atom(atom: &KnowledgeAtom, indexed_at_override: Option<&str>) -> Value {
    let metadata: Map<String, Value> = atom
        .metadata
        .iter()
        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
        .collect();
    let indexed_at = indexed_at_override
        .map(str::to_string)
        .unwrap_or_else(|| format_timestamp(atom.indexed_at));
    json!({
        "id": &atom.id,
        "source": &atom.source,
        "source_id": &atom.source_id,
        "title": &atom.title,
        "summary": &atom.summary,
        "content": &atom.content,
        "resolution": &atom.resolution,
        "tags": &atom.tags,
        "metadata": Value::Object(metadata),
        "trust_lane": atom.trust_lane.as_str(),
        "indexed_at": indexed_at,
    })
}

fn wire_ranked(result: &SearchResult) -> Value {
    json!({
        "id": &result.atom.id,
        "score": result.score,
        "rank": result.rank as u64,
        "matched_by": &result.matched_by,
    })
}

fn wire_ranked_list(results: &[SearchResult]) -> Value {
    Value::Array(results.iter().map(wire_ranked).collect())
}

fn timestamp_from_secs(secs: i64) -> DateTime<Utc> {
    DateTime::<Utc>::from_timestamp(secs, 0)
        .unwrap_or_else(|| panic!("invalid epoch seconds: {secs}"))
}

async fn rust_gate_fixture(input: &Value) -> Value {
    let atom = parse_atom(
        input
            .get("atom")
            .unwrap_or_else(|| panic!("gate missing atom")),
    );
    let trusted: Vec<KnowledgeAtom> = input
        .get("trusted")
        .and_then(Value::as_array)
        .map(|items| items.iter().map(parse_atom).collect())
        .unwrap_or_default();
    let dir = tempfile::tempdir().expect("tempdir for Rust gate oracle");
    let store = SqliteVecStore::open(dir.path().join("store.db"), 4).expect("open temp store");
    for existing in &trusted {
        store
            .upsert(existing)
            .await
            .expect("upsert trusted fixture atom");
    }
    let outcome = rust_gate(&store as &dyn Store, &atom)
        .await
        .expect("Rust gate oracle failed");
    match outcome {
        GateOutcome::Trusted => json!({"outcome": "trusted"}),
        GateOutcome::Quarantine { reason } => json!({"outcome": "quarantine", "reason": reason}),
    }
}

fn rust_vector_cosine(input: &Value) -> Value {
    let parse = |key: &str| -> Vec<f64> {
        input
            .get(key)
            .and_then(Value::as_array)
            .unwrap_or_else(|| panic!("vector_cosine missing array {key}"))
            .iter()
            .map(|x| {
                x.as_f64()
                    .unwrap_or_else(|| panic!("vector_cosine {key} entry is not a number"))
                    as f32 as f64
            })
            .collect()
    };
    let query = parse("query");
    let row = parse("row");
    assert_eq!(query.len(), row.len(), "vector_cosine length mismatch");
    assert!(!query.is_empty(), "vector_cosine empty vector");
    let query_energy: f64 = query.iter().map(|x| x * x).sum();
    let row_energy: f64 = row.iter().map(|x| x * x).sum();
    let dot: f64 = query.iter().zip(&row).map(|(x, y)| x * y).sum();
    let score = (dot / (query_energy * row_energy).sqrt()).clamp(-1.0, 1.0);
    json!({"score": score, "query_energy": query_energy})
}

async fn rust_oracle(input: &Value) -> Value {
    let op = str_field(input, "op");
    match op {
        "normalize_soft_labels" => {
            let labels = parse_soft_labels(input.get("labels"));
            let normalized = normalize_soft_labels(&labels);
            let labels: Vec<Value> = normalized
                .iter()
                .map(|l| {
                    json!({
                        "label_id": l.label_id,
                        "name": l.name,
                        "score": l.score,
                        "aliases": l.aliases,
                    })
                })
                .collect();
            json!({"labels": labels})
        }
        "agent_view_excerpt" => {
            let atom = KnowledgeAtom {
                summary: str_field(input, "summary").to_string(),
                content: str_field(input, "content").to_string(),
                ..Default::default()
            };
            let cap = input
                .get("excerpt_cap")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_EXCERPT_CAP as u64) as usize;
            let view = AgentAtomView::from_atom(&atom, 0.0, cap);
            json!({"excerpt": view.excerpt})
        }
        "environment_profile" => {
            let raw = str_field(input, "raw");
            match raw.parse::<Environment>() {
                Ok(env) => json!({
                    "ok": true,
                    "environment": env.as_str(),
                    "storage_relative": env.storage_relative(),
                    "default_log_filter": env.default_log_filter(),
                    "cli_log_filter": env.cli_log_filter(),
                }),
                Err(err) => json!({"ok": false, "error": err.to_string()}),
            }
        }
        "redact_secrets" => {
            json!({"redacted": redact_secrets(str_field(input, "text"))})
        }
        "config_validate" => {
            let cfg_value = input
                .get("config")
                .expect("config_validate fixture missing config");
            let cfg: Config = serde_json::from_value(cfg_value.clone())
                .unwrap_or_else(|e| panic!("config_validate fixture decode: {e}"));
            match rust_config_validate(&cfg) {
                Ok(()) => json!({"ok": true}),
                Err(err) => json!({"ok": false, "error": err.to_string()}),
            }
        }
        "agent_target" => match AgentTarget::parse(str_field(input, "raw")) {
            Ok(target) => {
                let name = match target {
                    AgentTarget::Cursor => "cursor",
                    AgentTarget::Claude => "claude",
                    AgentTarget::Codex => "codex",
                    AgentTarget::Hermes => "hermes",
                    AgentTarget::All => "all",
                    AgentTarget::None => "none",
                };
                json!({"ok": true, "target": name})
            }
            Err(err) => json!({"ok": false, "error": err.to_string()}),
        },
        "init_walkthrough" => {
            let docs = match input.get("docs") {
                None | Some(Value::Null) => None,
                Some(Value::Object(obj)) => Some(DocsProvision {
                    dir: PathBuf::from(
                        obj.get("dir")
                            .and_then(Value::as_str)
                            .expect("init_walkthrough docs missing dir"),
                    ),
                    starter_written: obj
                        .get("starter_written")
                        .and_then(Value::as_bool)
                        .expect("init_walkthrough docs missing starter_written"),
                }),
                Some(_) => panic!("init_walkthrough docs must be object or null"),
            };
            let mcp_paths: Vec<PathBuf> = input
                .get("mcp_paths")
                .and_then(Value::as_array)
                .expect("init_walkthrough missing mcp_paths")
                .iter()
                .map(|v| {
                    PathBuf::from(
                        v.as_str()
                            .expect("init_walkthrough mcp_paths entry must be string"),
                    )
                })
                .collect();
            let config_path = Path::new(str_field(input, "config_path"));
            let indexed = input
                .get("indexed")
                .and_then(Value::as_bool)
                .expect("init_walkthrough missing indexed");
            match AgentTarget::parse(str_field(input, "agent")) {
                Ok(agent) => json!({
                    "ok": true,
                    "text": init_walkthrough(
                        config_path,
                        docs.as_ref(),
                        &mcp_paths,
                        agent,
                        indexed,
                    ),
                }),
                Err(err) => json!({"ok": false, "error": err.to_string()}),
            }
        }
        "vector_cosine" => rust_vector_cosine(input),
        "fts_sanitize" => json!({"query": sanitize_fts_query(str_field(input, "query"))}),
        "gate" => rust_gate_fixture(input).await,
        "normalize_body" => json!({"normalized": normalize_body(str_field(input, "content"))}),
        "jaccard" => json!({"score": jaccard(str_field(input, "a"), str_field(input, "b"))}),
        "merge_conflict" => {
            let a = parse_atom(input.get("a").expect("merge_conflict missing a"));
            let b = parse_atom(input.get("b").expect("merge_conflict missing b"));
            json!({"conflict": has_merge_conflict(&a, &b)})
        }
        "bodies_similar" => {
            let a = parse_atom(input.get("a").expect("bodies_similar missing a"));
            let b = parse_atom(input.get("b").expect("bodies_similar missing b"));
            let threshold = f64_field_or(input, "threshold", 0.8);
            json!({"similar": bodies_similar(&a, &b, threshold)})
        }
        "survivor" => {
            let a = parse_atom(input.get("a").expect("survivor missing a"));
            let b = parse_atom(input.get("b").expect("survivor missing b"));
            let (survivor, _) = survivor_loser(&a, &b);
            let side = if std::ptr::eq(survivor, &a) {
                0u64
            } else {
                1u64
            };
            json!({"side": side, "id": &survivor.id})
        }
        "merge_additive" => {
            let survivor = parse_atom(
                input
                    .get("survivor")
                    .expect("merge_additive missing survivor"),
            );
            let loser = parse_atom(input.get("loser").expect("merge_additive missing loser"));
            wire_atom(&merge_additive(&survivor, &loser), None)
        }
        "candidate_limit" => {
            let limit = input
                .get("limit")
                .and_then(Value::as_u64)
                .expect("candidate_limit missing u64 limit");
            let limit = usize::try_from(limit).unwrap_or(usize::MAX);
            json!({"limit": candidate_limit(limit) as u64})
        }
        "rrf" => {
            let mut arms: Vec<(Vec<(String, f64)>, &'static str)> = Vec::new();
            for arm in input
                .get("arms")
                .and_then(Value::as_array)
                .expect("rrf missing arms")
            {
                let method = str_field(arm, "method");
                let method: &'static str = Box::leak(method.to_string().into_boxed_str());
                let ids = parse_str_list(arm.get("ids"))
                    .into_iter()
                    .map(|id| (id, 0.0))
                    .collect();
                arms.push((ids, method));
            }
            let k = f64_field_or(input, "k", RRF_K);
            let fused: Vec<Value> = fuse_rrf_ids(&arms, k)
                .iter()
                .map(|f| {
                    json!({
                        "id": &f.id,
                        "score": f.score,
                        "matched_by": &f.matched_by,
                    })
                })
                .collect();
            json!({"fused": fused})
        }
        "soft_label_boost" => {
            let mut results = parse_results(
                input
                    .get("results")
                    .expect("soft_label_boost missing results"),
            );
            apply_soft_label_boost(str_field(input, "query"), &mut results);
            json!({"results": wire_ranked_list(&results)})
        }
        "quality_boost" => {
            let mut results =
                parse_results(input.get("results").expect("quality_boost missing results"));
            apply_quality_score_boost(&mut results);
            json!({"results": wire_ranked_list(&results)})
        }
        "rerank_order" => {
            let results =
                parse_results(input.get("results").expect("rerank_order missing results"));
            let order = parse_str_list(input.get("order"));
            let out = apply_rerank_order(results, &order);
            json!({"results": wire_ranked_list(&out)})
        }
        "quality_score" => {
            let score = dump::compute_quality_score(str_field(input, "content"));
            json!({"score": f64::from(score), "text": format!("{score:.4}")})
        }
        "frontmatter" => {
            let (fields, body) = dump::split_frontmatter(str_field(input, "text"));
            let fields: Map<String, Value> = fields
                .into_iter()
                .map(|(k, v)| (k, Value::String(v)))
                .collect();
            json!({"fields": Value::Object(fields), "body": body})
        }
        "parse_tags" => {
            let raw = opt_str_field(input, "raw");
            json!({"tags": dump::parse_tags(raw)})
        }
        "hashtag_tags" => json!({"tags": dump::parse_hashtag_line_tags(str_field(input, "body"))}),
        "chunk_markdown" => {
            let chunks = dump::chunk_markdown(str_field(input, "body"));
            let chunks: Vec<Value> = chunks
                .iter()
                .map(|c| json!({"heading": &c.heading, "body": &c.body}))
                .collect();
            json!({"chunks": chunks})
        }
        "atomize_markdown" => {
            let source = opt_str_field(input, "source").unwrap_or("");
            let rel_path = str_field(input, "rel_path");
            let text = str_field(input, "text");
            let epoch = timestamp_from_secs(0);
            let atoms: Vec<Value> = dump::atomize_markdown(source, rel_path, text, epoch)
                .iter()
                .map(|atom| wire_atom(atom, Some("")))
                .collect();
            json!({"atoms": atoms})
        }
        "atomize_plain" => {
            let source = opt_str_field(input, "source").unwrap_or("");
            let rel_path = str_field(input, "rel_path");
            let text = str_field(input, "text");
            let epoch = timestamp_from_secs(0);
            let atoms: Vec<Value> = dump::atomize_plain(source, rel_path, text, epoch)
                .iter()
                .map(|atom| wire_atom(atom, Some("")))
                .collect();
            json!({"atoms": atoms})
        }
        "atomize_json" | "atomize_ndjson" => {
            let source = opt_str_field(input, "source").unwrap_or("");
            let rel_path = str_field(input, "rel_path");
            let text = str_field(input, "text");
            let epoch = timestamp_from_secs(0);
            let format = if op == "atomize_json" {
                dump::DumpFormat::Json
            } else {
                dump::DumpFormat::Ndjson
            };
            let atoms = dump::atomize_bytes(source, rel_path, text.as_bytes(), format, epoch)
                .unwrap_or_else(|e| panic!("{op} failed in Rust oracle: {e}"));
            let atoms: Vec<Value> = atoms.iter().map(|atom| wire_atom(atom, Some(""))).collect();
            json!({"atoms": atoms})
        }
        "synthesize_extractive" => {
            let hits = parse_search_results(
                input
                    .get("hits")
                    .expect("synthesize_extractive missing hits"),
            );
            let answer = extractive_answer(str_field(input, "question"), &hits);
            serde_json::to_value(&answer).expect("serialize extractive answer")
        }
        "graph_chain" => {
            let hits = parse_search_results(input.get("hits").expect("graph_chain missing hits"));
            json!({"graph_chain": graph_chain_from_hits(&hits)})
        }
        "who_knows" => {
            let hits = parse_search_results(input.get("hits").expect("who_knows missing hits"));
            json!({"who_knows": who_knows_from_hits(&hits)})
        }
        "diversify_by_source" => {
            let hits =
                parse_search_results(input.get("hits").expect("diversify_by_source missing hits"));
            let limit_u64 = input
                .get("limit")
                .and_then(Value::as_u64)
                .expect("diversify_by_source missing u64 limit");
            let limit = usize::try_from(limit_u64).unwrap_or(usize::MAX);
            let out = diversify_by_source(hits, limit);
            let hits: Vec<Value> = out
                .iter()
                .map(|r| {
                    json!({
                        "id": &r.atom.id,
                        "source": &r.atom.source,
                        "source_id": &r.atom.source_id,
                        "score": r.score,
                        "rank": r.rank as u64,
                        "matched_by": &r.matched_by,
                    })
                })
                .collect();
            json!({"hits": hits})
        }
        "context_chunk_coords" => {
            let atom = parse_atom(
                input
                    .get("atom")
                    .expect("context_chunk_coords missing atom"),
            );
            match chunk_coords(&atom) {
                Some((rel_path, chunk_index)) => json!({
                    "coords": {"rel_path": rel_path, "chunk_index": chunk_index}
                }),
                None => json!({"coords": null}),
            }
        }
        "context_excerpts" => {
            let atom = parse_atom(input.get("atom").expect("context_excerpts missing atom"));
            json!({
                "hit_excerpt": hit_excerpt(&atom),
                "neighbor_snippet": neighbor_snippet(&atom),
            })
        }
        "context_merge" => {
            let parts = parse_str_list(input.get("parts"));
            let cap_u64 = input
                .get("cap")
                .and_then(Value::as_u64)
                .expect("context_merge missing u64 cap");
            let cap = usize::try_from(cap_u64).unwrap_or(usize::MAX);
            json!({"merged": merge_budgeted(&parts, cap)})
        }
        "project_normalize" => json!({"project": normalize_project(str_field(input, "project"))}),
        "resolve_project" => {
            let explicit = opt_str_field(input, "explicit");
            let env = opt_str_field(input, "env");
            json!({"project": resolve_project_from(explicit, env)})
        }
        "write_policy" => {
            let mode = match opt_str_field(input, "mode").unwrap_or("solo") {
                "shared_closed" => WriteMode::SharedClosed,
                _ => WriteMode::Solo,
            };
            let transport = match opt_str_field(input, "transport").unwrap_or("cli") {
                "mcp" => WriteTransport::Mcp,
                "http" => WriteTransport::Http,
                "ingest" => WriteTransport::Ingest,
                _ => WriteTransport::Cli,
            };
            let ctx = WriteContext {
                agent_id: opt_str_field(input, "agent_id").map(str::to_string),
                namespace: opt_str_field(input, "namespace").map(str::to_string),
                transport,
                mode,
                device_id: None,
                conversation_id: None,
                message_id: None,
                proposer: None,
                governor_bypass: false,
            };
            let contains_writes = ctx.contains_writes();
            let actor = ctx.actor();
            let promote_allowed = promote_allowed(&actor, mode);
            let mut metadata = parse_metadata(input.get("metadata"));
            ctx.stamp(&mut metadata);
            let stamped: Map<String, Value> = metadata
                .into_iter()
                .map(|(k, v)| (k, Value::String(v)))
                .collect();
            json!({
                "contains_writes": contains_writes,
                "actor": actor,
                "promote_allowed": promote_allowed,
                "stamped": Value::Object(stamped),
            })
        }
        "actor_transport" => {
            json!({"transport": actor_transport(str_field(input, "actor")).as_str()})
        }
        "tier_classify" => {
            let indexed_at = timestamp_from_secs(i64_field_or(input, "indexed_at", 0));
            let last_accessed_at = timestamp_from_secs(i64_field_or(input, "last_accessed_at", 0));
            let now = timestamp_from_secs(i64_field_or(input, "now", 0));
            let policy = TierPolicy {
                hot_access_days: i64_field_or(input, "hot_access_days", 7),
                hot_index_hours: i64_field_or(input, "hot_index_hours", 48),
                cold_days: i64_field_or(input, "cold_days", 180),
                rules: Vec::new(),
            };
            json!({"tier": classify(indexed_at, last_accessed_at, now, &policy).as_str()})
        }
        "ping" => json!({
            "sha256": crate::hashutil::sha256_hex("abc"),
            "chars": "héllo".chars().count() as u64,
            "lower": "CAFÉ".to_lowercase(),
        }),
        other => panic!("unsupported fixture op in oracle: {other}"),
    }
}

fn assert_json_eq(actual: &Value, expected: &Value, path: &str, tol: f64) {
    match (actual, expected) {
        (Value::Null, Value::Null) => {}
        (Value::Bool(a), Value::Bool(b)) => assert_eq!(a, b, "{path}: bool mismatch"),
        (Value::String(a), Value::String(b)) => assert_eq!(a, b, "{path}: string mismatch"),
        (Value::Number(a), Value::Number(b)) => {
            if let (Some(ai), Some(bi)) = (a.as_i64(), b.as_i64()) {
                assert_eq!(ai, bi, "{path}: integer mismatch");
            } else if let (Some(au), Some(bu)) = (a.as_u64(), b.as_u64()) {
                assert_eq!(au, bu, "{path}: unsigned integer mismatch");
            } else {
                let af = a
                    .as_f64()
                    .unwrap_or_else(|| panic!("{path}: actual number not representable: {a}"));
                let bf = b
                    .as_f64()
                    .unwrap_or_else(|| panic!("{path}: expected number not representable: {b}"));
                let diff = (af - bf).abs();
                let scale = af.abs().max(bf.abs()).max(1.0);
                assert!(
                    diff <= tol * scale,
                    "{path}: number mismatch actual={af} expected={bf} diff={diff}"
                );
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{path}: array length mismatch");
            for (i, (av, bv)) in a.iter().zip(b.iter()).enumerate() {
                assert_json_eq(av, bv, &format!("{path}[{i}]"), tol);
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            assert_eq!(
                a.len(),
                b.len(),
                "{path}: object key count mismatch actual={:?} expected={:?}",
                a.keys().collect::<Vec<_>>(),
                b.keys().collect::<Vec<_>>()
            );
            for (key, av) in a {
                let bv = b
                    .get(key)
                    .unwrap_or_else(|| panic!("{path}: missing key {key} in expected"));
                assert_json_eq(av, bv, &format!("{path}.{key}"), tol);
            }
        }
        (a, b) => panic!("{path}: value mismatch actual={a} expected={b}"),
    }
}

#[tokio::test]
async fn blood_core_matches_rust_oracle_on_all_fixtures() {
    let core = test_core();
    let dir = fixture_dir();
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read fixture dir {}: {e}", dir.display()))
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(".input.json"))
        })
        .collect();
    paths.sort();
    assert_eq!(paths.len(), 207, "unexpected Blood fixture count");

    let mut bloodql_count = 0usize;
    let mut oracle_count = 0usize;
    for path in paths {
        let input = read_json(&path);
        let op = str_field(&input, "op").to_string();
        let blood = core
            .run_op(&input)
            .await
            .unwrap_or_else(|e| panic!("{}: Blood sidecar failed: {e}", path.display()));
        if op == "bloodql" {
            bloodql_count += 1;
            let query = str_field(&input, "query");
            let typed = core
                .plan(query)
                .await
                .unwrap_or_else(|e| panic!("{}: typed BloodQL failed: {e}", path.display()));
            let raw_ok = blood.get("ok").and_then(Value::as_bool);
            match typed {
                BloodQlResult::Plan(plan) => {
                    assert_eq!(
                        raw_ok,
                        Some(true),
                        "{}: typed plan vs raw ok",
                        path.display()
                    );
                    let raw_plan: BloodQlPlan = serde_json::from_value(
                        blood
                            .get("plan")
                            .unwrap_or_else(|| panic!("{}: raw plan missing", path.display()))
                            .clone(),
                    )
                    .unwrap_or_else(|e| panic!("{}: raw plan parse: {e}", path.display()));
                    assert_eq!(plan, raw_plan, "{}: typed plan mismatch", path.display());
                    assert!(
                        !blood
                            .get("plan")
                            .and_then(Value::as_object)
                            .is_some_and(|obj| obj.contains_key("sql")),
                        "{}: BloodQL plan must not contain SQL",
                        path.display()
                    );
                }
                BloodQlResult::Rejected(err) => {
                    assert_eq!(
                        raw_ok,
                        Some(false),
                        "{}: typed rejection vs raw ok",
                        path.display()
                    );
                    let raw_err: BloodQlError = serde_json::from_value(
                        blood
                            .get("error")
                            .unwrap_or_else(|| panic!("{}: raw error missing", path.display()))
                            .clone(),
                    )
                    .unwrap_or_else(|e| panic!("{}: raw error parse: {e}", path.display()));
                    assert_eq!(err, raw_err, "{}: typed error mismatch", path.display());
                }
            }
        } else {
            oracle_count += 1;
            let rust = rust_oracle(&input).await;
            assert_json_eq(&blood, &rust, &format!("{} ({op})", path.display()), 1e-9);
        }
    }
    assert_eq!(bloodql_count, 23, "BloodQL fixture count");
    assert_eq!(oracle_count, 184, "Rust differential fixture count");
}

#[tokio::test]
async fn blood_core_rejects_malformed_json_dumps_like_rust() {
    let core = test_core();
    let epoch = timestamp_from_secs(0);
    let cases = [
        ("atomize_json", "x.json", "{\"a\":"),
        ("atomize_json", "x.json", "42"),
        ("atomize_json", "x.json", "[{\"a\":\"x\"},2]"),
        ("atomize_json", "x.json", "[{\"a\":1},]"),
        ("atomize_ndjson", "x.ndjson", "{\"a\":1}\n{oops}\n"),
        ("atomize_ndjson", "x.ndjson", "{\"a\":1}\n42\n"),
        ("atomize_ndjson", "x.ndjson", "[{\"a\":1}]\n"),
    ];
    for (op, rel_path, text) in cases {
        let format = if op == "atomize_json" {
            dump::DumpFormat::Json
        } else {
            dump::DumpFormat::Ndjson
        };
        let rust = dump::atomize_bytes("notes", rel_path, text.as_bytes(), format, epoch);
        assert!(
            rust.is_err(),
            "Rust oracle unexpectedly accepted {op} {text:?}"
        );
        let request = json!({
            "op": op,
            "source": "notes",
            "rel_path": rel_path,
            "text": text,
        });
        let blood = core.run_op(&request).await;
        assert!(
            matches!(blood, Err(BloodCoreError::SidecarFailed { .. })),
            "Blood sidecar unexpectedly accepted {op} {text:?}: {blood:?}"
        );
    }
}
