//! Duplicate handling across pending-removal and superseded rows (#607 U2).
//! Each scenario takes a store with no atoms in it, so both backends run them.

use crate::connectors::{Connector, Listing};
use crate::embed::{Embedder, NullEmbedder};
use crate::error::Result;
use crate::pipeline::IndexPipeline;
use crate::store::{SearchFilter, Store};
use crate::types::{KnowledgeAtom, SourceConfig, TrustLane, VisibilityScope};
use chrono::{Duration, Utc};
use std::sync::Arc;

const BODY: &str = "zephyr runbook: detailed operational notes about deployments, migrations, \
                    rollbacks, checksums, and verification steps for the production cluster.";

struct Files {
    atoms: Vec<KnowledgeAtom>,
    listing: Listing,
}

#[async_trait::async_trait]
impl Connector for Files {
    fn name(&self) -> &str {
        "files"
    }
    async fn init(&mut self, _config: &SourceConfig) -> Result<()> {
        Ok(())
    }
    async fn poll(&self) -> Result<Vec<KnowledgeAtom>> {
        Ok(self.atoms.clone())
    }
    async fn full_sync(&self) -> Result<Vec<KnowledgeAtom>> {
        Ok(self.atoms.clone())
    }
    fn listing(&self) -> Listing {
        self.listing
    }
}

fn atom(source: &str, id: &str, content: &str) -> KnowledgeAtom {
    let mut a = KnowledgeAtom {
        id: id.into(),
        source: source.into(),
        source_id: format!("/{id}.md"),
        title: "Runbook".into(),
        summary: "Runbook".into(),
        content: content.into(),
        tags: vec!["ops".into()],
        source_updated_at: Utc::now(),
        indexed_at: Utc::now(),
        visibility: VisibilityScope::Team,
        ..Default::default()
    };
    a.metadata.insert("team_id".into(), "team-test".into());
    a
}

async fn index(store: &Arc<dyn Store>, source: &str, full: bool, atoms: &[KnowledgeAtom]) {
    index_listed(store, source, full, Listing::Complete, atoms).await;
}

async fn index_listed(
    store: &Arc<dyn Store>,
    source: &str,
    full: bool,
    listing: Listing,
    atoms: &[KnowledgeAtom],
) {
    let pipeline = IndexPipeline::new(Arc::clone(store), Arc::new(NullEmbedder::new(4)));
    let files = Files {
        atoms: atoms.to_vec(),
        listing,
    };
    pipeline
        .index_connector(source, &files, full)
        .await
        .unwrap();
}

async fn get(store: &Arc<dyn Store>, id: &str) -> KnowledgeAtom {
    store.get(id).await.unwrap().unwrap()
}

/// Ids a default search returns for [`BODY`].
async fn visible(store: &Arc<dyn Store>) -> Vec<String> {
    let mut ids: Vec<String> = store
        .fts_search("zephyr", 20, SearchFilter::trusted(true))
        .await
        .unwrap()
        .into_iter()
        .map(|hit| hit.0.id)
        .collect();
    ids.sort();
    ids
}

/// The sweep's dedupe step. `sweep::run` also prunes ontology tables, which a
/// Postgres store does not have.
async fn fold_duplicates(store: &Arc<dyn Store>) -> usize {
    let groups = store.duplicate_content_groups().await.unwrap();
    for (_, ids) in &groups {
        let (keeper, rest) = ids.split_first().unwrap();
        store
            .mark_superseded(rest, keeper, Utc::now())
            .await
            .unwrap();
    }
    groups.len()
}

async fn pend(store: &Arc<dyn Store>, id: &str) {
    let recorded = store
        .mark_pending_removal(&[id.to_string()], Utc::now())
        .await
        .unwrap();
    assert_eq!(recorded, 1);
}

/// Two identical files: whichever one goes missing, the other ends up trusted.
pub(crate) async fn either_twin_survives(store: Arc<dyn Store>, leaving: &str, full: bool) {
    let a = atom("left", "a-twin", BODY);
    let b = atom("right", "b-twin", BODY);
    index(&store, "left", true, std::slice::from_ref(&a)).await;
    index(&store, "right", true, std::slice::from_ref(&b)).await;
    assert_eq!(visible(&store).await, ["a-twin"]);

    pend(&store, leaving).await;
    let (stays, source) = if leaving == "a-twin" {
        (b, "right")
    } else {
        (a, "left")
    };
    index(&store, source, full, std::slice::from_ref(&stays)).await;
    assert_eq!(get(&store, &stays.id).await.trust_lane, TrustLane::Trusted);

    store.delete_atom(leaving).await.unwrap();
    assert!(store.pending_removal_ids().await.unwrap().is_empty());
    assert_eq!(visible(&store).await, [stays.id.as_str()]);
}

