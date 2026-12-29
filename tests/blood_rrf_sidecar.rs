#![cfg(feature = "blood-core")]

use chrono::Utc;
use kurultai::blood_core::BloodCore;
use kurultai::embed::Embedder;
use kurultai::error::Result;
use kurultai::query::{candidate_limit, fuse_rrf_ids, hybrid_search, RRF_K};
use kurultai::rerank::{NullReranker, Reranker};
use kurultai::store::{SearchFilter, SqliteVecStore, Store};
use kurultai::types::{KnowledgeAtom, SearchResult};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

struct FixedQueryEmbedder {
    dim: usize,
    query_vec: Vec<f32>,
}

#[async_trait::async_trait]
impl Embedder for FixedQueryEmbedder {
    fn name(&self) -> &str {
        "fixed-query"
    }

    fn dim(&self) -> usize {
        self.dim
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

fn atom(id: &str, content: &str, embedding: Vec<f32>) -> KnowledgeAtom {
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
        metadata: Default::default(),
        ..Default::default()
    }
}

fn write_script(path: &Path, body: &str) {
    std::fs::write(path, body).expect("write fake sidecar");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake sidecar");
}

fn ids_of(hits: &[SearchResult]) -> Vec<String> {
    hits.iter().map(|h| h.atom.id.clone()).collect()
}

fn assert_same_hits(actual: &[SearchResult], expected: &[SearchResult]) {
    assert_eq!(ids_of(actual), ids_of(expected));
    for (actual, expected) in actual.iter().zip(expected) {
        assert_eq!(actual.matched_by, expected.matched_by);
        assert!(
            (actual.score - expected.score).abs() < 1e-12,
            "score {} != {}",
            actual.score,
            expected.score
        );
    }
}

#[tokio::test]
async fn rrf_uses_blood_when_enabled_and_falls_back() {
    std::env::remove_var("KURULTAI_FEATURE_BLOOD_CORE");
    std::env::remove_var("KURULTAI_BLOOD_CORE_BIN");
    std::env::remove_var("KURULTAI_BLOOD_CORE_TIMEOUT_MS");

    let dir = tempfile::tempdir().expect("tempdir");
    let script = dir.path().join("fake-blood.sh");
    write_script(
        &script,
        r#"#!/bin/sh
dir=$(dirname "$0")
req=$(cat)
printf '%s\n' "$req" >> "$dir/requests.log"
case "$req" in
  *'"op":"fts_sanitize"'*) printf '%s' '{"query":"\"ALPHAUNIQUE\""}' ;;
  *'"op":"rrf"'*) cat "$dir/rrf-response.json" ;;
  *) printf '%s' '{"error":"unexpected"}' ;;
esac
"#,
    );
    let response_path = dir.path().join("rrf-response.json");

    let store: Arc<dyn Store> =
        Arc::new(SqliteVecStore::open(dir.path().join("store.db"), 4).expect("open store"));
    store
        .upsert(&atom(
            "shared",
            "ALPHAUNIQUE shared content",
            vec![1.0, 0.0, 0.0, 0.0],
        ))
        .await
        .expect("seed shared");
    store
        .upsert(&atom(
            "fts_only",
            "ALPHAUNIQUE appears in FTS only",
            vec![0.0, 1.0, 0.0, 0.0],
        ))
        .await
        .expect("seed fts_only");
    store
        .upsert(&atom(
            "vec_only",
            "no alpha keyword here",
            vec![0.95, 0.05, 0.0, 0.0],
        ))
        .await
        .expect("seed vec_only");

    let embedder: Arc<dyn Embedder> = Arc::new(FixedQueryEmbedder {
        dim: 4,
        query_vec: vec![1.0, 0.0, 0.0, 0.0],
    });
    let reranker: Arc<dyn Reranker> = Arc::new(NullReranker::new());
    let cand = candidate_limit(10);

    std::env::set_var("KURULTAI_FEATURE_BLOOD_CORE", "0");
    let baseline = hybrid_search(&store, &embedder, &reranker, "ALPHAUNIQUE", 10)
        .await
        .expect("baseline hybrid");
    assert!(!baseline.is_empty());
    assert!(
        !dir.path().join("requests.log").exists(),
        "flag off must not spawn the sidecar"
    );

    let fts_expected = store
        .fts_search_ids("ALPHAUNIQUE", cand, SearchFilter::default())
        .await
        .expect("fts arm");
    let vec_expected = store
        .vector_search_ids(&[1.0, 0.0, 0.0, 0.0], cand, SearchFilter::default())
        .await
        .expect("vector arm");
    assert!(!fts_expected.is_empty());
    assert!(!vec_expected.is_empty());

    let mut expected_methods: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (id, _) in &fts_expected {
        expected_methods
            .entry(id.clone())
            .or_default()
            .insert("fts".into());
    }
    for (id, _) in &vec_expected {
        expected_methods
            .entry(id.clone())
            .or_default()
            .insert("vector".into());
    }
    let mut expected_ids: Vec<String> = expected_methods.keys().cloned().collect();
    expected_ids.reverse();
    let fused: Vec<Value> = expected_ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            json!({
                "id": id,
                "score": 1.0 - i as f64 * 0.01,
                "matched_by": expected_methods[id].iter().collect::<Vec<_>>(),
            })
        })
        .collect();
    std::fs::write(
        &response_path,
        serde_json::to_string(&json!({"fused": fused})).unwrap(),
    )
    .expect("write RRF response");

    std::env::set_var("KURULTAI_FEATURE_BLOOD_CORE", "1");
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &script);
    let hits = hybrid_search(&store, &embedder, &reranker, "ALPHAUNIQUE", 10)
        .await
        .expect("enabled hybrid");
    assert_eq!(
        ids_of(&hits),
        expected_ids,
        "enabled flag must use the validated RRF order returned by Blood"
    );

    let logged: Vec<Value> = std::fs::read_to_string(dir.path().join("requests.log"))
        .expect("request log")
        .lines()
        .map(|line| serde_json::from_str(line).expect("logged JSON"))
        .collect();
    let rrf_request = logged
        .iter()
        .find(|request| request["op"] == "rrf")
        .unwrap_or_else(|| panic!("missing RRF request in {logged:?}"));
    assert_eq!(rrf_request["k"].as_f64(), Some(RRF_K));
    let arms = rrf_request["arms"].as_array().expect("arms array");
    assert_eq!(arms.len(), 2);
    assert_eq!(arms[0]["method"], "fts");
    assert_eq!(
        arms[0]["ids"],
        json!(fts_expected.iter().map(|(id, _)| id).collect::<Vec<_>>())
    );
    assert_eq!(arms[1]["method"], "vector");
    assert_eq!(
        arms[1]["ids"],
        json!(vec_expected.iter().map(|(id, _)| id).collect::<Vec<_>>())
    );

    std::env::set_var("KURULTAI_BLOOD_CORE_TIMEOUT_MS", "not-a-number");
    let hits = hybrid_search(&store, &embedder, &reranker, "ALPHAUNIQUE", 10)
        .await
        .expect("invalid timeout fallback");
    assert_same_hits(&hits, &baseline);
    std::env::remove_var("KURULTAI_BLOOD_CORE_TIMEOUT_MS");

    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", dir.path().join("missing-bin"));
    let hits = hybrid_search(&store, &embedder, &reranker, "ALPHAUNIQUE", 10)
        .await
        .expect("missing sidecar fallback");
    assert_same_hits(&hits, &baseline);

    let failed_script = dir.path().join("failed.sh");
    write_script(&failed_script, "#!/bin/sh\ncat >/dev/null\nexit 1\n");
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &failed_script);
    let hits = hybrid_search(&store, &embedder, &reranker, "ALPHAUNIQUE", 10)
        .await
        .expect("process failure fallback");
    assert_same_hits(&hits, &baseline);

    let narrow_script = dir.path().join("narrow.sh");
    write_script(
        &narrow_script,
        r#"#!/bin/sh
dir=$(dirname "$0")
req=$(cat)
case "$req" in
  *'"op":"fts_sanitize"'*) printf '%s' '{"query":"\"ALPHAUNIQUE\""}' ;;
  *) printf '%s' '{"fused":[{"id":"ghost","score":1.0,"matched_by":["fts"]}]}' ;;
