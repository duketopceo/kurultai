//! Token-budgeted markdown neighbor expansion after ranking.

use crate::brain::DEFAULT_EXCERPT_CAP;
use crate::error::Result;
use crate::store::{SearchFilter, Store};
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

    for result in &mut results {
        let Some((rel_path, idx)) = chunk_coords(&result.atom) else {
            continue;
        };
        let source = result.atom.source.clone();

        let mut parts: Vec<String> = Vec::new();
        parts.push(hit_excerpt(&result.atom));

        if idx > 0 {
            let prev = store
                .get_by_chunk_meta_scoped(&source, &rel_path, idx - 1, filter)
                .await?;
            if let Some(prev) = prev {
                if prev.trust_lane == TrustLane::Trusted
                    && !top_ids.contains(&prev.id)
                    && filter.atom_visible(&prev)
                {
                    parts.push(format!("…prev: {}", neighbor_snippet(&prev)));
                }
            }
        }

        let next = store
            .get_by_chunk_meta_scoped(&source, &rel_path, idx + 1, filter)
            .await?;
        if let Some(next) = next {
            if next.trust_lane == TrustLane::Trusted
                && !top_ids.contains(&next.id)
                && filter.atom_visible(&next)
            {
                parts.push(format!("…next: {}", neighbor_snippet(&next)));
            }
        }

        let merged = merge_budgeted(&parts, DEFAULT_EXCERPT_CAP);
        result.atom.summary = merged;
    }

    Ok(results)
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

    #[tokio::test]
    async fn scoped_expansion_skips_other_teams_neighbors() {
        use crate::store::SqliteVecStore;
        use crate::types::VisibilityScope;

        let dir = tempfile::tempdir().unwrap();
        let store: Arc<dyn Store> =
            Arc::new(SqliteVecStore::open(dir.path().join("s.db"), 4).unwrap());
        let chunk = |id: &str, team: &str, idx: u32| {
            let mut a = KnowledgeAtom {
                id: id.into(),
                source: "notes".into(),
                source_id: id.into(),
                title: id.into(),
                summary: format!("{team} text {idx}"),
                content: format!("{team} text {idx}"),
                visibility: VisibilityScope::Team,
                ..Default::default()
            };
            a.metadata.insert("team_id".into(), team.into());
            a.metadata.insert("rel_path".into(), "README.md".into());
            a.metadata.insert("chunk_index".into(), idx.to_string());
            a
        };
        let hit = chunk("eng-0", "eng", 0);
        store.upsert(&hit).await.unwrap();
        // Same `rel_path` and index in two teams. The other team's row sorts and
        // inserts first, so a lookup with no team condition would pick it.
        store.upsert(&chunk("a-sales-1", "sales", 1)).await.unwrap();
        store.upsert(&chunk("b-eng-1", "eng", 1)).await.unwrap();
        let hits = vec![SearchResult {
            atom: hit,
            score: 1.0,
            rank: 0,
            matched_by: vec!["fts".into()],
            degraded: Vec::new(),
        }];

        let unscoped = expand_markdown_context(&store, hits.clone()).await.unwrap();
        assert!(unscoped[0].atom.summary.contains("sales text"));

        let eng = SearchFilter::default().with_hub_team(Some("eng"));
        let scoped = expand_markdown_context_scoped(&store, hits, &eng)
            .await
            .unwrap();
        assert!(!scoped[0].atom.summary.contains("sales text"));
        assert!(
            scoped[0].atom.summary.contains("eng text 1"),
            "own neighbor survives: {}",
            scoped[0].atom.summary
        );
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