/// A rename seen as "old file missing, new file present".
pub(crate) async fn rename_leaves_one_copy(store: Arc<dyn Store>) {
    let old = atom("notes", "old-name", BODY);
    index(&store, "notes", false, &[old]).await;
    pend(&store, "old-name").await;

    let new = atom("notes", "new-name", BODY);
    index(&store, "notes", false, std::slice::from_ref(&new)).await;
    assert_eq!(get(&store, "new-name").await.trust_lane, TrustLane::Trusted);

    let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
    super::near_dupe::run_near_dupe_pass(store.as_ref(), &embedder, None)
        .await
        .unwrap();
    assert_eq!(fold_duplicates(&store).await, 0);

    store.delete_atom("old-name").await.unwrap();
    assert_eq!(visible(&store).await, ["new-name"]);
}

/// A sweep folded the new name into the old one before the old one went missing.
pub(crate) async fn pending_keeper_releases_its_copies(store: Arc<dyn Store>) {
    let mut old = atom("notes", "old-name", BODY);
    old.indexed_at = Utc::now() - Duration::days(1);
    let new = atom("notes", "new-name", BODY);
    store.upsert_batch(&[old, new]).await.unwrap();
    assert_eq!(fold_duplicates(&store).await, 1);
    assert_eq!(visible(&store).await, ["old-name"]);

    pend(&store, "old-name").await;
    assert!(get(&store, "new-name").await.superseded_by.is_none());

    // A sweep that read its groups earlier cannot fold the copy back.
    let marked = store
        .mark_superseded(&["new-name".to_string()], "old-name", Utc::now())
        .await
        .unwrap();
    assert_eq!(marked, 0);

    store.delete_atom("old-name").await.unwrap();
    assert_eq!(visible(&store).await, ["new-name"]);
}

/// Two trusted copies already stored: every run picks the same keeper.
pub(crate) async fn keeper_is_stable(store: Arc<dyn Store>) {
    let mut first = atom("notes", "z-first", BODY);
    first.indexed_at = Utc::now() - Duration::days(3);
    let mut second = atom("notes", "a-second", BODY);
    second.indexed_at = Utc::now() - Duration::days(2);
    store
        .upsert_batch(&[second.clone(), first.clone()])
        .await
        .unwrap();
    let hash = crate::hashutil::sha256_hex(BODY);
    let holders = store.trusted_by_content_hash(&hash).await.unwrap();
    assert_eq!(holders[0].0, "z-first");
    assert_eq!(holders.len(), 2);

    for _ in 0..2 {
        for copy in [&second, &first] {
            index(&store, "notes", false, std::slice::from_ref(copy)).await;
        }
        assert_eq!(get(&store, "z-first").await.trust_lane, TrustLane::Trusted);
        assert_eq!(
            get(&store, "a-second").await.quarantine_reason.as_deref(),
            Some("exact_duplicate:z-first")
        );
    }

    // A full index sees both at once and keeps the same one.
    for _ in 0..2 {
        index(&store, "notes", true, &[second.clone(), first.clone()]).await;
        assert_eq!(visible(&store).await, ["z-first"]);
    }
}

/// An older row rewritten to another row's text does not take its place.
pub(crate) async fn rewritten_row_does_not_keep_its_age(store: Arc<dyn Store>) {
    let mut edited = atom("notes", "z-edited", "unrelated text that was here before");
    edited.indexed_at = Utc::now() - Duration::days(3);
    let mut holder = atom("notes", "b-holder", BODY);
    holder.indexed_at = Utc::now() - Duration::days(2);
    store
        .upsert_batch(&[edited.clone(), holder.clone()])
        .await
        .unwrap();

    edited.content = BODY.into();
    index(&store, "notes", true, &[edited, holder]).await;
    assert_eq!(visible(&store).await, ["b-holder"]);
}

