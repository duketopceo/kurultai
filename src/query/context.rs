//! Token-budgeted markdown neighbor expansion after ranking.

use crate::brain::DEFAULT_EXCERPT_CAP;
use crate::error::Result;
use crate::store::{ChunkNeighborDirection, ChunkNeighborRequest, SearchFilter, Store};
use crate::types::{KnowledgeAtom, SearchResult, TrustLane};
use std::collections::HashSet;
use std::sync::Arc;

/// Expand markdown hits with same-file prev/next chunk context into `summary`
/// (excerpt source), hit-first, under `DEFAULT_EXCERPT_CAP`.
pub async fn expand_markdown_context(
    store: &Arc<dyn Store>,
    results: Vec<SearchResult>,
) -> Result<Vec<SearchResult>> {
    expand_markdown_context_scoped(store, results, &SearchFilter::default()).await
}

/// [`expand_markdown_context`] limited to what the caller may see: hub lane
/// (#115) and provenance scope. Neighbor
/// text is merged into the hit's `summary`, so it has to be checked here; a
/// later result filter cannot see it.
pub async fn expand_markdown_context_scoped(
    store: &Arc<dyn Store>,
    mut results: Vec<SearchResult>,
    filter: &SearchFilter,
) -> Result<Vec<SearchResult>> {
    if results.is_empty() {
        return Ok(results);
    }

    let top_ids: HashSet<String> = results.iter().map(|r| r.atom.id.clone()).collect();
    let coords: Vec<Option<(String, u32)>> =
        results.iter().map(|r| chunk_coords(&r.atom)).collect();
    let mut requests = Vec::new();
    for (result, coord) in results.iter().zip(coords.iter()) {
        let Some((rel_path, idx)) = coord else {
            continue;
        };
        if *idx > 0 {
            requests.push(ChunkNeighborRequest {
                atom_id: result.atom.id.clone(),
                source: result.atom.source.clone(),
                rel_path: rel_path.clone(),
                chunk_index: idx - 1,
                direction: ChunkNeighborDirection::Prev,
            });
        }
        if let Some(next_idx) = idx.checked_add(1) {
            requests.push(ChunkNeighborRequest {
                atom_id: result.atom.id.clone(),
                source: result.atom.source.clone(),
                rel_path: rel_path.clone(),
                chunk_index: next_idx,
                direction: ChunkNeighborDirection::Next,
            });
        }
    }
    if requests.is_empty() {
        return Ok(results);
    }
    let neighbors = store.get_chunk_neighbors(&requests, filter).await?;

    for (result, coord) in results.iter_mut().zip(coords) {
        let Some((_, idx)) = coord else {
            continue;
        };
        let id = result.atom.id.clone();
        let mut parts: Vec<String> = vec![hit_excerpt(&result.atom)];

        if idx > 0 {
            if let Some(prev) = neighbors.get(&(id.clone(), ChunkNeighborDirection::Prev)) {
                if neighbor_visible(prev, &top_ids, filter) {
                    parts.push(format!("…prev: {}", neighbor_snippet(prev)));
                }
            }
        }
        if let Some(next) = neighbors.get(&(id, ChunkNeighborDirection::Next)) {
            if neighbor_visible(next, &top_ids, filter) {
                parts.push(format!("…next: {}", neighbor_snippet(next)));
            }
        }

        result.atom.summary = merge_budgeted(&parts, DEFAULT_EXCERPT_CAP);
    }

    Ok(results)
}

fn neighbor_visible(
    atom: &KnowledgeAtom,
    top_ids: &HashSet<String>,
    filter: &SearchFilter,
) -> bool {
    atom.trust_lane == TrustLane::Trusted
        && !top_ids.contains(&atom.id)
        && filter.atom_visible(atom)
}

pub(crate) fn chunk_coords(atom: &KnowledgeAtom) -> Option<(String, u32)> {
    let rel = atom.metadata.get("rel_path")?.clone();
    let idx: u32 = atom.metadata.get("chunk_index")?.parse().ok()?;
    Some((rel, idx))
}