esac
"#,
    );
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &narrow_script);
    let hits = hybrid_search(&store, &embedder, &reranker, "ALPHAUNIQUE", 10)
        .await
        .expect("invalid RRF output fallback");
    assert_same_hits(&hits, &baseline);

    std::fs::write(&response_path, "not json").expect("write malformed response");
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &script);
    let hits = hybrid_search(&store, &embedder, &reranker, "ALPHAUNIQUE", 10)
        .await
        .expect("malformed JSON fallback");
    assert_same_hits(&hits, &baseline);

    let slow_script = dir.path().join("slow.sh");
    write_script(
        &slow_script,
        "#!/bin/sh\ncat >/dev/null\nsleep 0.2\nprintf '%s' '{\"fused\":[]}'\n",
    );
    std::env::set_var("KURULTAI_BLOOD_CORE_BIN", &slow_script);
    std::env::set_var("KURULTAI_BLOOD_CORE_TIMEOUT_MS", "10");
    let hits = hybrid_search(&store, &embedder, &reranker, "ALPHAUNIQUE", 10)
        .await
        .expect("timeout fallback");
    assert_same_hits(&hits, &baseline);

    std::env::remove_var("KURULTAI_FEATURE_BLOOD_CORE");
    std::env::remove_var("KURULTAI_BLOOD_CORE_BIN");
    std::env::remove_var("KURULTAI_BLOOD_CORE_TIMEOUT_MS");
}

#[tokio::test]
async fn real_blood_rrf_matches_rust() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("blood")
        .join("kurultai-core");
    assert!(
        path.is_file(),
        "Blood sidecar binary missing at {}; build it with: cd blood && blood build --release -o kurultai-core",
        path.display()
    );
    let core = BloodCore::new(path);
    let arms = vec![
        (
            vec![("shared".to_string(), 0.9), ("fts_only".to_string(), 0.7)],
            "fts",
        ),
        (
            vec![("shared".to_string(), 0.95), ("vec_only".to_string(), 0.8)],
            "vector",
        ),
    ];
    let expected = fuse_rrf_ids(&arms, RRF_K);
    let actual = core.fuse_rrf_ids(&arms).await.expect("Blood RRF");
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(&expected) {
        assert_eq!(actual.id, expected.id);
        assert_eq!(actual.matched_by, expected.matched_by);
        assert!(
            (actual.score - expected.score).abs() < 1e-12,
            "Blood score {} != Rust {}",
            actual.score,
            expected.score
        );
    }

    let empty_arms = vec![
        (Vec::<(String, f64)>::new(), "fts"),
        (Vec::<(String, f64)>::new(), "vector"),
    ];
    assert!(core
        .fuse_rrf_ids(&empty_arms)
        .await
        .expect("empty Blood RRF")
        .is_empty());
}