/// A row superseded earlier sorts first by id; a full index must still leave
/// the live copy visible.
pub(crate) async fn stored_superseded_row_does_not_take_the_hash(
    store: Arc<dyn Store>,
    listing: Listing,
) {
    let mut old = atom("notes", "a-old", BODY);
    old.indexed_at = Utc::now() - Duration::days(3);
    let mut live = atom("notes", "b-copy", BODY);
    live.indexed_at = Utc::now() - Duration::days(2);
    store
        .upsert_batch(&[old.clone(), live.clone()])
        .await
        .unwrap();
    store
        .mark_superseded(&["a-old".to_string()], "elsewhere", Utc::now())
        .await
        .unwrap();

    for _ in 0..2 {
        index_listed(&store, "notes", true, listing, &[old.clone(), live.clone()]).await;
        assert_eq!(visible(&store).await, ["b-copy"]);
    }
}

/// Superseded and pending rows are left out of the duplicate views.
pub(crate) async fn duplicate_views_skip_pending_and_superseded(store: Arc<dyn Store>) {
    let mut copies = Vec::new();
    for (age, id) in [(3, "leaving"), (2, "replaced"), (1, "live")] {
        let mut a = atom("notes", id, BODY);
        a.indexed_at = Utc::now() - Duration::hours(age);
        copies.push(a);
    }
    store.upsert_batch(&copies).await.unwrap();
    store
        .mark_superseded(&["replaced".to_string()], "elsewhere", Utc::now())
        .await
        .unwrap();
    let ids = ["leaving".to_string(), "unknown".to_string()];
    assert_eq!(
        store.mark_pending_removal(&ids, Utc::now()).await.unwrap(),
        1
    );
    assert_eq!(
        store.mark_pending_removal(&ids, Utc::now()).await.unwrap(),
        1
    );
    assert_eq!(store.pending_removal_ids().await.unwrap().len(), 1);

    assert!(store.duplicate_content_groups().await.unwrap().is_empty());
    let candidates: Vec<String> = store
        .list_near_dupe_candidates(10)
        .await
        .unwrap()
        .into_iter()
        .map(|a| a.id)
        .collect();
    assert_eq!(candidates, ["live"]);

    let embedder: Arc<dyn Embedder> = Arc::new(NullEmbedder::new(4));
    let ran = super::near_dupe::run_near_dupe_pass(store.as_ref(), &embedder, None)
        .await
        .unwrap();
    assert_eq!(ran, (0, 0));
    for copy in &copies {
        assert!(store.get(&copy.id).await.unwrap().is_some());
    }
}

/// Within one batch, only a copy that ends up trusted and current claims the hash.
pub(crate) async fn batch_keeper_is_a_visible_copy(store: Arc<dyn Store>) {
    let mut untagged = atom("notes", "a-untagged", BODY);
    untagged.tags.clear();
    let mut replaced = atom("notes", "b-replaced", BODY);
    replaced.source_id = "replaced.md".into();
    let live = atom("notes", "c-live", BODY);
    let mut newer = atom("notes", "d-newer", "A newer page, long enough to be trusted: it replaces the older runbook with a rewritten set of steps.");
    newer
        .metadata
        .insert("fm_supersedes".into(), "replaced.md".into());
    let batch = [untagged, replaced, live, newer];
    for _ in 0..2 {
        index(&store, "notes", true, &batch).await;
        assert!(get(&store, "b-replaced").await.superseded_at.is_some());
        assert_eq!(get(&store, "c-live").await.trust_lane, TrustLane::Trusted);
        assert_eq!(visible(&store).await, ["c-live"]);
    }
}

mod sqlite {
    use super::*;
    use crate::store::SqliteVecStore;

    fn store() -> (tempfile::TempDir, Arc<dyn Store>) {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteVecStore::open(dir.path().join("store.db"), 4).unwrap();
        (dir, Arc::new(store))
    }

    #[tokio::test]
    async fn either_twin_survives_the_other() {
        for leaving in ["a-twin", "b-twin"] {
            for full in [false, true] {
                let (_dir, store) = store();
                either_twin_survives(store, leaving, full).await;
            }
        }
    }

    #[tokio::test]
    async fn stored_superseded_row_does_not_take_the_hash() {
        for listing in [Listing::Complete, Listing::Partial] {
            let (_dir, store) = store();
            super::stored_superseded_row_does_not_take_the_hash(store, listing).await;
        }
    }

    macro_rules! scenario {
        ($name:ident) => {
            #[tokio::test]
            async fn $name() {
                let (_dir, store) = store();
                super::$name(store).await;
            }
        };
    }

    scenario!(rename_leaves_one_copy);
    scenario!(pending_keeper_releases_its_copies);
    scenario!(keeper_is_stable);
    scenario!(rewritten_row_does_not_keep_its_age);
    scenario!(duplicate_views_skip_pending_and_superseded);
    scenario!(batch_keeper_is_a_visible_copy);
}
