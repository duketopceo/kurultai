#![cfg(feature = "blood-core")]

use chrono::Utc;
use kurultai::embed::Embedder;
use kurultai::error::Result;
use kurultai::query::hybrid_search_filtered;
use kurultai::rerank::Reranker;
use kurultai::store::{SearchFilter, SqliteVecStore, Store};
use kurultai::types::{KnowledgeAtom, SearchResult, SoftLabel, TrustLane};
use serde_json::Value;
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

struct FixedQueryEmbedder {
    query_vec: Vec<f32>,
}

#[async_trait::async_trait]
impl Embedder for FixedQueryEmbedder {
    fn name(&self) -> &str {
        "fixed-query"
    }

    fn dim(&self) -> usize {
        self.query_vec.len()
    }

    fn is_live(&self) -> bool {
        true
    }

    async fn embed(&self, _text: &str) -> Result<Vec<f32>> {
        Ok(self.query_vec.clone())
    }

    async fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        Ok(texts.iter().map(|_| self.query_vec.clone()).collect())
    }
}

struct FixedReranker {
    order: Vec<String>,
}

#[async_trait::async_trait]
impl Reranker for FixedReranker {
    fn name(&self) -> &str {
        "fixed"
    }

    async fn rerank(&self, _query: &str, _candidates: &[(String, String)]) -> Result<Vec<String>> {
        Ok(self.order.clone())
    }
}

fn atom(
    id: &str,
    content: &str,
    embedding: Vec<f32>,
    quality: &str,
    trust_lane: TrustLane,
) -> KnowledgeAtom {
    let mut metadata = HashMap::new();
    metadata.insert("quality_score".into(), quality.into());
    KnowledgeAtom {
        id: id.into(),
        source: "agent".into(),
        source_id: format!("/{id}"),
        title: id.into(),
        summary: content.into(),
        content: content.into(),
        tags: vec!["ops".into()],
        source_updated_at: Utc::now(),
        indexed_at: Utc::now(),
        embedding: Some(embedding),
        metadata,
        trust_lane,
        ..Default::default()
    }
}

fn write_script(path: &Path, body: &str) {
    std::fs::write(path, body).expect("write script");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod script");
}

fn ids_of(hits: &[SearchResult]) -> Vec<String> {
    hits.iter().map(|h| h.atom.id.clone()).collect()
}

fn assert_same_hits(actual: &[SearchResult], expected: &[SearchResult]) {
    assert_eq!(ids_of(actual), ids_of(expected));
    for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
        assert_eq!(actual.rank, index);
        assert_eq!(actual.rank, expected.rank);
        assert_eq!(actual.matched_by, expected.matched_by);
        assert!(
            (actual.score - expected.score).abs() < 1e-12,
            "score {} != {}",
            actual.score,
            expected.score
        );
    }
}

fn read_requests(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).expect("logged JSON"))
        .collect()
}

fn clear_log(path: &Path) {
    let _ = std::fs::remove_file(path);
}

#[tokio::test]
async fn ranking_uses_blood_when_enabled_and_falls_back() {
    std::env::set_var("KURULTAI_FEATURE_BLOOD_CORE", "0");
    std::env::remove_var("KURULTAI_BLOOD_CORE_BIN");
    std::env::remove_var("KURULTAI_BLOOD_CORE_TIMEOUT_MS");

    let real_bin = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("blood")
        .join("kurultai-core");
    assert!(
        real_bin.is_file(),
        "Blood sidecar binary missing at {}; build it with: cd blood && blood build --release -o kurultai-core",
        real_bin.display()
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let log_path = dir.path().join("requests.log");
    let wrapper = dir.path().join("blood-wrapper.sh");
    let script = format!(
        r#"#!/bin/sh
dir=$(dirname "$0")
req=$(cat)
printf '%s\n' "$req" >> "$dir/requests.log"
case "$req" in
  *'"op":"soft_label_boost"'*)
    if [ -f "$dir/corrupt-soft" ]; then printf '%s' '{{"results":[]}}'; exit 0; fi ;;
  *'"op":"quality_boost"'*)
    if [ -f "$dir/corrupt-quality" ]; then printf '%s' '{{"results":[]}}'; exit 0; fi ;;
  *'"op":"rerank_order"'*)
    if [ -f "$dir/corrupt-rerank" ]; then printf '%s' '{{"results":[]}}'; exit 0; fi ;;