pub(crate) fn hit_excerpt(atom: &KnowledgeAtom) -> String {
    if !atom.summary.trim().is_empty() {
        atom.summary.clone()
    } else {
        atom.content.chars().take(DEFAULT_EXCERPT_CAP).collect()
    }
}

pub(crate) fn neighbor_snippet(atom: &KnowledgeAtom) -> String {
    let raw = if !atom.summary.trim().is_empty() {
        atom.summary.as_str()
    } else {
        atom.content.as_str()
    };
    raw.chars().take(120).collect()
}

pub(crate) fn merge_budgeted(parts: &[String], cap: usize) -> String {
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        let sep = if i == 0 { "" } else { "\n" };
        let remaining = cap.saturating_sub(out.chars().count());
        if remaining == 0 {
            break;
        }
        let room = remaining.saturating_sub(sep.chars().count());
        if room == 0 {
            break;
        }
        out.push_str(sep);
        out.extend(part.chars().take(room));
    }
    out.chars().take(cap).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::SqliteVecStore;
    use crate::types::VisibilityScope;

    fn chunk(id: &str, team: &str, rel_path: &str, idx: u32, summary: &str) -> KnowledgeAtom {
        let mut atom = KnowledgeAtom {
            id: id.into(),
            source: "notes".into(),
            source_id: id.into(),
            title: id.into(),
            summary: summary.into(),
            content: summary.into(),
            visibility: VisibilityScope::Team,
            ..Default::default()
        };
        atom.metadata.insert("team_id".into(), team.into());
        atom.metadata.insert("rel_path".into(), rel_path.into());
        atom.metadata.insert("chunk_index".into(), idx.to_string());
        atom
    }

    fn hit(atom: KnowledgeAtom) -> SearchResult {
        SearchResult {
            atom,
            score: 1.0,
            rank: 0,
            matched_by: vec!["fts".into()],
            degraded: Vec::new(),
        }
    }

    fn open_store() -> (tempfile::TempDir, Arc<SqliteVecStore>, Arc<dyn Store>) {
        let dir = tempfile::tempdir().unwrap();
        let sqlite = Arc::new(SqliteVecStore::open(dir.path().join("s.db"), 4).unwrap());
        let store: Arc<dyn Store> = sqlite.clone();
        (dir, sqlite, store)
    }

    #[tokio::test]
    async fn scoped_expansion_skips_other_teams_neighbors() {
        let (_dir, sqlite, store) = open_store();
        let hit_atom = chunk("eng-0", "eng", "README.md", 0, "eng text 0");
        store.upsert(&hit_atom).await.unwrap();
        // Same `rel_path` and index in two teams. The other team's row sorts and
        // inserts first, so a lookup with no team condition would pick it.
        store
            .upsert(&chunk("a-sales-1", "sales", "README.md", 1, "sales text 1"))
            .await
            .unwrap();
        store
            .upsert(&chunk("b-eng-1", "eng", "README.md", 1, "eng text 1"))
            .await
            .unwrap();
        let hits = vec![hit(hit_atom)];

        let unscoped = expand_markdown_context(&store, hits.clone()).await.unwrap();
        assert!(unscoped[0].atom.summary.contains("sales text"));

        let before = sqlite.neighbor_batch_calls();
        let eng = SearchFilter::default().with_hub_team(Some("eng"));
        let scoped = expand_markdown_context_scoped(&store, hits, &eng)
            .await
            .unwrap();
        assert_eq!(sqlite.neighbor_batch_calls() - before, 1);
        assert!(!scoped[0].atom.summary.contains("sales text"));
        assert_eq!(scoped[0].atom.summary, "eng text 0\n…next: eng text 1");
    }

    #[tokio::test]
    async fn expansion_matches_neighbor_order_for_first_middle_and_last() {
        let (_dir, _sqlite, store) = open_store();
        for (idx, summary) in ["zero", "one", "two"].iter().enumerate() {
            store
                .upsert(&chunk(
                    &format!("c{idx}"),
                    "eng",
                    "guide.md",
                    idx as u32,
                    summary,
                ))
                .await
                .unwrap();
        }
        let cases = [
            ("c0", 0, "zero", "zero\n…next: one"),
            ("c1", 1, "one", "one\n…prev: zero\n…next: two"),
            ("c2", 2, "two", "two\n…prev: one"),
        ];
        for (id, idx, summary, expected) in cases {
            let atom = chunk(id, "eng", "guide.md", idx, summary);
            let out =
                expand_markdown_context_scoped(&store, vec![hit(atom)], &SearchFilter::default())
                    .await
                    .unwrap();
            assert_eq!(out[0].atom.summary, expected);
            assert!(out[0].atom.summary.chars().count() <= DEFAULT_EXCERPT_CAP);
        }
    }

    #[tokio::test]
    async fn excludes_untrusted_and_missing_neighbors() {
        let (_dir, _sqlite, store) = open_store();
        let mut quarantined = chunk("bad-prev", "eng", "lane.md", 0, "hidden neighbor");
        quarantined.trust_lane = TrustLane::Quarantine;
        store.upsert(&quarantined).await.unwrap();
        let lane_hit = chunk("lane-hit", "eng", "lane.md", 1, "lane hit");
        store.upsert(&lane_hit).await.unwrap();
        let out =
            expand_markdown_context_scoped(&store, vec![hit(lane_hit)], &SearchFilter::default())
                .await
                .unwrap();
        assert_eq!(out[0].atom.summary, "lane hit");

        let solo = chunk("solo-hit", "eng", "solo.md", 1, "solo hit");
        store.upsert(&solo).await.unwrap();
        let out = expand_markdown_context_scoped(&store, vec![hit(solo)], &SearchFilter::default())
            .await
            .unwrap();
        assert_eq!(out[0].atom.summary, "solo hit");
    }

    #[tokio::test]
    async fn neighbor_already_in_top_results_is_not_repeated() {
        let (_dir, _sqlite, store) = open_store();
        let first = chunk("pair-0", "eng", "pair.md", 0, "zero");
        let second = chunk("pair-1", "eng", "pair.md", 1, "one");
        store.upsert(&first).await.unwrap();
        store.upsert(&second).await.unwrap();
        let out = expand_markdown_context_scoped(
            &store,
            vec![hit(first), hit(second)],
            &SearchFilter::default(),
        )
        .await
        .unwrap();
        assert_eq!(out[0].atom.summary, "zero");
        assert_eq!(out[1].atom.summary, "one");
    }

    #[tokio::test]
    async fn batches_all_neighbor_lookups_in_one_store_call() {
        let (_dir, sqlite, store) = open_store();
        let mut hits = Vec::new();
        for i in 0..3 {
            let rel = format!("file{i}.md");
            for (idx, label) in [(0, "prev"), (1, "center"), (2, "next")] {
                store
                    .upsert(&chunk(
                        &format!("f{i}-{idx}"),
                        "eng",
                        &rel,
                        idx,
                        &format!("{label} {i}"),
                    ))
                    .await
                    .unwrap();
            }
            hits.push(hit(chunk(
                &format!("f{i}-1"),
                "eng",
                &rel,
                1,
                &format!("center {i}"),
            )));
        }
        let before = sqlite.neighbor_batch_calls();
        let out = expand_markdown_context_scoped(&store, hits, &SearchFilter::default())
            .await
            .unwrap();
        assert_eq!(sqlite.neighbor_batch_calls() - before, 1);
        for (i, result) in out.iter().enumerate() {
            assert_eq!(
                result.atom.summary,
                format!("center {i}\n…prev: prev {i}\n…next: next {i}")
            );
        }
    }

    #[test]
    fn merge_hit_first_under_cap() {
        let merged = merge_budgeted(
            &["HIT".into(), "…prev: PREVIOUS".into(), "…next: NEXT".into()],
            20,
        );
        assert!(merged.starts_with("HIT"));
        assert!(merged.chars().count() <= 20);
    }
}