esac
printf '%s' "$req" | '{}'
"#,
        real_bin.display()
    );
    write_script(&wrapper, &script);

    let store: Arc<dyn Store> =
        Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).expect("open store"));

    let mut soft = atom(
        "soft",
        "ALPHAUNIQUE soft content",
        vec![0.9, 0.1, 0.0, 0.0],
        "1.0",
        TrustLane::Trusted,
    );
    soft.soft_labels = vec![SoftLabel {
        label_id: 1,
        name: "alphaunique".into(),
        score: 1.0,
        aliases: vec![],
    }];
    store.upsert(&soft).await.expect("seed soft");
    store
        .upsert(&atom(
            "trusted",
            "ALPHAUNIQUE trusted content",
            vec![0.8, 0.2, 0.0, 0.0],
            "0.8",
            TrustLane::Trusted,
        ))
        .await
        .expect("seed trusted");
    store
        .upsert(&atom(
            "quarantine",
            "ALPHAUNIQUE quarantine content",
            vec![0.7, 0.3, 0.0, 0.0],
            "1.0",
            TrustLane::Quarantine,
        ))
        .await
        .expect("seed quarantine");
    store
        .upsert(&atom(
            "vec_only",
            "no alpha keyword here",
            vec![0.99, 0.01, 0.0, 0.0],
            "0.5",
            TrustLane::Trusted,
        ))
        .await
        .expect("seed vec_only");

    let embedder: Arc<dyn Embedder> = Arc::new(FixedQueryEmbedder {
        query_vec: vec![1.0, 0.0, 0.0, 0.0],
    });
    let reranker: Arc<dyn Reranker> = Arc::new(FixedReranker {
        order: vec![
            "vec_only".into(),
            "quarantine".into(),
            "trusted".into(),
            "soft".into(),
            "missing".into(),
        ],
    });
    let empty_reranker: Arc<dyn Reranker> = Arc::new(FixedReranker { order: vec![] });

    let baseline = hybrid_search_filtered(
        &store,
        &embedder,
        &reranker,
        "ALPHAUNIQUE",
        10,
        SearchFilter::trusted(false),
    )
    .await
    .expect("baseline hybrid");
    assert_eq!(baseline.len(), 4, "baseline ids: {:?}", ids_of(&baseline));
    let baseline_by_id: HashMap<_, _> = baseline
        .iter()
        .map(|result| (result.atom.id.as_str(), result))
        .collect();
    assert!(baseline_by_id["soft"]
        .matched_by
        .iter()
        .any(|m| m == "soft_label"));
    assert!(baseline_by_id["soft"]
        .matched_by
        .iter()
        .any(|m| m == "quality"));
    assert!(baseline_by_id["trusted"]
        .matched_by
        .iter()
        .any(|m| m == "quality"));
    assert!(!baseline_by_id["quarantine"]
        .matched_by
        .iter()
        .any(|m| m == "quality"));
    assert!(
        !log_path.exists(),
        "flag off must not spawn the sidecar for ranking"
    );

    let empty_baseline = hybrid_search_filtered(
        &store,
        &embedder,
        &empty_reranker,
        "ALPHAUNIQUE",
        10,
        SearchFilter::trusted(false),
    )
    .await
    .expect("empty-order baseline");
    assert!(!log_path.exists());

    std::env::set_var("KURULTAI_FEATURE_BLOOD_CORE", "1");
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &wrapper);
    let hits = hybrid_search_filtered(
        &store,
        &embedder,
        &reranker,
        "ALPHAUNIQUE",
        10,
        SearchFilter::trusted(false),
    )
    .await
    .expect("Blood-backed hybrid");
    assert_same_hits(&hits, &baseline);

    let logged = read_requests(&log_path);
    let ops: Vec<&str> = logged
        .iter()
        .filter_map(|request| request["op"].as_str())
        .collect();
    for expected_op in ["rrf", "soft_label_boost", "quality_boost", "rerank_order"] {
        assert!(
            ops.contains(&expected_op),
            "missing {expected_op} in {ops:?}"
        );
    }
    let soft_request = logged
        .iter()
        .find(|request| request["op"] == "soft_label_boost")
        .expect("soft request");
    assert_eq!(soft_request["query"], "ALPHAUNIQUE");
    let soft_results = soft_request["results"].as_array().expect("soft results");
    let soft_input = soft_results
        .iter()
        .find(|result| result["id"] == "soft")
        .expect("soft input");
    assert_eq!(soft_input["soft_labels"][0]["name"], "alphaunique");
    assert_eq!(soft_input["trust_lane"], "trusted");
    assert_eq!(soft_input["metadata"]["quality_score"], "1.0");
    let quality_request = logged
        .iter()
        .find(|request| request["op"] == "quality_boost")
        .expect("quality request");
    let quality_results = quality_request["results"]
        .as_array()
        .expect("quality results");
    let quarantine_input = quality_results
        .iter()
        .find(|result| result["id"] == "quarantine")
        .expect("quarantine input");
    assert_eq!(quarantine_input["trust_lane"], "quarantine");
    let rerank_request = logged
        .iter()
        .find(|request| request["op"] == "rerank_order")
        .expect("rerank request");
    assert_eq!(rerank_request["order"].as_array().unwrap().len(), 5);

    for op_name in ["corrupt-soft", "corrupt-quality", "corrupt-rerank"] {
        clear_log(&log_path);
        std::fs::write(dir.path().join(op_name), "1").expect("write corrupt marker");
        let hits = hybrid_search_filtered(
            &store,
            &embedder,
            &reranker,
            "ALPHAUNIQUE",
            10,
            SearchFilter::trusted(false),
        )
        .await
        .expect("invalid ranking output fallback");
        assert_same_hits(&hits, &baseline);
        let logged = read_requests(&log_path);
        let expected_op = match op_name {
            "corrupt-soft" => "soft_label_boost",
            "corrupt-quality" => "quality_boost",
            _ => "rerank_order",
        };
        assert!(
            logged.iter().any(|request| request["op"] == expected_op),
            "expected {expected_op} request in {logged:?}"
        );
        clear_log(&log_path);
        let _ = std::fs::remove_file(dir.path().join(op_name));
    }

    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", dir.path().join("missing-bin"));
    let hits = hybrid_search_filtered(
        &store,
        &embedder,
        &reranker,
        "ALPHAUNIQUE",
        10,
        SearchFilter::trusted(false),
    )
    .await
    .expect("missing sidecar fallback");
    assert_same_hits(&hits, &baseline);

    let slow_script = dir.path().join("slow.sh");
    write_script(
        &slow_script,
        "#!/bin/sh\ncat >/dev/null\nsleep 0.2\nprintf '%s' '{}'\n",
    );
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &slow_script);
    std::env::set_var("KURULTAI_BLOOD_CORE_TIMEOUT_MS", "10");
    let hits = hybrid_search_filtered(
        &store,
        &embedder,
        &reranker,
        "ALPHAUNIQUE",
        10,
        SearchFilter::trusted(false),
    )
    .await
    .expect("timeout fallback");
    assert_same_hits(&hits, &baseline);
    std::env::remove_var("KURULTAI_BLOOD_CORE_TIMEOUT_MS");

    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &wrapper);
    clear_log(&log_path);
    let hits = hybrid_search_filtered(
        &store,
        &embedder,
        &empty_reranker,
        "ALPHAUNIQUE",
        10,
        SearchFilter::trusted(false),
    )
    .await
    .expect("empty order hybrid");
    assert_same_hits(&hits, &empty_baseline);
    let logged = read_requests(&log_path);
    assert!(logged
        .iter()
        .any(|request| request["op"] == "soft_label_boost"));
    assert!(logged
        .iter()
        .any(|request| request["op"] == "quality_boost"));
    assert!(!logged.iter().any(|request| request["op"] == "rerank_order"));

    std::env::remove_var("KURULTAI_FEATURE_BLOOD_CORE");
    std::env::remove_var("KURULTAI_BLOOD_CORE_BIN");
    std::env::remove_var("KURULTAI_BLOOD_CORE_TIMEOUT_MS");
}
