//! Postgres + pgvector `Store` for shared (`team` / `company`) hub atoms (HUB-2).
//!
//! Solo [`super::open_store`] stays SQLite. Personal atoms are refused (AE4).

use super::{
    demotions, last_per_id, reconcile_kept_key, reconcile_status_key, replacement_is_noop,
    replacement_set, restorations, restored_lane, upsert_keeps_vector, ArchivedAtom,
    ChunkNeighborDirection, ChunkNeighborRequest, DueRemoval, GateStanding, IngestionJob, LaneRow,
    Replacement, SearchFilter, SourceRow, Store, DEFAULT_PROJECT, DUPLICATE_QUARANTINED,
    GATE_STANDING_COLUMNS, IN_CHUNK, MIN_EMBEDDING_NORM, PURGE_MIN_AGE_HOURS, PURGE_MIN_SCANS,
    RESTORED_KEY, TRUSTED_HOLDER,
};
use crate::error::{KurultaiError, Result};
use crate::hashutil::sha256_hex;
use crate::hub::HubActivityStore;
use crate::memory::{classify_atom, GraphNode, MemoryTier, TierPolicy};
use crate::types::{
    normalize_soft_labels, CorpusTier, KnowledgeAtom, OntologyEntity, OntologyLink,
    OntologyProposal, TrustLane, VisibilityScope,
};
use chrono::{DateTime, Utc};
use pgvector::Vector;
use sqlx::postgres::{PgConnection, PgPool, PgPoolOptions, PgRow};
use sqlx::{Connection, Row, Transaction};
use std::collections::{HashMap, HashSet};

/// Supersede marks on `$1` whose maker is gone.
const DANGLING_MARKS: &str = "UPDATE knowledge_atoms SET superseded_at = NULL, superseded_by = NULL
     WHERE id = ANY($1) AND superseded_by IS NOT NULL
       AND superseded_by NOT IN (SELECT id FROM knowledge_atoms)";

/// Held to the end of a transaction: shared by writers of supersede marks,
/// exclusive for marking and purging pending rows.
const PENDING_LOCK: &str = "SELECT pg_advisory_xact_lock(hashtext('atom_pending_removal'))";
const PENDING_LOCK_SHARED: &str =
    "SELECT pg_advisory_xact_lock_shared(hashtext('atom_pending_removal'))";

const ATOM_SELECT: &str = "id, source, source_id, title, summary, content, question, resolution, \
     tags_json, source_updated_at, indexed_at, metadata_json, trust_lane, quarantine_reason, \
     last_accessed_at, visibility, team_id, content_hash, soft_labels_json, \
     corpus_tier, visibility_labels_json, superseded_at, superseded_by, provenance_json";

/// `metadata_json` as jsonb, or NULL for a row holding a NUL escape (an odd run
/// of backslashes before `u0000`), which jsonb rejects. Every SQL read of the
/// column goes through this. `idx_hub_atoms_chunk` is built on it, so the text
/// must keep matching the index.
const METADATA_JSONB: &str =
    r"(CASE WHEN metadata_json !~ '(^|[^\\])(\\\\)*\\u0000' THEN CAST(metadata_json AS jsonb) END)";

/// Project-scope predicate. An unreadable row has no project, so it matches no
/// filter, the default project included.
fn project_sql(bind_idx: usize) -> String {
    format!(
        "{METADATA_JSONB} IS NOT NULL \
         AND COALESCE({METADATA_JSONB}->>'project_id', '{DEFAULT_PROJECT}') = ${bind_idx}"
    )
}

/// Longest a read-path `touch_access` waits for a connection or a lock.
const TOUCH_WAIT: std::time::Duration = std::time::Duration::from_millis(250);

pub struct PostgresStore {
    pool: PgPool,
    embed_dim: usize,
}

impl PostgresStore {
    pub async fn connect(database_url: &str, embed_dim: usize) -> Result<Self> {
        if embed_dim == 0 {
            return Err(KurultaiError::Store(
                "postgres store embed_dim must be > 0".into(),
            ));
        }
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect(database_url)
            .await
            .map_err(|e| KurultaiError::Store(format!("postgres connect: {e}")))?;
        let store = Self { pool, embed_dim };
        store.migrate().await?;
        Ok(store)
    }

    async fn migrate(&self) -> Result<()> {
        // Concurrent `CREATE … IF NOT EXISTS` still races on catalog unique indexes.
        // Serialize the whole migration on one connection.
        let mut conn = self
            .pool
            .acquire()
            .await
            .map_err(|e| KurultaiError::Store(format!("acquire for migrate: {e}")))?;
        lock_schema_setup(&mut conn).await?;
        let result = self.migrate_locked(&mut conn).await;
        unlock_schema_setup(&mut conn).await;
        result
    }

    async fn migrate_locked(&self, conn: &mut sqlx::postgres::PgConnection) -> Result<()> {
        ensure_ddl(
            conn,
            Schema::Table("settings_overrides"),
            "CREATE TABLE IF NOT EXISTS settings_overrides (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                updated_by TEXT NOT NULL
            )",
            "create settings_overrides",
        )
        .await?;

        ensure_ddl(
            conn,
            Schema::Table("store_meta"),
            "CREATE TABLE IF NOT EXISTS store_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            )",
            "create store_meta",
        )
        .await?;

        ensure_ddl(
            conn,
            Schema::Extension("vector"),
            "CREATE EXTENSION IF NOT EXISTS vector",
            "create extension vector",
        )
        .await?;

        ensure_ddl(
            conn,
            Schema::Table("knowledge_atoms"),
            r#"
            CREATE TABLE IF NOT EXISTS knowledge_atoms (
                id TEXT PRIMARY KEY,
                source TEXT NOT NULL,
                source_id TEXT NOT NULL,
                title TEXT NOT NULL,
                summary TEXT NOT NULL DEFAULT '',
                content TEXT NOT NULL,
                question TEXT,
                resolution TEXT,
                tags_json TEXT NOT NULL DEFAULT '[]',
                source_updated_at TEXT NOT NULL,
                indexed_at TEXT NOT NULL,
                metadata_json TEXT NOT NULL DEFAULT '{}',
                content_hash TEXT NOT NULL DEFAULT '',
                trust_lane TEXT NOT NULL DEFAULT 'trusted',
                quarantine_reason TEXT,
                last_accessed_at TEXT NOT NULL DEFAULT '',
                visibility TEXT NOT NULL CHECK (visibility IN ('team', 'company')),
                team_id TEXT,
                soft_labels_json TEXT NOT NULL DEFAULT '[]',
                corpus_tier TEXT NOT NULL DEFAULT 'public',
                visibility_labels_json TEXT NOT NULL DEFAULT '[]'
            )
            "#,
            "create knowledge_atoms",
        )
        .await?;

        ensure_ddl(
            conn,
            Schema::Index("knowledge_atoms", "idx_hub_atoms_source"),
            "CREATE INDEX IF NOT EXISTS idx_hub_atoms_source ON knowledge_atoms(source)",
            "idx source",
        )
        .await?;
        // Speed only: a row the index cannot parse must not stop the store opening.
        let chunk_index = format!(
            "CREATE INDEX IF NOT EXISTS idx_hub_atoms_chunk \
             ON knowledge_atoms(source, ({METADATA_JSONB}->>'rel_path'))"
        );
        let probe = Schema::Index("knowledge_atoms", "idx_hub_atoms_chunk");
        if let Err(err) = ensure_ddl(conn, probe, &chunk_index, "idx chunk").await {
            tracing::warn!(error = %err, "chunk index not created; search will be slow");
        }
        ensure_ddl(
            conn,
            Schema::Index("knowledge_atoms", "idx_hub_atoms_visibility"),
            "CREATE INDEX IF NOT EXISTS idx_hub_atoms_visibility ON knowledge_atoms(visibility)",
            "idx visibility",
        )
        .await?;
        ensure_ddl(
            conn, Schema::Index("knowledge_atoms", "idx_hub_atoms_hash_trusted"),
            "CREATE INDEX IF NOT EXISTS idx_hub_atoms_hash_trusted ON knowledge_atoms(content_hash) WHERE trust_lane = 'trusted'",
            "idx hash",
        )
        .await?;

        ensure_ddl(
            conn, Schema::Column("knowledge_atoms", "search_tsv"),
            r#"
            ALTER TABLE knowledge_atoms
            ADD COLUMN IF NOT EXISTS search_tsv tsvector
            GENERATED ALWAYS AS (
                to_tsvector('english', coalesce(title,'') || ' ' || coalesce(summary,'') || ' ' || coalesce(content,''))
            ) STORED
            "#,
            "search_tsv column",
        )
        .await?;
        ensure_ddl(
            conn, Schema::Index("knowledge_atoms", "idx_hub_atoms_fts"),
            "CREATE INDEX IF NOT EXISTS idx_hub_atoms_fts ON knowledge_atoms USING GIN (search_tsv)",
            "fts gin",
        )
        .await?;

        ensure_ddl(
            conn, Schema::Column("knowledge_atoms", "corpus_tier"),
            "ALTER TABLE knowledge_atoms ADD COLUMN IF NOT EXISTS corpus_tier TEXT NOT NULL DEFAULT 'public'",
            "corpus_tier column",
        )
        .await?;
        ensure_ddl(
            conn, Schema::Column("knowledge_atoms", "visibility_labels_json"),
            "ALTER TABLE knowledge_atoms ADD COLUMN IF NOT EXISTS visibility_labels_json TEXT NOT NULL DEFAULT '[]'",
            "visibility_labels_json column",
        )
        .await?;
        ensure_ddl(
            conn,
            Schema::Column("knowledge_atoms", "superseded_at"),
            "ALTER TABLE knowledge_atoms ADD COLUMN IF NOT EXISTS superseded_at TEXT",
            "superseded_at column",
        )
        .await?;
        ensure_ddl(
            conn,
            Schema::Column("knowledge_atoms", "superseded_by"),
            "ALTER TABLE knowledge_atoms ADD COLUMN IF NOT EXISTS superseded_by TEXT",
            "superseded_by column",
        )
        .await?;
        ensure_ddl(
            conn,
            Schema::Index("knowledge_atoms", "idx_hub_atoms_superseded"),
            "CREATE INDEX IF NOT EXISTS idx_hub_atoms_superseded ON knowledge_atoms(superseded_at)",
            "idx superseded",
        )
        .await?;
        ensure_ddl(
            conn, Schema::Column("knowledge_atoms", "provenance_json"),
            "ALTER TABLE knowledge_atoms ADD COLUMN IF NOT EXISTS provenance_json TEXT NOT NULL DEFAULT '{}'",
            "provenance_json column",
        )
        .await?;
        backfill_legacy_provenance_postgres(&mut *conn).await?;

        let vec_sql = format!(
            r#"
            CREATE TABLE IF NOT EXISTS atoms_vec (
                atom_id TEXT PRIMARY KEY REFERENCES knowledge_atoms(id) ON DELETE CASCADE,
                embedding vector({embed_dim}) NOT NULL
            )
            "#,
            embed_dim = self.embed_dim
        );
        ensure_ddl(
            conn,
            Schema::Table("atoms_vec"),
            &vec_sql,
            "create atoms_vec",
        )
        .await?;
        // What each vector was made from, and by which embedder.
        for column in ["embed_input_hash", "embed_model"] {
            let ddl = format!("ALTER TABLE atoms_vec ADD COLUMN IF NOT EXISTS {column} TEXT");
            let probe = Schema::Column("atoms_vec", column);
            ensure_ddl(conn, probe, &ddl, "atoms_vec provenance").await?;
        }

        let (vec_type,): (String,) = sqlx::query_as(
            "SELECT format_type(atttypid, atttypmod)
             FROM pg_attribute
             WHERE attrelid = 'atoms_vec'::regclass AND attname = 'embedding'",
        )
        .fetch_one(&mut *conn)
        .await
        .map_err(|e| KurultaiError::Store(format!("atoms_vec typmod: {e}")))?;
        let expected = format!("vector({})", self.embed_dim);
        if vec_type != expected {
            return Err(KurultaiError::Store(format!(
                "atoms_vec embedding is {vec_type}, expected {expected} (recreate the hub database)"
            )));
        }

        ensure_ddl(
            conn,
            Schema::Table("quality_audit"),
            r#"
            CREATE TABLE IF NOT EXISTS quality_audit (
                id BIGSERIAL PRIMARY KEY,
                ts TEXT NOT NULL DEFAULT (NOW() AT TIME ZONE 'utc'),
                action TEXT NOT NULL,
                atom_id TEXT NOT NULL,
                actor TEXT NOT NULL,
                detail_json TEXT NOT NULL DEFAULT '{}'
            )
            "#,
            "quality_audit",
        )
        .await?;

        ensure_ddl(
            conn,
            Schema::Table("atom_pending_removal"),
            "CREATE TABLE IF NOT EXISTS atom_pending_removal (
                atom_id TEXT PRIMARY KEY REFERENCES knowledge_atoms(id) ON DELETE CASCADE,
                first_missing_at TEXT NOT NULL,
                scans BIGINT NOT NULL DEFAULT 1
            )",
            "atom_pending_removal",
        )
        .await?;
        ensure_ddl(
            conn,
            Schema::Column("atom_pending_removal", "last_scan_at"),
            "ALTER TABLE atom_pending_removal ADD COLUMN IF NOT EXISTS last_scan_at TEXT",
            "pending last_scan_at",
        )
        .await?;
        ensure_ddl(
            conn,
            Schema::Table("atom_archive"),
            "CREATE TABLE IF NOT EXISTS atom_archive (
                atom_id TEXT PRIMARY KEY,
                source TEXT NOT NULL,
                archived_at TEXT NOT NULL,
                row_json JSONB NOT NULL,
                vector_json JSONB
            )",
            "atom_archive",
        )
        .await?;

        ensure_ddl(
            conn,
            Schema::Table("merge_candidates"),
            r#"
            CREATE TABLE IF NOT EXISTS merge_candidates (
                id BIGSERIAL PRIMARY KEY,
                atom_a TEXT NOT NULL,
                atom_b TEXT NOT NULL,
                reason TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'pending',
                created_at TEXT NOT NULL DEFAULT (NOW() AT TIME ZONE 'utc'),
                UNIQUE(atom_a, atom_b)
            )
            "#,
            "merge_candidates",
        )
        .await?;

        ensure_ddl(
            conn,
            Schema::Table("ingestion_jobs"),
            r#"
            CREATE TABLE IF NOT EXISTS ingestion_jobs (
                id BIGSERIAL PRIMARY KEY,
                batch_id TEXT NOT NULL,
                source TEXT NOT NULL,
                file_path TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'pending',
                atoms_count BIGINT,
                error_message TEXT,
                created_at TEXT NOT NULL DEFAULT (NOW() AT TIME ZONE 'utc'),
                completed_at TEXT
            )
            "#,
            "ingestion_jobs",
        )
        .await?;

        crate::hub::HubKeyStore::migrate_conn(conn).await?;
        HubActivityStore::migrate_conn(conn).await?;

        Ok(())
    }

    fn hub_visibility_sql(
        filter: &SearchFilter,
        start_bind: usize,
    ) -> (String, Vec<String>, usize) {
        let mut sql = String::new();
        let mut binds = Vec::new();
        let mut idx = start_bind;
        if let Some(team) = filter.hub_team_scope() {
            sql.push_str(&format!(
                " AND (visibility = 'company' OR (visibility = 'team' AND team_id = ${idx}))"
            ));
            binds.push(team.to_string());
            idx += 1;
        }
        (sql, binds, idx)
    }

    fn reject_personal(atom: &KnowledgeAtom) -> Result<()> {
        if atom.visibility == VisibilityScope::Personal {
            return Err(KurultaiError::Store(format!(
                "personal atom {} cannot be written to hub postgres (AE4)",
                atom.id
            )));
        }
        Ok(())
    }

    fn embedding_norm(v: &[f32]) -> f32 {
        v.iter().map(|x| x * x).sum::<f32>().sqrt()
    }

    fn atom_from_row(row: &PgRow) -> Result<KnowledgeAtom> {
        let tags_json: String = row
            .try_get("tags_json")
            .map_err(|e| KurultaiError::Store(format!("tags_json: {e}")))?;
        let metadata_json: String = row
            .try_get("metadata_json")
            .map_err(|e| KurultaiError::Store(format!("metadata_json: {e}")))?;
        let soft_json: String = row
            .try_get("soft_labels_json")
            .unwrap_or_else(|_| "[]".into());
        let source_updated_at: String = row
            .try_get("source_updated_at")
            .map_err(|e| KurultaiError::Store(format!("source_updated_at: {e}")))?;
        let indexed_at: String = row
            .try_get("indexed_at")
            .map_err(|e| KurultaiError::Store(format!("indexed_at: {e}")))?;
        let last_accessed_raw: String = row.try_get("last_accessed_at").unwrap_or_default();
        let trust_lane: String = row
            .try_get("trust_lane")
            .map_err(|e| KurultaiError::Store(format!("trust_lane: {e}")))?;
        let visibility_raw: String = row.try_get("visibility").unwrap_or_else(|_| "team".into());
        let corpus_tier_raw: String = row
            .try_get("corpus_tier")
            .unwrap_or_else(|_| "public".into());
        let visibility_labels_json: String = row
            .try_get("visibility_labels_json")
            .unwrap_or_else(|_| "[]".into());
        let indexed = parse_dt(&indexed_at);
        let last_accessed_at = if last_accessed_raw.is_empty() {
            indexed
        } else {
            parse_dt(&last_accessed_raw)
        };
        Ok(KnowledgeAtom {
            embed_model: None,
            id: row
                .try_get("id")
                .map_err(|e| KurultaiError::Store(format!("id: {e}")))?,
            source: row
                .try_get("source")
                .map_err(|e| KurultaiError::Store(format!("source: {e}")))?,
            source_id: row
                .try_get("source_id")
                .map_err(|e| KurultaiError::Store(format!("source_id: {e}")))?,
            title: row
                .try_get("title")
                .map_err(|e| KurultaiError::Store(format!("title: {e}")))?,
            summary: row
                .try_get("summary")
                .map_err(|e| KurultaiError::Store(format!("summary: {e}")))?,
            content: row
                .try_get("content")
                .map_err(|e| KurultaiError::Store(format!("content: {e}")))?,
            question: row.try_get("question").ok(),
            resolution: row.try_get("resolution").ok(),
            tags: serde_json::from_str(&tags_json).unwrap_or_default(),
            source_updated_at: parse_dt(&source_updated_at),
            indexed_at: indexed,
            last_accessed_at,
            embedding: None,
            metadata: serde_json::from_str(&metadata_json).unwrap_or_default(),
            trust_lane: TrustLane::parse(&trust_lane),
            quarantine_reason: row.try_get("quarantine_reason").ok(),
            soft_labels: serde_json::from_str(&soft_json).unwrap_or_default(),
            corpus_tier: CorpusTier::parse(&corpus_tier_raw),
            visibility_labels: serde_json::from_str(&visibility_labels_json).unwrap_or_default(),
            visibility: VisibilityScope::parse(&visibility_raw),
            superseded_at: row
                .try_get::<Option<String>, _>("superseded_at")
                .unwrap_or(None)
                .as_deref()
                .map(parse_dt),
            superseded_by: row.try_get("superseded_by").unwrap_or(None),
            provenance: row
                .try_get::<String, _>("provenance_json")
                .ok()
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default(),
        })
    }

    async fn upsert_in_tx(
        tx: &mut Transaction<'_, sqlx::Postgres>,
        atom: &KnowledgeAtom,
        embed_dim: usize,
        // Leave the row alone if it was indexed at or after this time.
        only_before: Option<DateTime<Utc>>,
    ) -> Result<()> {
        Self::reject_personal(atom)?;
        let tags_json = serde_json::to_string(&atom.tags)
            .map_err(|e| KurultaiError::Store(format!("tags serialize: {e}")))?;
        let metadata_json = serde_json::to_string(&atom.metadata)
            .map_err(|e| KurultaiError::Store(format!("metadata serialize: {e}")))?;
        let soft_json = serde_json::to_string(&normalize_soft_labels(&atom.soft_labels))
            .map_err(|e| KurultaiError::Store(format!("soft_labels serialize: {e}")))?;
        let visibility_labels_json = serde_json::to_string(&atom.visibility_labels)
            .map_err(|e| KurultaiError::Store(format!("visibility_labels serialize: {e}")))?;
        let provenance_json = serde_json::to_string(&atom.provenance)
            .map_err(|e| KurultaiError::Store(format!("provenance serialize: {e}")))?;
        let corpus_tier = atom.corpus_tier.as_str();
        let content_hash = sha256_hex(&atom.content);
        let last_accessed = if atom.last_accessed_at.timestamp() == 0 {
            atom.indexed_at
        } else {
            atom.last_accessed_at
        };
        let team_id = atom.metadata.get("team_id").cloned();
        if atom.visibility == VisibilityScope::Team && team_id.is_none() {
            return Err(KurultaiError::Store(format!(
                "team-scoped atom {} missing team_id metadata",
                atom.id
            )));
        }
        let prior: Option<(String, String)> =
            sqlx::query_as("SELECT content_hash, title FROM knowledge_atoms WHERE id = $1")
                .bind(&atom.id)
                .fetch_optional(&mut **tx)
                .await
                .map_err(|e| KurultaiError::Store(format!("prior hash lookup: {e}")))?;
        let input_hash = sha256_hex(&crate::embed::embed_input(atom));

        let written = sqlx::query(
            r#"
            INSERT INTO knowledge_atoms (
                id, source, source_id, title, summary, content,
                question, resolution, tags_json,
                source_updated_at, indexed_at, metadata_json, content_hash,
                trust_lane, quarantine_reason, last_accessed_at, visibility,
                team_id, soft_labels_json, corpus_tier, visibility_labels_json,
                superseded_at, superseded_by, provenance_json
            ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,$24)
            ON CONFLICT (id) DO UPDATE SET
                source = excluded.source,
                source_id = excluded.source_id,
                title = excluded.title,
                summary = excluded.summary,
                content = excluded.content,
                question = excluded.question,
                resolution = excluded.resolution,
                tags_json = excluded.tags_json,
                source_updated_at = excluded.source_updated_at,
                indexed_at = CASE
                    WHEN knowledge_atoms.content_hash = excluded.content_hash
                    THEN knowledge_atoms.indexed_at
                    ELSE excluded.indexed_at
                END,
                metadata_json = excluded.metadata_json,
                content_hash = excluded.content_hash,
                trust_lane = excluded.trust_lane,
                quarantine_reason = excluded.quarantine_reason,
                visibility = excluded.visibility,
                team_id = excluded.team_id,
                soft_labels_json = CASE
                    WHEN excluded.soft_labels_json = '[]' THEN knowledge_atoms.soft_labels_json
                    ELSE excluded.soft_labels_json
                END,
                corpus_tier = excluded.corpus_tier,
                visibility_labels_json = excluded.visibility_labels_json,
                superseded_at = CASE
                    WHEN knowledge_atoms.content_hash = excluded.content_hash
                    THEN knowledge_atoms.superseded_at
                    ELSE excluded.superseded_at
                END,
                superseded_by = CASE
                    WHEN knowledge_atoms.content_hash = excluded.content_hash
                    THEN knowledge_atoms.superseded_by
                    ELSE excluded.superseded_by
                END,
                provenance_json = CASE
                    WHEN knowledge_atoms.content_hash = excluded.content_hash
                    THEN knowledge_atoms.provenance_json
                    ELSE excluded.provenance_json
                END
            WHERE $25::timestamptz IS NULL
               OR knowledge_atoms.indexed_at::timestamptz < $25::timestamptz
            "#,
        )
        .bind(&atom.id)
        .bind(&atom.source)
        .bind(&atom.source_id)
        .bind(&atom.title)
        .bind(&atom.summary)
        .bind(&atom.content)
        .bind(&atom.question)
        .bind(&atom.resolution)
        .bind(&tags_json)
        .bind(atom.source_updated_at.to_rfc3339())
        .bind(atom.indexed_at.to_rfc3339())
        .bind(&metadata_json)
        .bind(&content_hash)
        .bind(atom.trust_lane.as_str())
        .bind(&atom.quarantine_reason)
        .bind(last_accessed.to_rfc3339())
        .bind(atom.visibility.as_str())
        .bind(&team_id)
        .bind(&soft_json)
        .bind(corpus_tier)
        .bind(&visibility_labels_json)
        .bind(atom.superseded_at.map(|t| t.to_rfc3339()))
        .bind(&atom.superseded_by)
        .bind(&provenance_json)
        .bind(only_before.map(|t| t.to_rfc3339()))
        .execute(&mut **tx)
        .await
        .map_err(|e| KurultaiError::Store(format!("upsert atom: {e}")))?;
        if written.rows_affected() == 0 {
            return Ok(());
        }

        // Vector: write when a new embedding is provided; preserve existing when
        // content_hash is unchanged and caller skipped re-embed (hash-skip).
        // Quarantine always clears vec (same KTD7 as SQLite).
        if atom.trust_lane == TrustLane::Quarantine {
            sqlx::query("DELETE FROM atoms_vec WHERE atom_id = $1")
                .bind(&atom.id)
                .execute(&mut **tx)
                .await
                .map_err(|e| KurultaiError::Store(format!("clear vec: {e}")))?;
        } else {
            match atom.embedding.as_ref() {
                Some(emb) => {
                    sqlx::query("DELETE FROM atoms_vec WHERE atom_id = $1")
                        .bind(&atom.id)
                        .execute(&mut **tx)
                        .await
                        .map_err(|e| KurultaiError::Store(format!("clear vec: {e}")))?;
                    if emb.len() != embed_dim {
                        return Err(KurultaiError::Store(format!(
                            "embedding dim {} != store embed_dim {embed_dim}",
                            emb.len()
                        )));
                    }
                    if Self::embedding_norm(emb) >= MIN_EMBEDDING_NORM {
                        let vec = Vector::from(emb.clone());
                        sqlx::query(
                            "INSERT INTO atoms_vec (atom_id, embedding, embed_input_hash, embed_model)
                             VALUES ($1, $2, $3, $4)",
                        )
                            .bind(&atom.id)
                            .bind(vec)
                            .bind(&input_hash)
                            .bind(&atom.embed_model)
                            .execute(&mut **tx)
                            .await
                            .map_err(|e| KurultaiError::Store(format!("insert vec: {e}")))?;
                    }
                }
                None => {
                    // Drop a vector made from other input. One with no record
                    // goes only if the title or content changed.
                    let unchanged = prior.as_ref().is_some_and(|(content, title)| {
                        *content == content_hash && *title == atom.title
                    });
                    sqlx::query(
                        "DELETE FROM atoms_vec WHERE atom_id = $1
                         AND (embed_input_hash <> $2 OR (embed_input_hash IS NULL AND NOT $3))",
                    )
                    .bind(&atom.id)
                    .bind(&input_hash)
                    .bind(unchanged)
                    .execute(&mut **tx)
                    .await
                    .map_err(|e| KurultaiError::Store(format!("clear vec: {e}")))?;
                }
            }
        }
        Ok(())
    }

    /// The rows of `ids`, locked in id order until the transaction ends so no
    /// other write can change one between this read and the update. Ids never
    /// change, so inserts that reference a row are not blocked.
    async fn locked_lane_rows(
        tx: &mut Transaction<'_, sqlx::Postgres>,
        ids: &[String],
    ) -> std::result::Result<Vec<LaneRow>, sqlx::Error> {
        // One statement, so the lock order is the database's own.
        let rows: Vec<(String, String, Option<String>, String, bool)> = sqlx::query_as(
            "SELECT id, trust_lane, quarantine_reason, content,
                    superseded_at IS NULL AND NOT EXISTS
                        (SELECT 1 FROM atom_pending_removal p WHERE p.atom_id = knowledge_atoms.id)
             FROM knowledge_atoms WHERE id = ANY($1) ORDER BY id FOR NO KEY UPDATE",
        )
        .bind(ids)
        .fetch_all(&mut **tx)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(id, lane, reason, content, holds_when_trusted)| LaneRow {
                id,
                lane: TrustLane::parse(&lane),
                reason,
                content_hash: sha256_hex(&content),
                holds_when_trusted,
            })
            .collect())
    }

    /// Trusted holders of the content of `rows`, oldest first per hash.
    async fn holders(
        tx: &mut Transaction<'_, sqlx::Postgres>,
        rows: &[LaneRow],
    ) -> std::result::Result<HashMap<String, Vec<String>>, sqlx::Error> {
        let mut hashes: Vec<&str> = rows.iter().map(|r| r.content_hash.as_str()).collect();
        hashes.sort_unstable();
        hashes.dedup();
        let sql = format!(
            "SELECT content_hash, id FROM knowledge_atoms
             WHERE content_hash = ANY($1) AND {TRUSTED_HOLDER}
             ORDER BY indexed_at COLLATE \"C\", id COLLATE \"C\""
        );
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        for chunk in hashes.chunks(IN_CHUNK) {
            let found: Vec<(String, String)> = sqlx::query_as(&sql)
                .bind(chunk)
                .fetch_all(&mut **tx)
                .await?;
            for (hash, id) in found {
                out.entry(hash).or_default().push(id);
            }
        }
        Ok(out)
    }

    async fn try_demote_duplicates(
        &self,
        absent: &HashSet<String>,
    ) -> std::result::Result<(), sqlx::Error> {
        let ids: Vec<String> = absent.iter().cloned().collect();
        let mut tx = self.pool.begin().await?;
        // Before any row lock, the order every mark writer takes.
        sqlx::query(PENDING_LOCK_SHARED).execute(&mut *tx).await?;
        let rows = Self::locked_lane_rows(&mut tx, &ids).await?;
        let holders = Self::holders(&mut tx, &rows).await?;
        let (ids, reasons): (Vec<String>, Vec<String>) =
            demotions(&rows, &holders, absent).into_iter().unzip();
        if ids.is_empty() {
            return Ok(());
        }
        sqlx::query(
            "UPDATE knowledge_atoms a SET trust_lane = $1, quarantine_reason = d.reason
             FROM UNNEST($2::text[], $3::text[]) AS d(id, reason) WHERE a.id = d.id",
        )
        .bind(TrustLane::Quarantine.as_str())
        .bind(&ids)
        .bind(&reasons)
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }

    async fn try_restore_demoted(&self, ids: &[String]) -> std::result::Result<(), sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        // Before any row lock, the order every mark writer takes.
        sqlx::query(PENDING_LOCK_SHARED).execute(&mut *tx).await?;
        // Lock only rows that may change: `ids` is every file seen again.
        let candidates: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM knowledge_atoms
             WHERE id = ANY($1) AND quarantine_reason LIKE 'pending\\_duplicate:%'",
        )
        .bind(ids)
        .fetch_all(&mut *tx)
        .await?;
        if candidates.is_empty() {
            return Ok(());
        }
        let mut rows = Self::locked_lane_rows(&mut tx, &candidates).await?;
        // Checked again under the lock.
        rows.retain(|r| {
            r.reason
                .as_deref()
                .is_some_and(|r| r.starts_with("pending_duplicate:"))
        });
        let holders = Self::holders(&mut tx, &rows).await?;
        let restored = restorations(ids, &rows, &holders);
        if restored.is_empty() {
            return Ok(());
        }
        sqlx::query(
            "UPDATE knowledge_atoms SET trust_lane = $1, quarantine_reason = NULL
             WHERE id = ANY($2)",
        )
        .bind(TrustLane::Trusted.as_str())
        .bind(&restored)
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }

    async fn load_by_id(&self, id: &str) -> Result<Option<KnowledgeAtom>> {
        let sql = format!("SELECT {ATOM_SELECT} FROM knowledge_atoms WHERE id = $1");
        let row = sqlx::query(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("get: {e}")))?;
        row.map(|r| Self::atom_from_row(&r)).transpose()
    }
}

async fn backfill_legacy_provenance_postgres(
    conn: &mut sqlx::postgres::PgConnection,
) -> Result<()> {
    let rows: Vec<(String, String, String, String, String)> = sqlx::query_as(
        "SELECT id, source, source_id, metadata_json, provenance_json FROM knowledge_atoms",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| KurultaiError::Store(format!("legacy provenance select: {e}")))?;

    for (id, source, source_id, metadata_json, raw_prov) in rows {
        if !crate::provenance::needs_legacy_provenance_enrichment(&raw_prov) {
            continue;
        }
        let metadata: std::collections::HashMap<String, String> =
            serde_json::from_str(&metadata_json).unwrap_or_default();
        let prov = crate::provenance::legacy_provenance_from_parts(&source, &source_id, &metadata);
        let json = serde_json::to_string(&prov)
            .map_err(|e| KurultaiError::Store(format!("legacy provenance json: {e}")))?;
        sqlx::query("UPDATE knowledge_atoms SET provenance_json = $1 WHERE id = $2")
            .bind(&json)
            .bind(&id)
            .execute(&mut *conn)
            .await
            .map_err(|e| KurultaiError::Store(format!("legacy provenance update: {e}")))?;
    }
    Ok(())
}

fn parse_dt(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

/// Longest a schema statement waits for a table lock. A queued `ALTER TABLE`
/// blocks every later statement on the table, so setup gives up instead.
const DDL_LOCK_TIMEOUT: &str = "5s";

/// Advisory lock every schema setup on a hub database holds.
const SCHEMA_SETUP_LOCK: i64 = 87_231_401;

/// Tries for a schema statement that cannot get its table lock.
const DDL_ATTEMPTS: u32 = 3;

/// Serialise schema setup across processes, until [`unlock_schema_setup`].
pub(crate) async fn lock_schema_setup(conn: &mut PgConnection) -> Result<()> {
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(SCHEMA_SETUP_LOCK)
        .execute(conn)
        .await
        .map_err(|e| KurultaiError::Store(format!("advisory lock: {e}")))?;
    Ok(())
}

pub(crate) async fn unlock_schema_setup(conn: &mut PgConnection) {
    if let Err(err) = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(SCHEMA_SETUP_LOCK)
        .execute(conn)
        .await
    {
        tracing::warn!(error = %err, "schema setup lock not released");
    }
}

/// What a schema statement creates, as looked up in the catalog.
pub(crate) enum Schema<'a> {
    Extension(&'a str),
    /// In the current schema, where `CREATE TABLE` would put it.
    Table(&'a str),
    Column(&'a str, &'a str),
    /// Table, then index: an index lives in its table's schema.
    Index(&'a str, &'a str),
    /// Table, column, and the default as `pg_get_expr` prints it.
    Default(&'a str, &'a str, &'a str),
}

impl Schema<'_> {
    async fn exists(&self, conn: &mut PgConnection) -> std::result::Result<bool, sqlx::Error> {
        let (sql, args) = match *self {
            Self::Extension(name) => (
                "SELECT EXISTS (SELECT 1 FROM pg_extension WHERE extname = $1)",
                vec![name],
            ),
            Self::Table(table) => (
                "SELECT to_regclass(format('%I.%I', current_schema(), $1::text)) IS NOT NULL",
                vec![table],
            ),
            Self::Column(table, column) => (
                "SELECT EXISTS (SELECT 1 FROM pg_attribute
                 WHERE attrelid = to_regclass($1) AND attname = $2 AND NOT attisdropped)",
                vec![table, column],
            ),
            Self::Index(table, index) => (
                "SELECT EXISTS (SELECT 1 FROM pg_class t
                 JOIN pg_class i ON i.relnamespace = t.relnamespace
                 WHERE t.oid = to_regclass($1) AND i.relname = $2)",
                vec![table, index],
            ),
            Self::Default(table, column, default) => (
                "SELECT EXISTS (SELECT 1 FROM pg_attribute a
                 JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
                 WHERE a.attrelid = to_regclass($1) AND a.attname = $2
                   AND pg_get_expr(d.adbin, d.adrelid) = $3)",
                vec![table, column, default],
            ),
        };
        let mut query = sqlx::query_scalar(sql);
        for arg in args {
            query = query.bind(arg);
        }
        query.fetch_one(conn).await
    }
}

/// Run `sql` unless `object` is already there. `IF NOT EXISTS` is not enough:
/// Postgres locks the table before it looks.
pub(crate) async fn ensure_ddl(
    conn: &mut PgConnection,
    object: Schema<'_>,
    sql: &str,
    ctx: &str,
) -> Result<()> {
    let exists = object
        .exists(conn)
        .await
        .map_err(|e| KurultaiError::Store(format!("{ctx}: catalog lookup: {e}")))?;
    if exists {
        return Ok(());
    }
    run_ddl(conn, sql, ctx).await
}

/// Run one schema statement in its own transaction under [`DDL_LOCK_TIMEOUT`],
/// trying again after a pause when the table stays locked.
///
/// Inside a `sqlx` transaction, `begin` is a savepoint, so the caller's
/// transaction stays open. One opened with a raw `BEGIN` is invisible to `sqlx`
/// and would be committed here.
pub(crate) async fn run_ddl(conn: &mut PgConnection, sql: &str, ctx: &str) -> Result<()> {
    let mut attempt = 1;
    loop {
        let err = match try_ddl(conn, sql).await {
            Ok(()) => return Ok(()),
            Err(e) if is_benign_catalog_race(&e) => return Ok(()),
            Err(e) => e,
        };
        if !is_lock_timeout(&err) {
            return Err(KurultaiError::Store(format!("{ctx}: {err}")));
        }
        if attempt == DDL_ATTEMPTS {
            return Err(KurultaiError::Store(format!(
                "{ctx}: schema setup waited {DDL_LOCK_TIMEOUT} for a lock held by another \
                 transaction, {DDL_ATTEMPTS} times; retry once it ends ({err})"
            )));
        }
        // The pause lets statements queued behind this one through.
        let pause =
            std::time::Duration::from_millis(u64::from(attempt) * 500 + rand::random_range(0..500));
        tracing::warn!(
            ctx,
            attempt,
            ?pause,
            "schema setup blocked by a lock; retrying"
        );
        tokio::time::sleep(pause).await;
        attempt += 1;
    }
}

async fn try_ddl(conn: &mut PgConnection, sql: &str) -> std::result::Result<(), sqlx::Error> {
    let mut tx = conn.begin().await?;
    sqlx::query(&format!("SET LOCAL lock_timeout = '{DDL_LOCK_TIMEOUT}'"))
        .execute(&mut *tx)
        .await?;
    sqlx::query(sql).execute(&mut *tx).await?;
    tx.commit().await
}

fn is_lock_timeout(err: &sqlx::Error) -> bool {
    err.as_database_error()
        .is_some_and(|db| db.code().as_deref() == Some("55P03"))
}

pub(crate) fn is_benign_catalog_race(err: &sqlx::Error) -> bool {
    match err {
        sqlx::Error::Database(db) => {
            match db.code().as_deref() {
                // duplicate_column, duplicate_object, duplicate_table (also indexes).
                Some("42701" | "42710" | "42P07") => true,
                // unique_violation, on a system catalog only.
                Some("23505") => db.constraint().is_some_and(|c| c.starts_with("pg_")),
                _ => false,
            }
        }
        _ => {
            let msg = err.to_string();
            msg.contains("already exists")
                || msg.contains("pg_extension_name_index")
                || msg.contains("pg_type_typname_nsp_index")
                || msg.contains("pg_class_relname_nsp_index")
        }
    }
}

/// Times a batched transaction is run when Postgres picks it to end a deadlock.
const DEADLOCK_ATTEMPTS: u32 = 3;

async fn retry_deadlock<F, Fut>(mut run: F) -> std::result::Result<(), sqlx::Error>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = std::result::Result<(), sqlx::Error>>,
{
    let mut attempt = 1;
    loop {
        match run().await {
            Err(e)
                if attempt < DEADLOCK_ATTEMPTS
                    && e.as_database_error()
                        .is_some_and(|db| db.code().as_deref() == Some("40P01")) =>
            {
                tracing::warn!(attempt, "deadlock; running the transaction again");
                attempt += 1;
            }
            done => return done,
        }
    }
}

/// A stored vector, and the input hash and model that made it.
type StoredVector = (Vec<f32>, Option<String>, Option<String>);

async fn stored_vectors(
    tx: &mut Transaction<'_, sqlx::Postgres>,
    ids: &[&str],
) -> std::result::Result<HashMap<String, StoredVector>, sqlx::Error> {
    let rows: Vec<(String, Vector, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT atom_id, embedding, embed_input_hash, embed_model FROM atoms_vec
         WHERE atom_id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, v, input, model)| (id, (v.to_vec(), input, model)))
        .collect())
}

fn is_noop_over(atom: &KnowledgeAtom, old: &KnowledgeAtom, vector: Option<&StoredVector>) -> bool {
    let provenance = vector.map_or((None, None), |(_, input, model)| {
        (input.as_deref(), model.as_deref())
    });
    replacement_is_noop(atom, old, vector.map(|v| v.0.as_slice()), provenance)
}

/// Copy a row and its vector into the archive, then delete it. The caller owns
/// the transaction.
async fn archive_row(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: &str,
    now: DateTime<Utc>,
    detail: &serde_json::Value,
) -> std::result::Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO atom_archive (atom_id, source, archived_at, row_json, vector_json)
         SELECT a.id, a.source, $2, to_jsonb(a) - 'search_tsv',
                (SELECT to_jsonb(v) FROM atoms_vec v WHERE v.atom_id = a.id)
         FROM knowledge_atoms a WHERE a.id = $1
         ON CONFLICT (atom_id) DO UPDATE SET
             source = excluded.source, archived_at = excluded.archived_at,
             row_json = excluded.row_json, vector_json = excluded.vector_json",
    )
    .bind(id)
    .bind(now.to_rfc3339())
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO quality_audit (action, atom_id, actor, detail_json)
         VALUES ('purge_archived', $1, 'reconcile', $2)",
    )
    .bind(id)
    .bind(detail.to_string())
    .execute(&mut **tx)
    .await?;
    sqlx::query("DELETE FROM merge_candidates WHERE atom_a = $1 OR atom_b = $1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM knowledge_atoms WHERE id = $1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[async_trait::async_trait]
impl Store for PostgresStore {
    async fn settings_list(&self) -> Result<Vec<(String, String)>> {
        let rows = sqlx::query("SELECT key, value FROM settings_overrides ORDER BY key")
            .fetch_all(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("settings_list: {e}")))?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    async fn settings_apply(&self, changes: &[(String, Option<String>)], by: &str) -> Result<()> {
        let err = |e: sqlx::Error| KurultaiError::Store(format!("settings_apply: {e}"));
        let mut tx = self.pool.begin().await.map_err(err)?;
        for (key, value) in changes {
            let query = match value {
                Some(value) => sqlx::query(
                    "INSERT INTO settings_overrides (key, value, updated_by) VALUES ($1, $2, $3) \
                     ON CONFLICT (key) DO UPDATE SET value = excluded.value, \
                         updated_at = now(), updated_by = excluded.updated_by",
                )
                .bind(key)
                .bind(value)
                .bind(by),
                None => sqlx::query("DELETE FROM settings_overrides WHERE key = $1").bind(key),
            };
            query.execute(&mut *tx).await.map_err(err)?;
        }
        tx.commit().await.map_err(err)
    }

    async fn upsert(&self, atom: &KnowledgeAtom) -> Result<()> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| KurultaiError::Store(format!("begin upsert: {e}")))?;
        Self::upsert_in_tx(&mut tx, atom, self.embed_dim, None).await?;
        tx.commit()
            .await
            .map_err(|e| KurultaiError::Store(format!("commit upsert: {e}")))
    }

    async fn upsert_batch(&self, atoms: &[KnowledgeAtom]) -> Result<()> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| KurultaiError::Store(format!("begin batch: {e}")))?;
        for atom in atoms {
            Self::upsert_in_tx(&mut tx, atom, self.embed_dim, None).await?;
        }
        tx.commit()
            .await
            .map_err(|e| KurultaiError::Store(format!("commit batch: {e}")))
    }

    async fn upsert_changed(&self, atoms: &[KnowledgeAtom]) -> Result<Vec<String>> {
        let atoms = last_per_id(atoms);
        let fail = |e: sqlx::Error| KurultaiError::Store(format!("upsert_changed: {e}"));
        let mut tx = self.pool.begin().await.map_err(fail)?;
        // Locked until the commit, so no write can fall between the comparison
        // and the skip.
        let ids: Vec<&str> = atoms.iter().map(|a| a.id.as_str()).collect();
        let sql = format!(
            "SELECT {ATOM_SELECT} FROM knowledge_atoms WHERE id = ANY($1) ORDER BY id FOR NO KEY UPDATE"
        );
        let mut stored: HashMap<String, KnowledgeAtom> = HashMap::new();
        for row in sqlx::query(&sql)
            .bind(&ids)
            .fetch_all(&mut *tx)
            .await
            .map_err(fail)?
        {
            let atom = Self::atom_from_row(&row)?;
            stored.insert(atom.id.clone(), atom);
        }
        // A row without its own content's hash gets it from the upsert.
        let hashes: HashMap<String, String> = sqlx::query_as::<_, (String, String)>(
            "SELECT id, content_hash FROM knowledge_atoms WHERE id = ANY($1)",
        )
        .bind(&ids)
        .fetch_all(&mut *tx)
        .await
        .map_err(fail)?
        .into_iter()
        .collect();
        let vectors = stored_vectors(&mut tx, &ids).await.map_err(fail)?;
        let mut written = Vec::new();
        for atom in atoms {
            let vector = vectors.get(&atom.id);
            let unchanged = stored.get(&atom.id).is_some_and(|old| {
                is_noop_over(atom, old, vector)
                    && hashes.get(&atom.id) == Some(&sha256_hex(&atom.content))
                    && vector.is_none_or(|v| upsert_keeps_vector(atom, v.1.as_deref()))
            });
            if !unchanged {
                Self::upsert_in_tx(&mut tx, atom, self.embed_dim, None).await?;
                written.push(atom.id.clone());
            }
        }
        tx.commit().await.map_err(fail)?;
        Ok(written)
    }

    async fn demote_duplicates(&self, absent: &HashSet<String>) -> Result<()> {
        if absent.is_empty() {
            return Ok(());
        }
        retry_deadlock(|| self.try_demote_duplicates(absent))
            .await
            .map_err(|e| KurultaiError::Store(format!("demote_duplicates: {e}")))
    }

    async fn restore_demoted(&self, ids: &[String]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        retry_deadlock(|| self.try_restore_demoted(ids))
            .await
            .map_err(|e| KurultaiError::Store(format!("restore_demoted: {e}")))
    }

    async fn vector_search(
        &self,
        query_embed: &[f32],
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<(KnowledgeAtom, f64)>> {
        let ids = self.vector_search_ids(query_embed, limit, filter).await?;
        let mut out = Vec::with_capacity(ids.len());
        for (id, score) in ids {
            if let Some(atom) = self.load_by_id(&id).await? {
                out.push((atom, score));
            }
        }
        Ok(out)
    }

    async fn fts_search(
        &self,
        query: &str,
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<(KnowledgeAtom, f64)>> {
        let ids = self.fts_search_ids(query, limit, filter).await?;
        let mut out = Vec::with_capacity(ids.len());
        for (id, score) in ids {
            if let Some(atom) = self.load_by_id(&id).await? {
                out.push((atom, score));
            }
        }
        Ok(out)
    }

    async fn fts_search_ids(
        &self,
        query: &str,
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<(String, f64)>> {
        if limit == 0 || query.trim().is_empty() {
            return Ok(vec![]);
        }
        // Predicates in SQL so project scoping precedes LIMIT (see sqlite impl).
        let mut predicates = String::new();
        let mut extra_binds: Vec<String> = Vec::new();
        let mut bind_idx = 3usize;
        if filter.trusted_only {
            predicates.push_str(" AND trust_lane = 'trusted'");
        }
        if let Some(p) = filter.project_scope() {
            predicates.push_str(&format!(" AND {}", project_sql(bind_idx)));
            extra_binds.push(p.to_string());
            bind_idx += 1;
        }
        let (vis_sql, vis_binds, next_idx) = Self::hub_visibility_sql(&filter, bind_idx);
        predicates.push_str(&vis_sql);
        extra_binds.extend(vis_binds);
        bind_idx = next_idx;
        if let Some(t) = filter.as_of {
            predicates.push_str(&format!(
                " AND indexed_at <= ${bind_idx} AND (superseded_at IS NULL OR superseded_at > ${bind_idx})"
            ));
            extra_binds.push(t.to_rfc3339());
            bind_idx += 1;
        } else if !filter.include_superseded {
            predicates.push_str(" AND superseded_at IS NULL");
        }
        if !filter.exclude_sources.is_empty() {
            let placeholders: Vec<String> = (0..filter.exclude_sources.len())
                .map(|i| format!("${}", bind_idx + i))
                .collect();
            predicates.push_str(&format!(" AND source NOT IN ({})", placeholders.join(", ")));
            extra_binds.extend(filter.exclude_sources.iter().cloned());
        }
        let sql = format!(
            "SELECT id, ts_rank(search_tsv, plainto_tsquery('english', $1))::float8 AS score
             FROM knowledge_atoms
             WHERE search_tsv @@ plainto_tsquery('english', $1){predicates}
             ORDER BY score DESC
             LIMIT $2"
        );
        let mut q = sqlx::query(&sql).bind(query).bind(limit as i64);
        for b in &extra_binds {
            q = q.bind(b);
        }
        let rows = q
            .fetch_all(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("fts_search_ids: {e}")))?;
        let mut out = Vec::new();
        for row in rows {
            let id: String = row
                .try_get("id")
                .map_err(|e| KurultaiError::Store(e.to_string()))?;
            let score: f64 = row
                .try_get("score")
                .map_err(|e| KurultaiError::Store(e.to_string()))?;
            out.push((id, score));
        }
        Ok(out)
    }

    async fn vector_search_ids(
        &self,
        query_embed: &[f32],
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<(String, f64)>> {
        if limit == 0 {
            return Ok(vec![]);
        }
        if query_embed.len() != self.embed_dim {
            return Err(KurultaiError::Store(format!(
                "query embed dim {} != store embed_dim {}",
                query_embed.len(),
                self.embed_dim
            )));
        }
        if Self::embedding_norm(query_embed) < MIN_EMBEDDING_NORM {
            return Ok(vec![]);
        }
        // Superseded rows excluded by default — over-fetch like the lane filter.
        let k = if filter.trusted_only || filter.as_of.is_some() || !filter.include_superseded {
            (limit.saturating_mul(3)).max(limit)
        } else {
            limit
        };
        let mut extra_binds: Vec<String> = Vec::new();
        let mut bind_idx = 3usize;
        let mut where_parts = Vec::new();
        if filter.trusted_only {
            where_parts.push("a.trust_lane = 'trusted'".to_string());
        }
        if let Some(p) = filter.project_scope() {
            where_parts.push(project_sql(bind_idx));
            extra_binds.push(p.to_string());
            bind_idx += 1;
        }
        let (vis_sql, vis_binds, next_idx) = Self::hub_visibility_sql(&filter, bind_idx);
        if !vis_sql.is_empty() {
            where_parts.push(vis_sql.trim_start_matches(" AND ").to_string());
            extra_binds.extend(vis_binds);
        }
        bind_idx = next_idx;
        if let Some(t) = filter.as_of {
            where_parts.push(format!(
                "a.indexed_at <= ${bind_idx} AND (a.superseded_at IS NULL OR a.superseded_at > ${bind_idx})"
            ));
            extra_binds.push(t.to_rfc3339());
            bind_idx += 1;
        } else if !filter.include_superseded {
            where_parts.push("a.superseded_at IS NULL".to_string());
        }
        if !filter.exclude_sources.is_empty() {
            let placeholders: Vec<String> = (0..filter.exclude_sources.len())
                .map(|i| format!("${}", bind_idx + i))
                .collect();
            where_parts.push(format!("a.source NOT IN ({})", placeholders.join(", ")));
            extra_binds.extend(filter.exclude_sources.iter().cloned());
        }
        let project_pred = if where_parts.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", where_parts.join(" AND "))
        };
        let vec = Vector::from(query_embed.to_vec());
        // L2 `<->`, score `1/(1+distance)` — same shape as sqlite-vec MATCH distance.
        let sql = format!(
            "SELECT a.id, (v.embedding <-> $1)::float8 AS distance, a.trust_lane
             FROM atoms_vec v
             JOIN knowledge_atoms a ON a.id = v.atom_id{project_pred}
             ORDER BY v.embedding <-> $1
             LIMIT $2"
        );
        let mut q = sqlx::query(&sql).bind(vec).bind(k as i64);
        for b in &extra_binds {
            q = q.bind(b);
        }
        let rows = q
            .fetch_all(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("vector_search_ids: {e}")))?;
        let mut out = Vec::new();
        for row in rows {
            let id: String = row
                .try_get("id")
                .map_err(|e| KurultaiError::Store(e.to_string()))?;
            let distance: f64 = row
                .try_get("distance")
                .map_err(|e| KurultaiError::Store(e.to_string()))?;
            let lane: String = row
                .try_get("trust_lane")
                .map_err(|e| KurultaiError::Store(e.to_string()))?;
            if filter.trusted_only && lane != "trusted" {
                continue;
            }
            out.push((id, 1.0 / (1.0 + distance)));
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    async fn get_many(&self, ids: &[String]) -> Result<Vec<KnowledgeAtom>> {
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(atom) = self.load_by_id(id).await? {
                out.push(atom);
            }
        }
        Ok(out)
    }

    async fn get(&self, id: &str) -> Result<Option<KnowledgeAtom>> {
        self.load_by_id(id).await
    }

    async fn delete_atom(&self, id: &str) -> Result<()> {
        sqlx::query("DELETE FROM knowledge_atoms WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("delete_atom: {e}")))?;
        Ok(())
    }

    async fn mark_superseded(&self, ids: &[String], by_id: &str, ts: DateTime<Utc>) -> Result<u64> {
        if ids.is_empty() {
            return Ok(0);
        }
        let fail = |e: sqlx::Error| KurultaiError::Store(format!("mark_superseded: {e}"));
        let mut tx = self.pool.begin().await.map_err(fail)?;
        // Waits out a running `mark_pending_removal`, so the check below sees it.
        sqlx::query(PENDING_LOCK_SHARED)
            .execute(&mut *tx)
            .await
            .map_err(fail)?;
        let res = sqlx::query(
            "UPDATE knowledge_atoms SET superseded_at = $1, superseded_by = $2
             WHERE id = ANY($3) AND superseded_at IS NULL
               AND NOT EXISTS (SELECT 1 FROM atom_pending_removal WHERE atom_id = $2)",
        )
        .bind(ts.to_rfc3339())
        .bind(by_id)
        .bind(ids)
        .execute(&mut *tx)
        .await
        .map_err(fail)?;
        tx.commit().await.map_err(fail)?;
        Ok(res.rows_affected())
    }

    async fn mark_pending_removal(&self, ids: &[String], ts: DateTime<Utc>) -> Result<u64> {
        if ids.is_empty() {
            return Ok(0);
        }
        let fail = |e: sqlx::Error| KurultaiError::Store(format!("mark_pending_removal: {e}"));
        let mut tx = self.pool.begin().await.map_err(fail)?;
        sqlx::query(PENDING_LOCK)
            .execute(&mut *tx)
            .await
            .map_err(fail)?;
        let recorded = sqlx::query(
            "INSERT INTO atom_pending_removal AS p (atom_id, first_missing_at, scans, last_scan_at)
             SELECT id, $1, 1, $1 FROM knowledge_atoms WHERE id = ANY($2)
             ON CONFLICT (atom_id) DO UPDATE SET
                 scans = p.scans + (CASE WHEN COALESCE(p.last_scan_at, '') COLLATE \"C\"
                     < excluded.last_scan_at THEN 1 ELSE 0 END),
                 last_scan_at = GREATEST(
                     COALESCE(p.last_scan_at, '') COLLATE \"C\", excluded.last_scan_at)",
        )
        .bind(ts.to_rfc3339())
        .bind(ids)
        .execute(&mut *tx)
        .await
        .map_err(fail)?
        .rows_affected();
        sqlx::query(
            "UPDATE knowledge_atoms SET superseded_at = NULL, superseded_by = NULL
             WHERE superseded_by IN (SELECT atom_id FROM atom_pending_removal)
               AND id NOT IN (SELECT atom_id FROM atom_pending_removal)",
        )
        .execute(&mut *tx)
        .await
        .map_err(fail)?;
        tx.commit().await.map_err(fail)?;
        Ok(recorded)
    }

    async fn source_rows(&self, source: &str) -> Result<Vec<SourceRow>> {
        // Unreadable metadata reads as no path, which leaves the row alone.
        let rows: Vec<(String, Option<String>, String, Option<bool>)> = sqlx::query_as(&format!(
            "SELECT id, {METADATA_JSONB}->>'rel_path', indexed_at,
                    ({METADATA_JSONB}->>'{RESTORED_KEY}') IS NOT NULL
             FROM knowledge_atoms WHERE source = $1"
        ))
        .bind(source)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("source_rows: {e}")))?;
        rows.into_iter()
            .map(|(id, rel_path, indexed_at, restored)| {
                let indexed_at = DateTime::parse_from_rfc3339(&indexed_at)
                    .map_err(|e| KurultaiError::Store(format!("source_rows {id}: {e}")))?
                    .with_timezone(&Utc);
                Ok(SourceRow {
                    id,
                    rel_path,
                    indexed_at,
                    restored: restored.unwrap_or(false),
                })
            })
            .collect()
    }

    async fn clear_dangling_marks(&self, ids: &[String]) -> Result<()> {
        sqlx::query(DANGLING_MARKS)
            .bind(ids)
            .execute(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("clear_dangling_marks: {e}")))?;
        Ok(())
    }

    async fn clear_pending_removal(&self, ids: &[String]) -> Result<Vec<String>> {
        sqlx::query_scalar(
            "DELETE FROM atom_pending_removal WHERE atom_id = ANY($1) RETURNING atom_id",
        )
        .bind(ids)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("clear_pending_removal: {e}")))
    }

    async fn pending_due(&self, ids: &[String], now: DateTime<Utc>) -> Result<Vec<DueRemoval>> {
        let cutoff = (now - chrono::Duration::hours(PURGE_MIN_AGE_HOURS)).to_rfc3339();
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT a.id, a.content_hash
             FROM atom_pending_removal p JOIN knowledge_atoms a ON a.id = p.atom_id
             WHERE p.atom_id = ANY($1) AND p.scans >= $2
               AND p.first_missing_at COLLATE \"C\" <= $3",
        )
        .bind(ids)
        .bind(PURGE_MIN_SCANS)
        .bind(cutoff)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("pending_due: {e}")))?;
        Ok(rows
            .into_iter()
            .map(|(id, content_hash)| DueRemoval { id, content_hash })
            .collect())
    }

    async fn duplicate_quarantined(&self, content_hash: &str) -> Result<Vec<String>> {
        let sql = format!(
            "SELECT id FROM knowledge_atoms
             WHERE content_hash = $1 AND {DUPLICATE_QUARANTINED}
             ORDER BY indexed_at COLLATE \"C\", id COLLATE \"C\""
        );
        sqlx::query_scalar(&sql)
            .bind(content_hash)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("duplicate_quarantined: {e}")))
    }

    async fn archive_pending(&self, ids: &[String], now: DateTime<Utc>) -> Result<Vec<String>> {
        let fail = |e: sqlx::Error| KurultaiError::Store(format!("archive_pending: {e}"));
        let cutoff = (now - chrono::Duration::hours(PURGE_MIN_AGE_HOURS)).to_rfc3339();
        let mut tx = self.pool.begin().await.map_err(fail)?;
        sqlx::query(PENDING_LOCK)
            .execute(&mut *tx)
            .await
            .map_err(fail)?;
        // Row locks keep a concurrent write from changing what is archived.
        let due: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT a.id, p.first_missing_at, p.scans
             FROM atom_pending_removal p JOIN knowledge_atoms a ON a.id = p.atom_id
             WHERE p.atom_id = ANY($1) AND p.scans >= $2
               AND p.first_missing_at COLLATE \"C\" <= $3
             ORDER BY a.id FOR UPDATE",
        )
        .bind(ids)
        .bind(PURGE_MIN_SCANS)
        .bind(cutoff)
        .fetch_all(&mut *tx)
        .await
        .map_err(fail)?;
        for (id, first_missing_at, scans) in &due {
            let detail = serde_json::json!({
                "first_missing_at": first_missing_at,
                "scans": scans,
            });
            archive_row(&mut tx, id, now, &detail).await.map_err(fail)?;
        }
        tx.commit().await.map_err(fail)?;
        Ok(due.into_iter().map(|d| d.0).collect())
    }

    async fn restore_archived(&self, id: &str) -> Result<bool> {
        let fail = |e: sqlx::Error| KurultaiError::Store(format!("restore_archived: {e}"));
        let mut tx = self.pool.begin().await.map_err(fail)?;
        let Some((row, vector)): Option<(serde_json::Value, Option<serde_json::Value>)> =
            sqlx::query_as(
                "SELECT row_json, vector_json FROM atom_archive WHERE atom_id = $1 FOR UPDATE",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(fail)?
        else {
            return Ok(false);
        };
        // Only the columns the archived row had; newer ones take their default.
        let columns: Vec<String> = sqlx::query_scalar(
            "SELECT column_name::text FROM information_schema.columns
             WHERE table_schema = current_schema() AND table_name = 'knowledge_atoms'
               AND is_generated = 'NEVER' AND $1::jsonb ? column_name::text",
        )
        .bind(&row)
        .fetch_all(&mut *tx)
        .await
        .map_err(fail)?;
        let columns: Vec<String> = columns.iter().map(|c| format!("\"{c}\"")).collect();
        let columns = columns.join(", ");
        // Fails on a live atom with this id.
        sqlx::query(&format!(
            "INSERT INTO knowledge_atoms ({columns})
             SELECT {columns} FROM jsonb_populate_record(NULL::knowledge_atoms, $1)"
        ))
        .bind(&row)
        .execute(&mut *tx)
        .await
        .map_err(fail)?;
        let text = |key: &str| row.get(key).and_then(|v| v.as_str());
        let holder: Option<String> = sqlx::query_scalar(&format!(
            "SELECT id FROM knowledge_atoms
             WHERE content_hash = $1 AND id <> $2 AND {TRUSTED_HOLDER} LIMIT 1"
        ))
        .bind(text("content_hash").unwrap_or_default())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(fail)?;
        let (lane, reason) = restored_lane(
            text("quarantine_reason"),
            text("trust_lane").unwrap_or("quarantine"),
            holder.as_deref(),
        );
        sqlx::query(
            "UPDATE knowledge_atoms SET trust_lane = $1, quarantine_reason = $2 WHERE id = $3",
        )
        .bind(lane)
        .bind(reason)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(fail)?;
        sqlx::query(&format!(
            "UPDATE knowledge_atoms
             SET metadata_json = (metadata_json::jsonb || '{{\"{RESTORED_KEY}\":\"1\"}}')::text
             WHERE id = $1"
        ))
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(fail)?;
        // A mark whose maker is gone would hide the row for good.
        sqlx::query(
            "UPDATE knowledge_atoms SET superseded_at = NULL, superseded_by = NULL
             WHERE id = $1 AND superseded_by NOT IN (
                 SELECT id FROM knowledge_atoms
                 WHERE id NOT IN (SELECT atom_id FROM atom_pending_removal))",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(fail)?;
        // A vector of another dimension cannot go back.
        let fits = vector.as_ref().is_some_and(|v| {
            v.get("embedding")
                .and_then(|e| e.as_str())
                .is_some_and(|e| e.split(',').count() == self.embed_dim)
        });
        if fits {
            sqlx::query(
                "INSERT INTO atoms_vec SELECT * FROM jsonb_populate_record(NULL::atoms_vec, $1)",
            )
            .bind(&vector)
            .execute(&mut *tx)
            .await
            .map_err(fail)?;
        }
        sqlx::query("DELETE FROM atom_archive WHERE atom_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(fail)?;
        sqlx::query(
            "INSERT INTO quality_audit (action, atom_id, actor, detail_json)
             VALUES ('restore_archived', $1, 'reconcile', '{}')",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(fail)?;
        tx.commit().await.map_err(fail)?;
        Ok(true)
    }

    async fn expire_archive(&self, before: DateTime<Utc>) -> Result<u64> {
        let done = sqlx::query("DELETE FROM atom_archive WHERE archived_at COLLATE \"C\" < $1")
            .bind(before.to_rfc3339())
            .execute(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("expire_archive: {e}")))?;
        Ok(done.rows_affected())
    }

    async fn record_reconcile_status(&self, source: &str, report: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO store_meta (key, value) VALUES ($1, $2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        )
        .bind(reconcile_status_key(source))
        .bind(report)
        .execute(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("record_reconcile_status: {e}")))?;
        Ok(())
    }

    async fn reconcile_status(&self, source: &str) -> Result<Option<String>> {
        sqlx::query_scalar("SELECT value FROM store_meta WHERE key = $1")
            .bind(reconcile_status_key(source))
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("reconcile_status: {e}")))
    }

    async fn gate_standing(&self, source: &str) -> Result<HashMap<String, GateStanding>> {
        let sql = format!("SELECT {GATE_STANDING_COLUMNS} FROM knowledge_atoms WHERE source = $1");
        let rows: Vec<(String, bool, Option<String>, String)> = sqlx::query_as(&sql)
            .bind(source)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("gate_standing: {e}")))?;
        Ok(rows
            .into_iter()
            .map(|(id, superseded, trusted_since, content_hash)| {
                let standing = GateStanding {
                    superseded,
                    trusted_since,
                    content_hash,
                };
                (id, standing)
            })
            .collect())
    }

    async fn pending_removal_ids_for(&self, source: &str) -> Result<HashSet<String>> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT p.atom_id FROM atom_pending_removal p
             JOIN knowledge_atoms a ON a.id = p.atom_id WHERE a.source = $1",
        )
        .bind(source)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("pending_removal_ids_for: {e}")))?;
        Ok(ids.into_iter().collect())
    }

    async fn pending_removal_ids(&self) -> Result<HashSet<String>> {
        let ids: Vec<String> = sqlx::query_scalar("SELECT atom_id FROM atom_pending_removal")
            .fetch_all(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("pending_removal_ids: {e}")))?;
        Ok(ids.into_iter().collect())
    }

    async fn duplicate_content_groups(&self) -> Result<Vec<(String, Vec<String>)>> {
        let sql = format!(
            "SELECT content_hash, id FROM knowledge_atoms
             WHERE {TRUSTED_HOLDER}
               AND source NOT LIKE 'collection:%'
               AND content_hash IS NOT NULL AND content_hash != ''
               AND content_hash IN (
                   SELECT content_hash FROM knowledge_atoms
                   WHERE {TRUSTED_HOLDER}
                     AND source NOT LIKE 'collection:%'
                     AND content_hash IS NOT NULL AND content_hash != ''
                   GROUP BY content_hash HAVING COUNT(*) > 1
               )
             ORDER BY content_hash, indexed_at COLLATE \"C\", id COLLATE \"C\""
        );
        let rows = sqlx::query_as::<_, (String, String)>(&sql)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("dup_groups: {e}")))?;
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        for (hash, id) in rows {
            match groups.last_mut() {
                Some((h, ids)) if *h == hash => ids.push(id),
                _ => groups.push((hash, vec![id])),
            }
        }
        Ok(groups)
    }

    async fn apply_auto_merge(
        &self,
        survivor: &KnowledgeAtom,
        loser_id: &str,
        audit_detail: &serde_json::Value,
    ) -> Result<()> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| KurultaiError::Store(format!("begin merge: {e}")))?;
        Self::upsert_in_tx(&mut tx, survivor, self.embed_dim, None).await?;
        sqlx::query("DELETE FROM knowledge_atoms WHERE id = $1")
            .bind(loser_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| KurultaiError::Store(format!("merge delete loser: {e}")))?;
        let detail = audit_detail.to_string();
        sqlx::query(
            "INSERT INTO quality_audit (action, atom_id, actor, detail_json) VALUES ($1,$2,$3,$4)",
        )
        .bind("auto_merge")
        .bind(&survivor.id)
        .bind("near_dupe")
        .bind(&detail)
        .execute(&mut *tx)
        .await
        .map_err(|e| KurultaiError::Store(format!("merge audit: {e}")))?;
        tx.commit()
            .await
            .map_err(|e| KurultaiError::Store(format!("commit merge: {e}")))
    }

    async fn delete_source(&self, source: &str) -> Result<()> {
        sqlx::query("DELETE FROM knowledge_atoms WHERE source = $1")
            .bind(source)
            .execute(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("delete_source: {e}")))?;
        Ok(())
    }

    async fn replace_source(&self, source: &str, replacement: &Replacement<'_>) -> Result<()> {
        let atoms = replacement_set(source, replacement.atoms)?;
        let incoming: HashSet<&str> = atoms.iter().map(|a| a.id.as_str()).collect();
        let fail = |e: sqlx::Error| KurultaiError::Store(format!("replace_source: {e}"));
        // Dropping the transaction on an early return or unwind rolls it back.
        let mut tx = self.pool.begin().await.map_err(fail)?;
        // One replacement of a source at a time.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('replace_source:' || $1))")
            .bind(source)
            .execute(&mut *tx)
            .await
            .map_err(fail)?;
        // Before any row lock, the order every mark writer takes.
        sqlx::query(PENDING_LOCK_SHARED)
            .execute(&mut *tx)
            .await
            .map_err(fail)?;

        // Locked until the commit, so no write can slip in between this read and
        // the delete or upsert that depends on it.
        let sql = format!(
            "SELECT {ATOM_SELECT} FROM knowledge_atoms WHERE source = $1 ORDER BY id FOR UPDATE"
        );
        let mut stored: HashMap<String, KnowledgeAtom> = HashMap::new();
        for row in sqlx::query(&sql)
            .bind(source)
            .fetch_all(&mut *tx)
            .await
            .map_err(fail)?
        {
            let atom = Self::atom_from_row(&row)?;
            stored.insert(atom.id.clone(), atom);
        }
        // Only a new vector needs the stored one to compare against; a
        // quarantined atom must have none.
        let compared: Vec<&str> = atoms
            .iter()
            .filter(|a| a.embedding.is_some() || a.trust_lane == TrustLane::Quarantine)
            .map(|a| a.id.as_str())
            .collect();
        let vectors = stored_vectors(&mut tx, &compared).await.map_err(fail)?;

        let newer = |id: &str| {
            stored
                .get(id)
                .is_some_and(|a| a.indexed_at >= replacement.scan_started)
        };
        let removed: Vec<&str> = stored
            .keys()
            .map(String::as_str)
            .filter(|id| !incoming.contains(id) && !newer(id))
            // A restored row has no archive copy left, so only its file
            // replaces it.
            .filter(|id| {
                !stored
                    .get(*id)
                    .is_some_and(|a| a.metadata.contains_key(RESTORED_KEY))
            })
            .filter(|id| replacement.retain.is_none_or(|r| r.removable.contains(*id)))
            .collect();
        let changed: Vec<&KnowledgeAtom> = atoms
            .iter()
            .copied()
            .filter(|a| !newer(&a.id))
            .filter(|a| {
                !stored
                    .get(&a.id)
                    .is_some_and(|old| is_noop_over(a, old, vectors.get(&a.id)))
            })
            .collect();

        // Marks that are declared again keep the time they were first made.
        let marks: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT id, superseded_at, superseded_by FROM knowledge_atoms
             WHERE superseded_at IS NOT NULL AND superseded_by IS NOT NULL",
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(fail)?;
        let marks: HashMap<String, (String, String)> = marks
            .into_iter()
            .map(|(id, at, by)| (id, (at, by)))
            .collect();
        let declared: HashSet<(&str, &str)> = replacement
            .supersedes
            .iter()
            .map(|(target, by)| (target.as_str(), by.as_str()))
            .collect();
        // Stale: made by a removed or rewritten atom and not declared again, or
        // on rewritten content.
        let mut stale_by: HashSet<&str> = removed.iter().copied().collect();
        if let Some(retain) = replacement.retain {
            stale_by.extend(retain.absent.iter().map(String::as_str));
        }
        let mut rewritten_content: HashSet<&str> = HashSet::new();
        for atom in &changed {
            if let Some(old) = stored.get(&atom.id) {
                stale_by.insert(atom.id.as_str());
                if old.content != atom.content {
                    rewritten_content.insert(atom.id.as_str());
                }
            }
        }
        let stale: Vec<&str> = marks
            .iter()
            .filter(|(target, (_, by))| {
                // Deleted text stays hidden while it waits to be purged.
                let gone = replacement
                    .retain
                    .is_some_and(|r| r.absent.contains(*target));
                (stale_by.contains(by.as_str())
                    && !declared.contains(&(target.as_str(), by))
                    && !gone)
                    || rewritten_content.contains(target.as_str())
            })
            .map(|(target, _)| target.as_str())
            .collect();
        sqlx::query(
            "UPDATE knowledge_atoms SET superseded_at = NULL, superseded_by = NULL
             WHERE id = ANY($1)",
        )
        .bind(&stale)
        .execute(&mut *tx)
        .await
        .map_err(fail)?;

        sqlx::query("DELETE FROM merge_candidates WHERE atom_a = ANY($1) OR atom_b = ANY($1)")
            .bind(&removed)
            .execute(&mut *tx)
            .await
            .map_err(fail)?;
        sqlx::query("DELETE FROM knowledge_atoms WHERE id = ANY($1)")
            .bind(&removed)
            .execute(&mut *tx)
            .await
            .map_err(fail)?;
        for atom in changed {
            Self::upsert_in_tx(
                &mut tx,
                atom,
                self.embed_dim,
                Some(replacement.scan_started),
            )
            .await?;
        }

        // Seen again. Before the marks below, which a pending atom cannot make.
        let seen: Vec<&str> = incoming.iter().copied().collect();
        sqlx::query("DELETE FROM atom_pending_removal WHERE atom_id = ANY($1)")
            .bind(&seen)
            .execute(&mut *tx)
            .await
            .map_err(fail)?;

        // A kept mark can outlive its maker; read again, the row must show.
        if replacement.retain.is_some() {
            sqlx::query(DANGLING_MARKS)
                .bind(&seen)
                .execute(&mut *tx)
                .await
                .map_err(fail)?;
        }

        let now = Utc::now().to_rfc3339();
        for (target, by) in replacement.supersedes {
            if target == by {
                continue;
            }
            let since = marks
                .get(target)
                .filter(|(_, was)| was == by)
                .map_or(now.as_str(), |(at, _)| at.as_str());
            sqlx::query(
                "UPDATE knowledge_atoms SET superseded_at = $1, superseded_by = $2
                 WHERE id = $3 AND superseded_at IS NULL",
            )
            .bind(since)
            .bind(by)
            .bind(target)
            .execute(&mut *tx)
            .await
            .map_err(fail)?;
        }
        tx.commit().await.map_err(fail)
    }

    async fn embedded_inputs(&self, source: &str) -> Result<HashMap<String, (String, String)>> {
        let rows: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT a.id, v.embed_input_hash, v.embed_model FROM knowledge_atoms a
             JOIN atoms_vec v ON v.atom_id = a.id
             WHERE a.source = $1 AND v.embed_input_hash IS NOT NULL AND v.embed_model IS NOT NULL",
        )
        .bind(source)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("embedded_inputs: {e}")))?;
        Ok(rows
            .into_iter()
            .map(|(id, input, model)| (id, (input, model)))
            .collect())
    }

    async fn trusted_by_content_hash(&self, content_hash: &str) -> Result<Vec<(String, String)>> {
        let sql = format!(
            "SELECT id, source FROM knowledge_atoms
             WHERE content_hash = $1 AND {TRUSTED_HOLDER}
             ORDER BY indexed_at COLLATE \"C\", id COLLATE \"C\""
        );
        sqlx::query_as(&sql)
            .bind(content_hash)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("trusted_by_content_hash: {e}")))
    }

    async fn clear_scan_root(&self, source: &str) -> Result<bool> {
        let done = sqlx::query("DELETE FROM store_meta WHERE key = $1")
            .bind(crate::store::scan_root_key(source))
            .execute(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("clear_scan_root: {e}")))?;
        Ok(done.rows_affected() > 0)
    }

    async fn list_archived(&self, source: Option<&str>) -> Result<Vec<ArchivedAtom>> {
        let sql = format!(
            "SELECT atom_id, source, archived_at, COALESCE(row_json->>'title', ''),
                    (SELECT {METADATA_JSONB}->>'rel_path'
                     FROM (SELECT row_json->>'metadata_json' AS metadata_json) m)
             FROM atom_archive WHERE $1::text IS NULL OR source = $1
             ORDER BY archived_at COLLATE \"C\" DESC, atom_id"
        );
        let rows: Vec<(String, String, String, String, Option<String>)> = sqlx::query_as(&sql)
            .bind(source)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("list_archived: {e}")))?;
        Ok(rows
            .into_iter()
            .map(|(id, source, archived_at, title, rel_path)| ArchivedAtom {
                id,
                source,
                archived_at,
                title,
                rel_path,
            })
            .collect())
    }

    async fn drop_restored(&self, id: &str, now: DateTime<Utc>) -> Result<bool> {
        let fail = |e: sqlx::Error| KurultaiError::Store(format!("drop_restored: {e}"));
        let mut tx = self.pool.begin().await.map_err(fail)?;
        sqlx::query(PENDING_LOCK)
            .execute(&mut *tx)
            .await
            .map_err(fail)?;
        let row: Option<(String, Option<String>)> = sqlx::query_as(&format!(
            "SELECT source, {METADATA_JSONB}->>'rel_path' FROM knowledge_atoms
             WHERE id = $1 AND ({METADATA_JSONB}->>'{RESTORED_KEY}') IS NOT NULL
             FOR UPDATE"
        ))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(fail)?;
        let Some((source, rel_path)) = row else {
            return Ok(false);
        };
        sqlx::query(
            "UPDATE knowledge_atoms SET superseded_at = NULL, superseded_by = NULL
             WHERE superseded_by = $1
               AND id NOT IN (SELECT atom_id FROM atom_pending_removal)",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(fail)?;
        let detail = serde_json::json!({
            "source": source,
            "rel_path": rel_path,
            "reason": "drop_restored",
        });
        archive_row(&mut tx, id, now, &detail).await.map_err(fail)?;
        tx.commit().await.map_err(fail)?;
        Ok(true)
    }

    async fn reconcile_counts(&self, source: &str) -> Result<(u64, u64)> {
        let (pending, archived): (i64, i64) = sqlx::query_as(
            "SELECT
                (SELECT COUNT(*) FROM atom_pending_removal p
                   JOIN knowledge_atoms a ON a.id = p.atom_id WHERE a.source = $1),
                (SELECT COUNT(*) FROM atom_archive WHERE source = $1)",
        )
        .bind(source)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("reconcile_counts: {e}")))?;
        Ok((pending as u64, archived as u64))
    }

    async fn pending_would_purge(&self, ids: &[String], now: DateTime<Utc>) -> Result<u64> {
        let cutoff = (now - chrono::Duration::hours(PURGE_MIN_AGE_HOURS)).to_rfc3339();
        let due: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM atom_pending_removal
             WHERE atom_id = ANY($1) AND first_missing_at COLLATE \"C\" <= $2
               AND scans + (CASE WHEN COALESCE(last_scan_at, '') COLLATE \"C\" < $3
                   THEN 1 ELSE 0 END) >= $4",
        )
        .bind(ids)
        .bind(cutoff)
        .bind(now.to_rfc3339())
        .bind(PURGE_MIN_SCANS)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("pending_would_purge: {e}")))?;
        Ok(due as u64)
    }

    async fn record_reconcile_kept(&self, source: &str, paths: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO store_meta (key, value) VALUES ($1, $2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        )
        .bind(reconcile_kept_key(source))
        .bind(paths)
        .execute(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("record_reconcile_kept: {e}")))?;
        Ok(())
    }

    async fn reconcile_kept(&self, source: &str) -> Result<Option<String>> {
        sqlx::query_scalar("SELECT value FROM store_meta WHERE key = $1")
            .bind(reconcile_kept_key(source))
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("reconcile_kept: {e}")))
    }

    async fn scan_root(&self, source: &str) -> Result<Option<String>> {
        sqlx::query_scalar("SELECT value FROM store_meta WHERE key = $1")
            .bind(crate::store::scan_root_key(source))
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("scan_root: {e}")))
    }

    async fn record_scan_root(&self, source: &str, identity: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO store_meta (key, value) VALUES ($1, $2) ON CONFLICT (key) DO NOTHING",
        )
        .bind(crate::store::scan_root_key(source))
        .bind(identity)
        .execute(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("record_scan_root: {e}")))?;
        Ok(())
    }

    async fn scan_cursor(&self, source: &str) -> Result<Option<String>> {
        sqlx::query_scalar("SELECT value FROM store_meta WHERE key = $1")
            .bind(crate::store::scan_cursor_key(source))
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("scan_cursor: {e}")))
    }

    async fn record_scan_cursor(&self, source: &str, cursor: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO store_meta (key, value) VALUES ($1, $2) \
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        )
        .bind(crate::store::scan_cursor_key(source))
        .bind(cursor)
        .execute(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("record_scan_cursor: {e}")))?;
        Ok(())
    }

    async fn scan_processor_scope(&self, source: &str) -> Result<Option<String>> {
        sqlx::query_scalar("SELECT value FROM store_meta WHERE key = $1")
            .bind(crate::store::scan_processor_scope_key(source))
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("scan_processor_scope: {e}")))
    }

    async fn record_scan_processor_scope(&self, source: &str, scope: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO store_meta (key, value) VALUES ($1, $2) \
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        )
        .bind(crate::store::scan_processor_scope_key(source))
        .bind(scope)
        .execute(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("record_scan_processor_scope: {e}")))?;
        Ok(())
    }

    async fn count_atoms_by_source(&self, source: &str) -> Result<usize> {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM knowledge_atoms WHERE source = $1")
            .bind(source)
            .fetch_one(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("count_atoms_by_source: {e}")))?;
        Ok(n as usize)
    }

    async fn count(&self) -> Result<u64> {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM knowledge_atoms")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("count: {e}")))?;
        Ok(n as u64)
    }

    async fn count_by_lane(&self, lane: TrustLane) -> Result<u64> {
        let (n,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM knowledge_atoms WHERE trust_lane = $1")
                .bind(lane.as_str())
                .fetch_one(&self.pool)
                .await
                .map_err(|e| KurultaiError::Store(format!("count_by_lane: {e}")))?;
        Ok(n as u64)
    }

    async fn get_by_source_id(
        &self,
        source: &str,
        source_id: &str,
    ) -> Result<Option<KnowledgeAtom>> {
        self.get_by_source_id_scoped(source, source_id, &SearchFilter::default())
            .await
    }

    async fn get_by_source_id_scoped(
        &self,
        source: &str,
        source_id: &str,
        filter: &SearchFilter,
    ) -> Result<Option<KnowledgeAtom>> {
        let (vis_sql, vis_binds, _) = Self::hub_visibility_sql(filter, 3);
        let sql = format!(
            "SELECT {ATOM_SELECT} FROM knowledge_atoms
             WHERE source = $1 AND source_id = $2{vis_sql} LIMIT 1"
        );
        let mut query = sqlx::query(&sql).bind(source).bind(source_id);
        for bind in &vis_binds {
            query = query.bind(bind);
        }
        let row = query
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("get_by_source_id: {e}")))?;
        row.map(|r| Self::atom_from_row(&r)).transpose()
    }

    async fn get_by_chunk_meta(
        &self,
        source: &str,
        rel_path: &str,
        chunk_index: u32,
    ) -> Result<Option<KnowledgeAtom>> {
        self.get_by_chunk_meta_scoped(source, rel_path, chunk_index, &SearchFilter::default())
            .await
    }

    async fn get_by_chunk_meta_scoped(
        &self,
        source: &str,
        rel_path: &str,
        chunk_index: u32,
        filter: &SearchFilter,
    ) -> Result<Option<KnowledgeAtom>> {
        let (vis_sql, vis_binds, _) = Self::hub_visibility_sql(filter, 4);
        let sql = format!(
            "SELECT {ATOM_SELECT} FROM knowledge_atoms
             WHERE source = $1
               AND {METADATA_JSONB}->>'rel_path' = $2
               AND ({METADATA_JSONB}->>'chunk_index')::int = $3{vis_sql}
             LIMIT 1"
        );
        let mut query = sqlx::query(&sql)
            .bind(source)
            .bind(rel_path)
            .bind(chunk_index as i32);
        for bind in &vis_binds {
            query = query.bind(bind);
        }
        let row = query
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("get_by_chunk_meta: {e}")))?;
        row.map(|r| Self::atom_from_row(&r)).transpose()
    }

    async fn get_chunk_neighbors(
        &self,
        requests: &[ChunkNeighborRequest],
        filter: &SearchFilter,
    ) -> Result<HashMap<(String, ChunkNeighborDirection), KnowledgeAtom>> {
        if requests.is_empty() {
            return Ok(HashMap::new());
        }
        let atom_ids: Vec<&str> = requests.iter().map(|req| req.atom_id.as_str()).collect();
        let sources: Vec<&str> = requests.iter().map(|req| req.source.as_str()).collect();
        let rel_paths: Vec<&str> = requests.iter().map(|req| req.rel_path.as_str()).collect();
        let indices: Vec<i32> = requests.iter().map(|req| req.chunk_index as i32).collect();
        let directions: Vec<&str> = requests
            .iter()
            .map(|req| match req.direction {
                ChunkNeighborDirection::Prev => "prev",
                ChunkNeighborDirection::Next => "next",
            })
            .collect();
        let (vis_sql, vis_binds, _) = Self::hub_visibility_sql(filter, 6);
        let sql = format!(
            "SELECT {ATOM_SELECT}, r.request_atom_id AS neighbor_atom_id,
                    r.direction AS neighbor_direction
             FROM UNNEST($1::text[], $2::text[], $3::text[], $4::int[], $5::text[])
               AS r(request_atom_id, req_source, req_rel_path, req_chunk_index, direction)
             JOIN knowledge_atoms ON knowledge_atoms.source = r.req_source
               AND ({METADATA_JSONB}->>'rel_path') = r.req_rel_path
               AND ({METADATA_JSONB}->>'chunk_index')::int = r.req_chunk_index
             WHERE TRUE{vis_sql}"
        );
        let mut query = sqlx::query(&sql)
            .bind(&atom_ids)
            .bind(&sources)
            .bind(&rel_paths)
            .bind(&indices)
            .bind(&directions);
        for bind in &vis_binds {
            query = query.bind(bind);
        }
        let rows = query
            .fetch_all(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("get_chunk_neighbors: {e}")))?;
        let mut out = HashMap::new();
        for row in &rows {
            let atom = Self::atom_from_row(row)?;
            let atom_id: String = row
                .try_get("neighbor_atom_id")
                .map_err(|e| KurultaiError::Store(format!("neighbor_atom_id: {e}")))?;
            let direction_raw: String = row
                .try_get("neighbor_direction")
                .map_err(|e| KurultaiError::Store(format!("neighbor_direction: {e}")))?;
            let direction = match direction_raw.as_str() {
                "prev" => ChunkNeighborDirection::Prev,
                "next" => ChunkNeighborDirection::Next,
                other => {
                    return Err(KurultaiError::Store(format!(
                        "get_chunk_neighbors: unknown direction {other}"
                    )))
                }
            };
            out.entry((atom_id, direction)).or_insert(atom);
        }
        Ok(out)
    }

    async fn has_fresh_embedding(
        &self,
        id: &str,
        content_hash: &str,
        input_hash: &str,
    ) -> Result<bool> {
        let found: Option<(i32,)> = sqlx::query_as(
            r#"
            SELECT 1
            FROM knowledge_atoms a
            JOIN atoms_vec v ON v.atom_id = a.id
            WHERE a.id = $1 AND a.content_hash = $2
              AND (v.embed_input_hash IS NULL OR v.embed_input_hash = $3)
            LIMIT 1
            "#,
        )
        .bind(id)
        .bind(content_hash)
        .bind(input_hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("has_fresh_embedding: {e}")))?;
        Ok(found.is_some())
    }

    async fn list_atoms(&self, limit: usize, filter: SearchFilter) -> Result<Vec<KnowledgeAtom>> {
        let mut predicates = String::new();
        let mut extra_binds: Vec<String> = Vec::new();
        let bind_idx = 2usize;
        if filter.trusted_only {
            predicates.push_str(" WHERE trust_lane = 'trusted'");
        }
        let (vis_sql, vis_binds, _) = Self::hub_visibility_sql(&filter, bind_idx);
        if !vis_sql.is_empty() {
            if predicates.is_empty() {
                predicates.push_str(" WHERE ");
                predicates.push_str(vis_sql.trim_start_matches(" AND "));
            } else {
                predicates.push_str(&vis_sql);
            }
            extra_binds.extend(vis_binds);
        }
        let sql = format!(
            "SELECT {ATOM_SELECT} FROM knowledge_atoms{predicates}
             ORDER BY indexed_at DESC LIMIT $1"
        );
        let mut q = sqlx::query(&sql).bind(limit as i64);
        for b in &extra_binds {
            q = q.bind(b);
        }
        let rows = q
            .fetch_all(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("list_atoms: {e}")))?;
        rows.iter().map(Self::atom_from_row).collect()
    }

    async fn list_atoms_visible(
        &self,
        limit: usize,
        filter: SearchFilter,
    ) -> Result<Vec<KnowledgeAtom>> {
        if limit == 0 {
            return Ok(vec![]);
        }
        let mut fetch = limit.max(1);
        loop {
            let atoms = self.list_atoms(fetch, filter.clone()).await?;
            let page_len = atoms.len();
            let partial: Vec<KnowledgeAtom> = atoms
                .into_iter()
                .filter(|a| filter.atom_visible(a))
                .take(limit)
                .collect();
            if partial.len() >= limit || page_len < fetch {
                return Ok(partial);
            }
            if fetch >= 50_000 {
                return Ok(partial);
            }
            fetch = fetch.saturating_mul(2).min(50_000);
        }
    }

    async fn find_atoms_by_source_id_patterns(
        &self,
        patterns: &[&str],
    ) -> Result<Vec<KnowledgeAtom>> {
        let mut out = Vec::new();
        for pat in patterns {
            let sql = format!("SELECT {ATOM_SELECT} FROM knowledge_atoms WHERE source_id LIKE $1");
            let rows = sqlx::query(&sql)
                .bind(*pat)
                .fetch_all(&self.pool)
                .await
                .map_err(|e| KurultaiError::Store(format!("find patterns: {e}")))?;
            for row in rows {
                out.push(Self::atom_from_row(&row)?);
            }
        }
        Ok(out)
    }

    async fn find_trusted_by_content_hash(&self, content_hash: &str) -> Result<Option<String>> {
        let sql = format!(
            "SELECT id FROM knowledge_atoms WHERE content_hash = $1 AND {TRUSTED_HOLDER}
             ORDER BY indexed_at COLLATE \"C\", id COLLATE \"C\" LIMIT 1"
        );
        let row: Option<(String,)> = sqlx::query_as(&sql)
            .bind(content_hash)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("find_trusted_by_content_hash: {e}")))?;
        Ok(row.map(|r| r.0))
    }

    async fn set_trust_lane(
        &self,
        id: &str,
        lane: TrustLane,
        quarantine_reason: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE knowledge_atoms SET trust_lane = $1, quarantine_reason = $2 WHERE id = $3",
        )
        .bind(lane.as_str())
        .bind(quarantine_reason)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("set_trust_lane: {e}")))?;
        Ok(())
    }

    async fn insert_quality_audit(
        &self,
        action: &str,
        atom_id: &str,
        actor: &str,
        detail: &serde_json::Value,
    ) -> Result<()> {
        let detail_json = detail.to_string();
        sqlx::query(
            "INSERT INTO quality_audit (action, atom_id, actor, detail_json) VALUES ($1,$2,$3,$4)",
        )
        .bind(action)
        .bind(atom_id)
        .bind(actor)
        .bind(&detail_json)
        .execute(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("insert_quality_audit: {e}")))?;
        Ok(())
    }

    async fn insert_merge_candidate(
        &self,
        atom_a: &str,
        atom_b: &str,
        reason: &str,
    ) -> Result<bool> {
        let res = sqlx::query(
            r#"
            INSERT INTO merge_candidates (atom_a, atom_b, reason)
            VALUES ($1,$2,$3)
            ON CONFLICT (atom_a, atom_b) DO NOTHING
            "#,
        )
        .bind(atom_a)
        .bind(atom_b)
        .bind(reason)
        .execute(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("insert_merge_candidate: {e}")))?;
        Ok(res.rows_affected() > 0)
    }

    async fn count_merge_candidates_pending(&self) -> Result<u64> {
        let (n,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM merge_candidates WHERE status = 'pending'")
                .fetch_one(&self.pool)
                .await
                .map_err(|e| KurultaiError::Store(format!("count_merge_candidates: {e}")))?;
        Ok(n as u64)
    }

    async fn list_near_dupe_candidates(&self, limit: usize) -> Result<Vec<KnowledgeAtom>> {
        let sql = format!(
            "SELECT {ATOM_SELECT} FROM knowledge_atoms
             WHERE (trust_lane = 'quarantine' OR indexed_at >= $1)
               AND superseded_at IS NULL
               AND NOT EXISTS (SELECT 1 FROM atom_pending_removal p
                               WHERE p.atom_id = knowledge_atoms.id)
             ORDER BY indexed_at DESC LIMIT $2"
        );
        let cutoff = (Utc::now() - chrono::Duration::days(1)).to_rfc3339();
        let rows = sqlx::query(&sql)
            .bind(cutoff)
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("list_near_dupe: {e}")))?;
        rows.iter().map(Self::atom_from_row).collect()
    }

    async fn touch_access(&self, id: &str) -> Result<()> {
        // Best effort, on the read path: skipped rather than waited for.
        let Ok(tx) = tokio::time::timeout(TOUCH_WAIT, self.pool.begin()).await else {
            return Ok(());
        };
        let mut tx = tx.map_err(|e| KurultaiError::Store(format!("touch_access: {e}")))?;
        // `SKIP LOCKED` covers row locks only. A table lock, or an `ALTER TABLE`
        // queued for one (every booting process migrates), needs a timeout.
        sqlx::query("SELECT set_config('lock_timeout', $1, true)")
            .bind(format!("{}ms", TOUCH_WAIT.as_millis()))
            .execute(&mut *tx)
            .await
            .map_err(|e| KurultaiError::Store(format!("touch_access timeout: {e}")))?;
        let touched = sqlx::query(
            "UPDATE knowledge_atoms SET last_accessed_at = $1 WHERE id IN
                 (SELECT id FROM knowledge_atoms WHERE id = $2 FOR UPDATE SKIP LOCKED)",
        )
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(&mut *tx)
        .await;
        match touched {
            Ok(_) => tx
                .commit()
                .await
                .map_err(|e| KurultaiError::Store(format!("touch_access commit: {e}"))),
            // lock_not_available
            Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("55P03") => Ok(()),
            Err(e) => Err(KurultaiError::Store(format!("touch_access: {e}"))),
        }
    }

    async fn count_by_tier(&self, policy: TierPolicy) -> Result<(u64, u64, u64)> {
        let sql = format!("SELECT {ATOM_SELECT} FROM knowledge_atoms WHERE trust_lane = 'trusted'");
        let rows = sqlx::query(&sql)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("count_by_tier: {e}")))?;
        let now = Utc::now();
        let mut hot = 0u64;
        let mut warm = 0u64;
        let mut cold = 0u64;
        for row in rows {
            let atom = Self::atom_from_row(&row)?;
            match classify_atom(&atom, now, &policy) {
                MemoryTier::Hot => hot += 1,
                MemoryTier::Warm => warm += 1,
                MemoryTier::Cold => cold += 1,
            }
        }
        Ok((hot, warm, cold))
    }

    async fn list_graph_nodes(
        &self,
        tier: Option<MemoryTier>,
        limit: usize,
        filter: SearchFilter,
        policy: TierPolicy,
    ) -> Result<Vec<GraphNode>> {
        let mut conditions: Vec<String> = Vec::new();
        let mut bind_idx = 2usize;
        if filter.trusted_only {
            conditions.push("trust_lane = 'trusted'".into());
        }
        if filter.source.is_some() {
            conditions.push(format!("source = ${bind_idx}"));
            bind_idx += 1;
        }
        if !filter.exclude_sources.is_empty() {
            let placeholders: Vec<String> = (0..filter.exclude_sources.len())
                .map(|i| format!("${}", bind_idx + i))
                .collect();
            conditions.push(format!("source NOT IN ({})", placeholders.join(", ")));
        }
        let where_sql = if conditions.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };
        let sql = format!(
            "SELECT {ATOM_SELECT} FROM knowledge_atoms {where_sql}
             ORDER BY last_accessed_at DESC LIMIT $1"
        );
        let fetch_cap = if tier.is_some() {
            (limit.saturating_mul(8)).max(limit).min(50_000)
        } else {
            limit.min(50_000)
        };
        let mut q = sqlx::query(&sql).bind(fetch_cap as i64);
        if let Some(ref s) = filter.source {
            q = q.bind(s);
        }
        for s in &filter.exclude_sources {
            q = q.bind(s);
        }
        let rows = q
            .fetch_all(&self.pool)
            .await
            .map_err(|e| KurultaiError::Store(format!("list_graph_nodes: {e}")))?;
        let now = Utc::now();
        let mut out = Vec::new();
        for row in rows {
            let atom = Self::atom_from_row(&row)?;
            if !filter.atom_visible(&atom) {
                continue;
            }
            let t = classify_atom(&atom, now, &policy);
            if let Some(want) = tier {
                if t != want {
                    continue;
                }
            }
            out.push(GraphNode::from_atom(&atom, t, t == MemoryTier::Hot));
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    async fn record_ingestion_start(
        &self,
        batch_id: &str,
        source: &str,
        file_path: &str,
    ) -> Result<i64> {
        let (id,): (i64,) = sqlx::query_as(
            "INSERT INTO ingestion_jobs (batch_id, source, file_path) VALUES ($1,$2,$3) RETURNING id",
        )
        .bind(batch_id)
        .bind(source)
        .bind(file_path)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("record_ingestion_start: {e}")))?;
        Ok(id)
    }

    async fn record_ingestion_finish(
        &self,
        job_id: i64,
        atoms_count: Option<i64>,
        error_message: Option<&str>,
    ) -> Result<()> {
        let status = if error_message.is_some() {
            "failed"
        } else {
            "completed"
        };
        sqlx::query(
            "UPDATE ingestion_jobs SET status = $1, atoms_count = $2, error_message = $3, completed_at = $4 WHERE id = $5",
        )
        .bind(status)
        .bind(atoms_count)
        .bind(error_message)
        .bind(Utc::now().to_rfc3339())
        .bind(job_id)
        .execute(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("record_ingestion_finish: {e}")))?;
        Ok(())
    }

    async fn list_pending_ingestion_jobs(&self) -> Result<Vec<IngestionJob>> {
        let rows = sqlx::query(
            "SELECT id, batch_id, source, file_path, status, atoms_count, error_message, created_at, completed_at
             FROM ingestion_jobs WHERE status = 'pending' ORDER BY id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("list_pending_ingestion_jobs: {e}")))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(IngestionJob {
                id: row.try_get::<i64, _>("id").unwrap_or(0),
                batch_id: row.try_get("batch_id").unwrap_or_default(),
                source: row.try_get("source").unwrap_or_default(),
                file_path: row.try_get("file_path").unwrap_or_default(),
                status: row.try_get("status").unwrap_or_default(),
                atoms_count: row.try_get("atoms_count").ok(),
                error_message: row.try_get("error_message").ok(),
                created_at: row.try_get("created_at").unwrap_or_default(),
                completed_at: row.try_get("completed_at").ok(),
            });
        }
        Ok(out)
    }

    fn has_ontology_tables(&self) -> bool {
        false
    }

    async fn upsert_ontology_entity(&self, _e: &OntologyEntity) -> Result<()> {
        Err(KurultaiError::Store("ontology not on hub store yet".into()))
    }

    async fn get_ontology_entity(&self, _id: &str) -> Result<Option<OntologyEntity>> {
        Err(KurultaiError::Store("ontology not on hub store yet".into()))
    }

    async fn list_ontology_entities(&self, _limit: usize) -> Result<Vec<OntologyEntity>> {
        Err(KurultaiError::Store("ontology not on hub store yet".into()))
    }

    async fn list_ontology_entities_by_kind(
        &self,
        _kind: &str,
        _limit: usize,
    ) -> Result<Vec<OntologyEntity>> {
        Err(KurultaiError::Store("ontology not on hub store yet".into()))
    }

    async fn ontology_instance_of_counts(
        &self,
    ) -> Result<std::collections::BTreeMap<String, usize>> {
        Err(KurultaiError::Store("ontology not on hub store yet".into()))
    }

    async fn list_ontology_instances_of_class(
        &self,
        _class_id: &str,
        _limit: usize,
    ) -> Result<Vec<OntologyEntity>> {
        Err(KurultaiError::Store("ontology not on hub store yet".into()))
    }

    async fn upsert_ontology_link(&self, _l: &OntologyLink) -> Result<()> {
        Err(KurultaiError::Store("ontology not on hub store yet".into()))
    }

    async fn list_ontology_links(&self, _endpoint: Option<&str>) -> Result<Vec<OntologyLink>> {
        Err(KurultaiError::Store("ontology not on hub store yet".into()))
    }

    async fn delete_ontology_entity(&self, _id: &str) -> Result<()> {
        Err(KurultaiError::Store("ontology not on hub store yet".into()))
    }

    async fn delete_ontology_link(&self, _id: &str) -> Result<()> {
        Err(KurultaiError::Store("ontology not on hub store yet".into()))
    }

    async fn insert_ontology_proposal(&self, _p: &OntologyProposal) -> Result<()> {
        Err(KurultaiError::Store("ontology not on hub store yet".into()))
    }

    async fn get_ontology_proposal(&self, _id: &str) -> Result<Option<OntologyProposal>> {
        Err(KurultaiError::Store("ontology not on hub store yet".into()))
    }

    async fn list_ontology_proposals(
        &self,
        _status: Option<&str>,
        _limit: usize,
    ) -> Result<Vec<OntologyProposal>> {
        Err(KurultaiError::Store("ontology not on hub store yet".into()))
    }

    async fn has_pending_link_proposal(
        &self,
        _from_id: &str,
        _rel: &str,
        _to_id: &str,
    ) -> Result<bool> {
        Err(KurultaiError::Store("ontology not on hub store yet".into()))
    }

    async fn decide_ontology_proposal(
        &self,
        _id: &str,
        _status: &str,
        _decided_by: &str,
        _decided_at: &str,
    ) -> Result<OntologyProposal> {
        Err(KurultaiError::Store("ontology not on hub store yet".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn sample_team(id: &str, title: &str, content: &str, emb: Option<Vec<f32>>) -> KnowledgeAtom {
        let mut atom = KnowledgeAtom {
            id: id.into(),
            source: "markdown".into(),
            source_id: format!("/{id}.md"),
            title: title.into(),
            summary: content.chars().take(80).collect(),
            content: content.into(),
            question: None,
            resolution: None,
            tags: vec!["test".into()],
            soft_labels: vec![],
            source_updated_at: Utc::now(),
            indexed_at: Utc::now(),
            embedding: emb,
            visibility: VisibilityScope::Team,
            ..Default::default()
        };
        atom.metadata.insert("team_id".into(), "team-test".into());
        atom
    }

    fn sample_scoped(
        id: &str,
        content: &str,
        visibility: VisibilityScope,
        team_id: Option<&str>,
    ) -> KnowledgeAtom {
        let mut atom = sample_team(id, id, content, None);
        atom.visibility = visibility;
        if let Some(team) = team_id {
            atom.metadata.insert("team_id".into(), team.into());
        }
        atom
    }

    async fn test_store() -> Option<PostgresStore> {
        match std::env::var("KURULTAI_TEST_DATABASE_URL") {
            Ok(url) if !url.is_empty() => Some(
                PostgresStore::connect(&url, 4)
                    .await
                    .expect("connect postgres"),
            ),
            _ if std::env::var("CI").is_ok() => {
                panic!(
                    "KURULTAI_TEST_DATABASE_URL must be set in CI for --features postgres tests"
                );
            }
            _ => None,
        }
    }

    /// A database of its own, for tests that change the schema.
    async fn own_database(shared: &PostgresStore) -> (String, String) {
        let name = format!("schema_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE DATABASE {name}"))
            .execute(&shared.pool)
            .await
            .unwrap();
        let base = std::env::var("KURULTAI_TEST_DATABASE_URL").unwrap();
        let (server, database) = base.rsplit_once('/').expect("database url");
        let params = database.find('?').map_or("", |i| &database[i..]);
        let url = format!("{server}/{name}{params}");
        (name, url)
    }

    async fn drop_database(shared: &PostgresStore, name: &str) {
        sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
            .execute(&shared.pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn ontology_batch_defaults_keep_hub_errors() {
        let Some(store) = test_store().await else {
            return;
        };
        let entity = OntologyEntity {
            id: "ent:batch-default".into(),
            kind: "instance".into(),
            name: "Batch Default".into(),
            atom_id: None,
            attributes: serde_json::json!({}),
        };
        let link = OntologyLink {
            id: "link:batch-default".into(),
            from_id: "ent:batch-default".into(),
            to_id: "ent:other".into(),
            rel: crate::types::OntologyLinkType::References,
            confidence: 1.0,
            status: "approved".into(),
            actor: "auto: extract".into(),
        };

        assert!(store.get_ontology_entities(&[]).await.unwrap().is_empty());
        assert!(store.upsert_ontology_entities(&[]).await.is_ok());
        for err in [
            store
                .get_ontology_entities(&["ent:batch-default".into()])
                .await
                .unwrap_err(),
            store
                .upsert_ontology_entities(std::slice::from_ref(&entity))
                .await
                .unwrap_err(),
            store
                .apply_ontology_graph_if_absent(std::slice::from_ref(&entity), &[link])
                .await
                .unwrap_err(),
        ] {
            assert!(err.to_string().contains("ontology not on hub store yet"));
        }
    }

    #[tokio::test]
    async fn sweep_skips_ontology_maintenance_without_tables() {
        let Some(shared) = test_store().await else {
            return;
        };
        let (name, url) = own_database(&shared).await;
        let store = PostgresStore::connect(&url, 4).await.unwrap();
        assert!(!store.has_ontology_tables());
        store
            .upsert(&sample_team("sweep-atom", "Sweep", "sweep body", None))
            .await
            .unwrap();

        let policy = crate::memory::TierPolicy::default();
        let dry = crate::sweep::run(&store, &policy, true, false)
            .await
            .unwrap();
        assert!(dry.dry_run);
        assert_eq!((dry.links_pruned, dry.entities_pruned), (0, 0));
        assert_eq!(dry.tiers.0 + dry.tiers.1 + dry.tiers.2, 1);

        let real = crate::sweep::run(&store, &policy, false, false)
            .await
            .unwrap();
        assert!(!real.dry_run);
        assert_eq!((real.links_pruned, real.entities_pruned), (0, 0));
        assert_eq!(real.tiers.0 + real.tiers.1 + real.tiers.2, 1);

        store.pool.close().await;
        drop_database(&shared, &name).await;
    }

    #[tokio::test]
    async fn duplicate_handling_matches_sqlite() {
        use crate::quality::dedupe_tests as scenarios;
        let Some(shared) = test_store().await else {
            return;
        };
        macro_rules! run {
            ($scenario:path $(, $arg:expr)*) => {{
                let (name, url) = own_database(&shared).await;
                let store = PostgresStore::connect(&url, 4).await.unwrap();
                let pool = store.pool.clone();
                $scenario(std::sync::Arc::new(store) $(, $arg)*).await;
                pool.close().await;
                drop_database(&shared, &name).await;
            }};
        }
        for leaving in ["a-twin", "b-twin"] {
            run!(scenarios::either_twin_survives, leaving, false);
            run!(scenarios::either_twin_survives, leaving, true);
        }
        for listing in [
            crate::connectors::Listing::Complete,
            crate::connectors::Listing::Partial,
        ] {
            run!(
                scenarios::stored_superseded_row_does_not_take_the_hash,
                listing
            );
        }
        run!(scenarios::rename_leaves_one_copy);
        run!(scenarios::pending_keeper_releases_its_copies);
        run!(scenarios::keeper_is_stable);
        run!(scenarios::rewritten_row_does_not_keep_its_age);
        run!(scenarios::duplicate_views_skip_pending_and_superseded);
        run!(scenarios::batch_keeper_is_a_visible_copy);
    }

    async fn run_all(pool: &PgPool, statements: &[&str]) {
        for sql in statements {
            sqlx::query(sql).execute(pool).await.unwrap();
        }
    }

    /// Record every DDL statement the database runs from here on.
    async fn record_ddl(pool: &PgPool) {
        run_all(
            pool,
            &[
                "CREATE TABLE ddl_log (tag TEXT)",
                "CREATE FUNCTION log_ddl() RETURNS event_trigger LANGUAGE plpgsql AS
                 $$ BEGIN INSERT INTO ddl_log VALUES (tg_tag); END $$",
                "CREATE EVENT TRIGGER log_ddl ON ddl_command_start EXECUTE FUNCTION log_ddl()",
            ],
        )
        .await;
    }

    async fn recorded_ddl(pool: &PgPool) -> Vec<String> {
        sqlx::query_scalar("SELECT tag FROM ddl_log")
            .fetch_all(pool)
            .await
            .unwrap()
    }

    async fn connect_all(url: &str) -> Result<()> {
        PostgresStore::connect(url, 4).await?;
        crate::hub::HubKeyStore::connect(url).await?;
        Ok(())
    }

    #[tokio::test]
    async fn connect_to_a_current_schema_runs_no_ddl_and_waits_for_no_writer() {
        let Some(shared) = test_store().await else {
            return;
        };
        let (name, url) = own_database(&shared).await;
        connect_all(&url).await.unwrap();
        let store = PostgresStore::connect(&url, 4).await.unwrap();
        record_ddl(&store.pool).await;

        let atom = sample_team("held", "Held", "body", Some(vec![1.0, 0.0, 0.0, 0.0]));
        let mut writer = store.pool.begin().await.unwrap();
        PostgresStore::upsert_in_tx(&mut writer, &atom, 4, None)
            .await
            .unwrap();
        for sql in [
            "UPDATE hub_api_keys SET role = role",
            "INSERT INTO hub_activity (at, agent_id, team_id, namespace, transport)
             VALUES ('now', 'a', 't', 'n', 'x')",
        ] {
            sqlx::query(sql).execute(&mut *writer).await.unwrap();
        }

        tokio::time::timeout(std::time::Duration::from_secs(4), connect_all(&url))
            .await
            .expect("connect waited on the writer")
            .unwrap();
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            sqlx::query("SELECT count(*) FROM knowledge_atoms, atoms_vec").execute(&store.pool),
        )
        .await
        .expect("read was blocked")
        .unwrap();
        writer.rollback().await.unwrap();
        assert_eq!(recorded_ddl(&store.pool).await, Vec::<String>::new());
        // The log does record DDL.
        run_all(&store.pool, &["CREATE TABLE probe (id INT)"]).await;
        assert_eq!(recorded_ddl(&store.pool).await, ["CREATE TABLE"]);

        store.pool.close().await;
        drop_database(&shared, &name).await;
    }

    #[tokio::test]
    async fn connect_adds_what_an_older_schema_lacks() {
        let Some(shared) = test_store().await else {
            return;
        };
        let (name, url) = own_database(&shared).await;
        // A fresh database gets the whole schema.
        connect_all(&url).await.unwrap();
        let store = PostgresStore::connect(&url, 4).await.unwrap();
        const SHAPE: &str = "SELECT table_name || '.' || column_name || ' ' ||
                 coalesce(column_default, '')
             FROM information_schema.columns WHERE table_schema = 'public'
             UNION ALL SELECT indexdef FROM pg_indexes WHERE schemaname = 'public'
             ORDER BY 1";
        let shape = || async {
            sqlx::query_scalar::<_, String>(SHAPE)
                .fetch_all(&store.pool)
                .await
                .unwrap()
        };
        let fresh = shape().await;
        for expected in [
            "atoms_vec.embed_input_hash",
            "atoms_vec.embed_model",
            "idx_hub_atoms_chunk",
            "idx_hub_atoms_fts",
            "idx_hub_api_keys_hash",
            "hub_api_keys.role 'viewer'::text",
            "(at DESC, id DESC)",
        ] {
            assert!(fresh.iter().any(|l| l.contains(expected)), "{expected}");
        }

        run_all(
            &store.pool,
            &[
                "ALTER TABLE atoms_vec DROP COLUMN embed_input_hash, DROP COLUMN embed_model",
                "ALTER TABLE knowledge_atoms DROP COLUMN superseded_by, DROP COLUMN search_tsv",
                "ALTER TABLE hub_api_keys DROP COLUMN role",
                "DROP INDEX idx_hub_activity_at",
                "CREATE INDEX idx_hub_activity_at ON hub_activity(at)",
            ],
        )
        .await;
        connect_all(&url).await.unwrap();
        assert_eq!(shape().await, fresh);

        store.pool.close().await;
        drop_database(&shared, &name).await;
    }

    #[tokio::test]
    async fn blocked_schema_setup_gives_up_and_releases_the_queue() {
        let Some(shared) = test_store().await else {
            return;
        };
        let (name, url) = own_database(&shared).await;
        let store = PostgresStore::connect(&url, 4).await.unwrap();
        run_all(
            &store.pool,
            &["ALTER TABLE atoms_vec DROP COLUMN embed_model"],
        )
        .await;

        let mut writer = store.pool.begin().await.unwrap();
        sqlx::query("LOCK TABLE atoms_vec IN ROW EXCLUSIVE MODE")
            .execute(&mut *writer)
            .await
            .unwrap();
        let err = tokio::time::timeout(
            std::time::Duration::from_secs(40),
            PostgresStore::connect(&url, 4),
        )
        .await
        .expect("setup waited without limit")
        .err()
        .expect("setup cannot alter a locked table")
        .to_string();
        assert!(err.contains("waited 5s for a lock"), "{err}");
        assert!(err.contains("3 times"), "{err}");
        // Nothing is left queued ahead of readers.
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            sqlx::query("SELECT count(*) FROM atoms_vec").execute(&store.pool),
        )
        .await
        .expect("read was blocked")
        .unwrap();
        writer.rollback().await.unwrap();
        PostgresStore::connect(&url, 4).await.unwrap();

        store.pool.close().await;
        drop_database(&shared, &name).await;
    }

    #[tokio::test]
    async fn blocked_schema_setup_succeeds_on_a_later_attempt() {
        let Some(shared) = test_store().await else {
            return;
        };
        let (name, url) = own_database(&shared).await;
        let store = PostgresStore::connect(&url, 4).await.unwrap();
        run_all(
            &store.pool,
            &["ALTER TABLE atoms_vec DROP COLUMN embed_model"],
        )
        .await;

        let mut writer = store.pool.begin().await.unwrap();
        sqlx::query("LOCK TABLE atoms_vec IN ROW EXCLUSIVE MODE")
            .execute(&mut *writer)
            .await
            .unwrap();
        let target = url.clone();
        let started = std::time::Instant::now();
        let booting = tokio::spawn(async move { PostgresStore::connect(&target, 4).await });
        // Hold on until the first attempt has queued and then given up.
        let queued = || async {
            sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE NOT granted
                    AND mode = 'AccessExclusiveLock'
                    AND relation = 'atoms_vec'::regclass)",
            )
            .fetch_one(&store.pool)
            .await
            .unwrap()
        };
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            for waiting in [true, false] {
                while queued().await != waiting {
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            }
        })
        .await
        .expect("first attempt never timed out");
        writer.rollback().await.unwrap();

        booting.await.unwrap().unwrap();
        assert!(started.elapsed() >= std::time::Duration::from_secs(5));
        store.pool.close().await;
        drop_database(&shared, &name).await;
    }

    #[tokio::test]
    async fn concurrent_setups_both_succeed_and_replace_the_old_index_once() {
        let Some(shared) = test_store().await else {
            return;
        };
        let (name, url) = own_database(&shared).await;
        connect_all(&url).await.unwrap();
        let store = PostgresStore::connect(&url, 4).await.unwrap();
        for _ in 0..3 {
            run_all(
                &store.pool,
                &[
                    "DROP EVENT TRIGGER IF EXISTS log_ddl",
                    "DROP FUNCTION IF EXISTS log_ddl",
                    "DROP TABLE IF EXISTS ddl_log",
                    "ALTER TABLE atoms_vec DROP COLUMN embed_model",
                    "ALTER TABLE hub_api_keys DROP COLUMN role",
                    "DROP INDEX idx_hub_activity_at",
                    "CREATE INDEX idx_hub_activity_at ON hub_activity(at)",
                ],
            )
            .await;
            record_ddl(&store.pool).await;

            let keys = || crate::hub::HubKeyStore::connect(&url);
            let (a, b, c, d) = tokio::join!(connect_all(&url), connect_all(&url), keys(), keys());
            a.unwrap();
            b.unwrap();
            c.unwrap();
            d.unwrap();

            let ddl = recorded_ddl(&store.pool).await;
            for tag in ["DROP INDEX", "CREATE INDEX"] {
                assert_eq!(
                    ddl.iter().filter(|t| *t == tag).count(),
                    1,
                    "{tag}: {ddl:?}"
                );
            }
        }
        store.pool.close().await;
        drop_database(&shared, &name).await;
    }

    #[tokio::test]
    async fn run_ddl_leaves_an_outer_transaction_open() {
        let Some(store) = test_store().await else {
            return;
        };
        let table = format!("nested_{}", uuid::Uuid::new_v4().simple());
        let mut tx = store.pool.begin().await.unwrap();
        run_ddl(&mut tx, &format!("CREATE TABLE {table} (id INT)"), "nested")
            .await
            .unwrap();
        tx.rollback().await.unwrap();
        let kept: bool = sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
            .bind(&table)
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert!(!kept, "run_ddl committed the outer transaction");
    }

    /// Two daemons booting together can both pass `IF NOT EXISTS`; the loser
    /// gets `duplicate_table` (42P07), which also covers indexes.
    #[tokio::test]
    async fn duplicate_relation_is_a_benign_catalog_race() {
        let Some(store) = test_store().await else {
            return;
        };
        let name = format!("race_{}", uuid::Uuid::new_v4().simple());
        let exec = |sql: String| {
            let pool = store.pool.clone();
            async move { sqlx::query(&sql).execute(&pool).await }
        };
        exec(format!("CREATE TABLE {name} (id INT)")).await.unwrap();
        exec(format!("CREATE INDEX {name}_idx ON {name}(id)"))
            .await
            .unwrap();
        let table = exec(format!("CREATE TABLE {name} (id INT)"))
            .await
            .unwrap_err();
        let index = exec(format!("CREATE INDEX {name}_idx ON {name}(id)"))
            .await
            .unwrap_err();
        let other = exec(format!("SELECT missing FROM {name}"))
            .await
            .unwrap_err();
        exec(format!("DROP TABLE {name}")).await.unwrap();
        assert!(is_benign_catalog_race(&table), "{table}");
        assert!(is_benign_catalog_race(&index), "{index}");
        assert!(!is_benign_catalog_race(&other), "{other}");
    }

    /// Uses a database of its own: the test drops and rebuilds an index.
    #[tokio::test]
    async fn unparseable_metadata_blocks_neither_open_nor_insert() {
        let Some(shared) = test_store().await else {
            return;
        };
        let name = format!("chunk_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE DATABASE {name}"))
            .execute(&shared.pool)
            .await
            .unwrap();
        let base = std::env::var("KURULTAI_TEST_DATABASE_URL").unwrap();
        let (server, database) = base.rsplit_once('/').expect("database url");
        let params = database.find('?').map_or("", |i| &database[i..]);
        let url = format!("{server}/{name}{params}");
        let store = PostgresStore::connect(&url, 4).await.unwrap();

        let chunk = |id: &str, note: &str| {
            let mut atom = sample_team(id, "Chunk", "body", None);
            atom.metadata.insert("rel_path".into(), "a.md".into());
            atom.metadata.insert("chunk_index".into(), "0".into());
            atom.metadata.insert("note".into(), note.into());
            atom
        };
        // A literal backslash-u0000 is valid jsonb; a NUL character is not.
        let good = chunk("good", "\\u0000");
        store.upsert(&chunk("nul", "a\0b")).await.unwrap();
        store.upsert(&good).await.unwrap();
        let found = store
            .get_by_chunk_meta_scoped(&good.source, "a.md", 0, &SearchFilter::default())
            .await
            .unwrap();
        assert_eq!(found.map(|a| a.id), Some("good".to_string()));

        // Reopening builds the index over the NUL row already stored.
        let exec = |sql: &'static str| sqlx::query(sql).execute(&store.pool);
        exec("DROP INDEX idx_hub_atoms_chunk").await.unwrap();
        PostgresStore::connect(&url, 4).await.unwrap();
        let indexed: bool =
            sqlx::query_scalar("SELECT to_regclass('idx_hub_atoms_chunk') IS NOT NULL")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert!(indexed);

        // Metadata that is not JSON at all costs the index, not the store.
        exec("DROP INDEX idx_hub_atoms_chunk").await.unwrap();
        exec("UPDATE knowledge_atoms SET metadata_json = '' WHERE id = 'nul'")
            .await
            .unwrap();
        PostgresStore::connect(&url, 4).await.unwrap();

        store.pool.close().await;
        sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
            .execute(&shared.pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn mark_superseded_waits_for_a_running_pending_mark() {
        let Some(store) = test_store().await else {
            return;
        };
        let run = uuid::Uuid::new_v4().simple().to_string();
        let (old, new) = (format!("old-{run}"), format!("new-{run}"));
        for id in [&old, &new] {
            store.upsert(&sample_team(id, id, id, None)).await.unwrap();
        }
        // What `mark_pending_removal` holds before it commits.
        let mut tx = store.pool.begin().await.unwrap();
        sqlx::query(PENDING_LOCK).execute(&mut *tx).await.unwrap();
        sqlx::query(
            "INSERT INTO atom_pending_removal (atom_id, first_missing_at, scans)
             VALUES ($1, '2026-01-01T00:00:00+00:00', 1)",
        )
        .bind(&new)
        .execute(&mut *tx)
        .await
        .unwrap();
        let targets = [old.clone()];
        let (marked, ()) = tokio::join!(store.mark_superseded(&targets, &new, Utc::now()), async {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            tx.commit().await.unwrap();
        });
        assert_eq!(marked.unwrap(), 0);
        for id in [&old, &new] {
            store.delete_atom(id).await.unwrap();
        }
    }

    #[tokio::test]
    async fn project_filter_skips_unparseable_metadata_without_failing() {
        let Some(store) = test_store().await else {
            return;
        };
        let run = uuid::Uuid::new_v4().simple().to_string();
        let project = format!("proj-{run}");
        let row = |id: String, note: &str| {
            let mut atom = sample_team(&id, "Scoped", &run, Some(vec![1.0, 0.0, 0.0, 0.0]));
            atom.metadata.insert("project_id".into(), project.clone());
            atom.metadata.insert("note".into(), note.into());
            atom
        };
        let good = format!("good-{run}");
        let nul = format!("nul-{run}");
        store.upsert(&row(nul.clone(), "a\0b")).await.unwrap();
        store.upsert(&row(good.clone(), "ab")).await.unwrap();

        let ids = |hits: Vec<(String, f64)>| hits.into_iter().map(|h| h.0).collect::<Vec<_>>();
        let scoped = |p: &str| SearchFilter {
            project: Some(p.into()),
            ..Default::default()
        };
        let fts = store.fts_search_ids(&run, 10, scoped(&project)).await;
        assert_eq!(ids(fts.unwrap()), vec![good.clone()]);
        let vector = store
            .vector_search_ids(&[1.0, 0.0, 0.0, 0.0], 10, scoped(&project))
            .await;
        assert_eq!(ids(vector.unwrap()), vec![good.clone()]);

        // An unreadable row is in no project, not in the default one.
        let fallback = store
            .fts_search_ids(&run, 10, scoped(DEFAULT_PROJECT))
            .await;
        assert!(fallback.unwrap().is_empty());

        // Without a project filter it is still searchable.
        let all = store
            .fts_search_ids(&run, 10, SearchFilter::default())
            .await;
        assert_eq!(all.unwrap().len(), 2);

        store.delete_atom(&nul).await.unwrap();
        store.delete_atom(&good).await.unwrap();
    }

    #[tokio::test]
    async fn unknown_agent_key_hash_is_none_not_an_error() {
        let Some(store) = test_store().await else {
            return;
        };
        let found = store.resolve_agent_by_key_hash("unknown").await.unwrap();
        assert!(found.is_none());
    }

    #[tokio::test]
    async fn personal_upsert_is_rejected_and_writes_nothing() {
        let Some(store) = test_store().await else {
            return;
        };
        let pid = format!("p-ae4-{}", uuid::Uuid::new_v4());
        let mut personal = sample_team(&pid, "Personal", "must not land in hub", None);
        personal.visibility = VisibilityScope::Personal;
        let err = store.upsert(&personal).await.unwrap_err();
        assert!(
            err.to_string().contains("AE4") || err.to_string().contains("personal"),
            "{err}"
        );
        assert!(store.get(&pid).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn team_round_trip_fts_and_vector() {
        let Some(store) = test_store().await else {
            return;
        };
        let id = format!("hub-{}", uuid::Uuid::new_v4());
        let atom = sample_team(
            &id,
            "Hub welcome",
            "unique-hub-fts-token shared notes",
            Some(vec![0.1, 0.2, 0.3, 0.4]),
        );
        store.upsert(&atom).await.unwrap();
        let loaded = store.get(&id).await.unwrap().unwrap();
        assert_eq!(loaded.visibility, VisibilityScope::Team);
        assert_eq!(loaded.title, "Hub welcome");

        let fts = store
            .fts_search("unique-hub-fts-token", 10, SearchFilter::default())
            .await
            .unwrap();
        assert!(
            fts.iter().any(|(a, _)| a.id == id),
            "fts missed atom: {:?}",
            fts.iter().map(|(a, _)| &a.id).collect::<Vec<_>>()
        );

        let knn = store
            .vector_search(&[0.1, 0.2, 0.3, 0.4], 5, SearchFilter::default())
            .await
            .unwrap();
        assert!(knn.iter().any(|(a, _)| a.id == id));

        store.delete_atom(&id).await.unwrap();
    }

    #[tokio::test]
    async fn zero_vector_not_indexed() {
        let Some(store) = test_store().await else {
            return;
        };
        let id = format!("hub-zero-{}", uuid::Uuid::new_v4());
        let atom = sample_team(&id, "Zero vec", "zero vector body text", Some(vec![0.0; 4]));
        store.upsert(&atom).await.unwrap();
        assert!(!store
            .has_fresh_embedding(
                &id,
                &sha256_hex(&atom.content),
                &sha256_hex(&crate::embed::embed_input(&atom))
            )
            .await
            .unwrap());
        store.delete_atom(&id).await.unwrap();
    }

    #[tokio::test]
    async fn company_round_trip() {
        let Some(store) = test_store().await else {
            return;
        };
        let id = format!("hub-co-{}", uuid::Uuid::new_v4());
        let mut atom = sample_team(&id, "Company memo", "company-wide shared atom", None);
        atom.visibility = VisibilityScope::Company;
        store.upsert(&atom).await.unwrap();
        let loaded = store.get(&id).await.unwrap().unwrap();
        assert_eq!(loaded.visibility, VisibilityScope::Company);
        store.delete_atom(&id).await.unwrap();
    }

    #[tokio::test]
    async fn trusted_only_skips_quarantine_fts() {
        let Some(store) = test_store().await else {
            return;
        };
        let id = format!("hub-q-{}", uuid::Uuid::new_v4());
        let mut atom = sample_team(
            &id,
            "Quarantine secret",
            "quarantine-fts-token must not leak",
            None,
        );
        atom.trust_lane = TrustLane::Quarantine;
        store.upsert(&atom).await.unwrap();
        let trusted = store
            .fts_search("quarantine-fts-token", 10, SearchFilter::default())
            .await
            .unwrap();
        assert!(!trusted.iter().any(|(a, _)| a.id == id));
        let all = store
            .fts_search("quarantine-fts-token", 10, SearchFilter::trusted(false))
            .await
            .unwrap();
        assert!(all.iter().any(|(a, _)| a.id == id));
        store.delete_atom(&id).await.unwrap();
    }

    #[tokio::test]
    async fn delete_source_removes_atoms() {
        let Some(store) = test_store().await else {
            return;
        };
        let src = format!("src-{}", uuid::Uuid::new_v4());
        let id = format!("hub-src-{}", uuid::Uuid::new_v4());
        let mut atom = sample_team(&id, "Source atom", "delete-source body", None);
        atom.source = src.clone();
        store.upsert(&atom).await.unwrap();
        store.delete_source(&src).await.unwrap();
        assert!(store.get(&id).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn upsert_changed_leaves_identical_rows_unwritten() {
        let Some(store) = test_store().await else {
            return;
        };
        let src = format!("changed-{}", uuid::Uuid::new_v4());
        let mut atom = sample_team(
            &format!("{src}:a"),
            "Same",
            "body",
            Some(vec![1.0, 0.0, 0.0, 0.0]),
        );
        atom.source = src.clone();
        store.upsert(&atom).await.unwrap();
        let version = || async {
            let (xmin,): (String,) =
                sqlx::query_as("SELECT xmin::text FROM knowledge_atoms WHERE id = $1")
                    .bind(&atom.id)
                    .fetch_one(&store.pool)
                    .await
                    .unwrap();
            xmin
        };
        let first = version().await;
        let mut same = atom.clone();
        same.embedding = None;
        let written = store
            .upsert_changed(std::slice::from_ref(&same))
            .await
            .unwrap();
        assert!(written.is_empty());
        assert_eq!(version().await, first);
        same.tags.push("more".into());
        let written = store
            .upsert_changed(std::slice::from_ref(&same))
            .await
            .unwrap();
        assert_eq!(written, vec![atom.id.clone()]);
        assert_ne!(version().await, first);
        assert!(store.get(&atom.id).await.unwrap().unwrap().tags.len() == atom.tags.len() + 1);

        // A vector made from other input is dropped, as an upsert drops it.
        store.upsert(&atom).await.unwrap();
        sqlx::query("UPDATE atoms_vec SET embed_input_hash = 'older' WHERE atom_id = $1")
            .bind(&atom.id)
            .execute(&store.pool)
            .await
            .unwrap();
        let mut same = atom.clone();
        same.embedding = None;
        let written = store
            .upsert_changed(std::slice::from_ref(&same))
            .await
            .unwrap();
        assert_eq!(written, vec![atom.id.clone()]);
        let (vectors,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM atoms_vec WHERE atom_id = $1")
                .bind(&atom.id)
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(vectors, 0);

        // A row with no content hash gets it back.
        sqlx::query("UPDATE knowledge_atoms SET content_hash = '' WHERE id = $1")
            .bind(&atom.id)
            .execute(&store.pool)
            .await
            .unwrap();
        let written = store
            .upsert_changed(std::slice::from_ref(&same))
            .await
            .unwrap();
        assert_eq!(written, vec![atom.id.clone()]);
        let (hash,): (String,) =
            sqlx::query_as("SELECT content_hash FROM knowledge_atoms WHERE id = $1")
                .bind(&atom.id)
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(hash, sha256_hex(&atom.content));
        store.delete_source(&src).await.unwrap();
    }

    #[tokio::test]
    async fn scan_cursor_round_trips() {
        let Some(store) = test_store().await else {
            return;
        };
        let source = format!("cursor-{}", uuid::Uuid::new_v4());
        assert_eq!(store.scan_cursor(&source).await.unwrap(), None);
        store.record_scan_cursor(&source, "one").await.unwrap();
        assert_eq!(
            store.scan_cursor(&source).await.unwrap().as_deref(),
            Some("one")
        );
        store.record_scan_cursor(&source, "two").await.unwrap();
        assert_eq!(
            store.scan_cursor(&source).await.unwrap().as_deref(),
            Some("two")
        );
        assert_eq!(store.scan_processor_scope(&source).await.unwrap(), None);
        store
            .record_scan_processor_scope(&source, "dense@4")
            .await
            .unwrap();
        assert_eq!(
            store
                .scan_processor_scope(&source)
                .await
                .unwrap()
                .as_deref(),
            Some("dense@4")
        );
        sqlx::query("DELETE FROM store_meta WHERE key = $1")
            .bind(crate::store::scan_cursor_key(&source))
            .execute(&store.pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn replace_source_leaves_identical_rows_and_locked_touches_alone() {
        let Some(store) = test_store().await else {
            return;
        };
        let src = format!("swap-{}", uuid::Uuid::new_v4());
        let mut atom = sample_team(
            &format!("{src}:a"),
            "Swap",
            "body",
            Some(vec![1.0, 0.0, 0.0, 0.0]),
        );
        atom.source = src.clone();
        let atoms = [atom.clone()];
        let replacement = || Replacement {
            atoms: &atoms,
            scan_started: Utc::now(),
            supersedes: &[],
            retain: None,
        };
        let version = || async {
            let (xmin,): (String,) =
                sqlx::query_as("SELECT xmin::text FROM knowledge_atoms WHERE id = $1")
                    .bind(&atom.id)
                    .fetch_one(&store.pool)
                    .await
                    .unwrap();
            xmin
        };
        store.replace_source(&src, &replacement()).await.unwrap();
        let first = version().await;
        store.replace_source(&src, &replacement()).await.unwrap();
        assert_eq!(version().await, first);

        let mut tx = store.pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM knowledge_atoms WHERE id = $1 FOR UPDATE")
            .bind(&atom.id)
            .execute(&mut *tx)
            .await
            .unwrap();
        let touch = || async {
            tokio::time::timeout(
                std::time::Duration::from_secs(2),
                store.touch_access(&atom.id),
            )
            .await
            .expect("touch waited on a lock")
            .unwrap()
        };
        touch().await;

        // Schema work waits for `tx`, and every later writer of the table
        // queues behind it.
        let pool = store.pool.clone();
        let altering = tokio::spawn(async move {
            sqlx::query("ALTER TABLE knowledge_atoms ADD COLUMN IF NOT EXISTS superseded_by TEXT")
                .execute(&pool)
                .await
        });
        let queued = || async {
            let (waiting,): (bool,) = sqlx::query_as(
                "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE NOT granted
                    AND mode = 'AccessExclusiveLock'
                    AND relation = 'knowledge_atoms'::regclass)",
            )
            .fetch_one(&store.pool)
            .await
            .unwrap();
            waiting
        };
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            while !queued().await {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("ALTER never queued for the table");
        touch().await;

        tx.rollback().await.unwrap();
        altering.await.unwrap().unwrap();
        store.delete_source(&src).await.unwrap();
    }

    /// A hub write that commits while a replacement is under way survives it.
    #[tokio::test]
    async fn replace_source_keeps_writes_committed_while_it_waits() {
        let Some(store) = test_store().await else {
            return;
        };
        let src = format!("race-{}", uuid::Uuid::new_v4());
        let atom = |name: &str, content: &str| {
            let mut atom = sample_team(&format!("{src}:{name}"), name, content, None);
            atom.source = src.clone();
            atom
        };
        store.upsert(&atom("edited", "old")).await.unwrap();
        store.upsert(&atom("unlisted", "old")).await.unwrap();
        let scanned = [atom("edited", "scanned"), atom("added", "scanned")];
        let scan_started = Utc::now();

        // Another writer updates two rows and adds one, and has not committed.
        let mut other = store.pool.begin().await.unwrap();
        for name in ["edited", "unlisted", "added"] {
            let mut theirs = atom(name, "theirs");
            theirs.indexed_at = Utc::now();
            PostgresStore::upsert_in_tx(&mut other, &theirs, 4, None)
                .await
                .unwrap();
        }

        let replacement = Replacement {
            atoms: &scanned,
            scan_started,
            supersedes: &[],
            retain: None,
        };
        let (swapped, ()) = tokio::join!(store.replace_source(&src, &replacement), async {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            other.commit().await.unwrap();
        });
        swapped.unwrap();

        for name in ["edited", "unlisted", "added"] {
            let kept = store.get(&atom(name, "").id).await.unwrap();
            assert_eq!(kept.map(|a| a.content).as_deref(), Some("theirs"), "{name}");
        }
        store.delete_source(&src).await.unwrap();
    }

    #[tokio::test]
    async fn apply_auto_merge_keeps_survivor_and_drops_loser() {
        let Some(store) = test_store().await else {
            return;
        };
        let survivor_id = format!("hub-surv-{}", uuid::Uuid::new_v4());
        let loser_id = format!("hub-lose-{}", uuid::Uuid::new_v4());
        let survivor = sample_team(&survivor_id, "Survivor", "keep this atom", None);
        let loser = sample_team(&loser_id, "Loser", "drop this atom", None);
        store.upsert(&survivor).await.unwrap();
        store.upsert(&loser).await.unwrap();
        store
            .apply_auto_merge(&survivor, &loser_id, &serde_json::json!({"reason": "test"}))
            .await
            .unwrap();
        assert!(store.get(&survivor_id).await.unwrap().is_some());
        assert!(store.get(&loser_id).await.unwrap().is_none());
        store.delete_atom(&survivor_id).await.unwrap();
    }

    #[tokio::test]
    async fn hash_skip_preserves_vector_when_embedding_omitted() {
        let Some(store) = test_store().await else {
            return;
        };
        let id = format!("hub-hash-{}", uuid::Uuid::new_v4());
        let mut atom = sample_team(
            &id,
            "Hash skip",
            "stable hub content",
            Some(vec![0.5, 0.5, 0.5, 0.5]),
        );
        store.upsert(&atom).await.unwrap();
        let hash = sha256_hex(&atom.content);
        assert!(store
            .has_fresh_embedding(&id, &hash, &sha256_hex(&crate::embed::embed_input(&atom)))
            .await
            .unwrap());
        atom.embedding = None;
        store.upsert(&atom).await.unwrap();
        assert!(store
            .has_fresh_embedding(&id, &hash, &sha256_hex(&crate::embed::embed_input(&atom)))
            .await
            .unwrap());
        store.delete_atom(&id).await.unwrap();
    }

    #[tokio::test]
    async fn open_hub_store_connects_when_flag_and_url_set() {
        let Some(_) = test_store().await else {
            return;
        };
        let url = std::env::var("KURULTAI_TEST_DATABASE_URL").unwrap();
        let _guard = crate::testutil::EnvGuard::set("KURULTAI_FEATURE_HUB", "1");
        let store = crate::store::open_hub_store(&url, 4)
            .await
            .expect("open hub");
        assert!(store.count().await.is_ok());
    }

    #[tokio::test]
    async fn ingestion_job_round_trip() {
        let Some(store) = test_store().await else {
            return;
        };
        let batch = format!("batch-{}", uuid::Uuid::new_v4());
        let id = store
            .record_ingestion_start(&batch, "markdown", "/tmp/x.md")
            .await
            .unwrap();
        let pending = store.list_pending_ingestion_jobs().await.unwrap();
        assert!(pending.iter().any(|j| j.id == id));
        store
            .record_ingestion_finish(id, Some(1), None)
            .await
            .unwrap();
        let pending = store.list_pending_ingestion_jobs().await.unwrap();
        assert!(!pending.iter().any(|j| j.id == id));
    }

    #[tokio::test]
    async fn scoped_lookups_return_the_callers_row_when_teams_share_keys() {
        let Some(store) = test_store().await else {
            return;
        };
        let run = uuid::Uuid::new_v4();
        let shared = format!("shared-{run}/README.md");
        for team in ["sales", "eng"] {
            let id = format!("{team}-{run}");
            let mut atom = sample_scoped(&id, "chunk", VisibilityScope::Team, Some(team));
            atom.source_id = shared.clone();
            atom.metadata.insert("rel_path".into(), shared.clone());
            atom.metadata.insert("chunk_index".into(), "0".into());
            store.upsert(&atom).await.unwrap();
        }
        let source = sample_team("probe", "Probe", "probe", None).source;
        for team in ["eng", "sales"] {
            let filter = SearchFilter::default().with_hub_team(Some(team));
            let want = format!("{team}-{run}");
            let cited = store
                .get_by_source_id_scoped(&source, &shared, &filter)
                .await
                .unwrap();
            assert_eq!(cited.map(|a| a.id), Some(want.clone()));
            let chunk = store
                .get_by_chunk_meta_scoped(&source, &shared, 0, &filter)
                .await
                .unwrap();
            assert_eq!(chunk.map(|a| a.id), Some(want));
        }
        for team in ["eng", "sales"] {
            store.delete_atom(&format!("{team}-{run}")).await.unwrap();
        }
    }

    #[tokio::test]
    async fn chunk_neighbors_respect_team_scope_when_teams_share_keys() {
        let Some(store) = test_store().await else {
            return;
        };
        let run = uuid::Uuid::new_v4();
        let shared = format!("shared-{run}/README.md");
        for team in ["sales", "eng"] {
            for chunk_index in 0..=2 {
                let id = format!("{team}-{run}-{chunk_index}");
                let mut atom = sample_scoped(&id, "chunk", VisibilityScope::Team, Some(team));
                atom.metadata.insert("rel_path".into(), shared.clone());
                atom.metadata
                    .insert("chunk_index".into(), chunk_index.to_string());
                store.upsert(&atom).await.unwrap();
            }
        }
        let filter = SearchFilter::default().with_hub_team(Some("eng"));
        let requests = [
            ChunkNeighborRequest {
                atom_id: "hit-1".into(),
                source: "markdown".into(),
                rel_path: shared.clone(),
                chunk_index: 0,
                direction: ChunkNeighborDirection::Prev,
            },
            ChunkNeighborRequest {
                atom_id: "hit-1".into(),
                source: "markdown".into(),
                rel_path: shared.clone(),
                chunk_index: 2,
                direction: ChunkNeighborDirection::Next,
            },
        ];
        let got = store.get_chunk_neighbors(&requests, &filter).await.unwrap();
        assert_eq!(got.len(), 2);
        let prev = got
            .get(&("hit-1".into(), ChunkNeighborDirection::Prev))
            .expect("eng prev neighbor");
        assert_eq!(prev.id, format!("eng-{run}-0"));
        let next = got
            .get(&("hit-1".into(), ChunkNeighborDirection::Next))
            .expect("eng next neighbor");
        assert_eq!(next.id, format!("eng-{run}-2"));
        assert!(!got
            .values()
            .any(|atom| atom.id.starts_with(&format!("sales-{run}"))));
        assert!(store
            .get_chunk_neighbors(&[], &filter)
            .await
            .unwrap()
            .is_empty());
        for team in ["eng", "sales"] {
            for chunk_index in 0..=2 {
                store
                    .delete_atom(&format!("{team}-{run}-{chunk_index}"))
                    .await
                    .unwrap();
            }
        }
    }

    #[tokio::test]
    async fn hub_team_filter_ae5_isolates_team_atoms() {
        let Some(store) = test_store().await else {
            return;
        };
        let token = format!("ae5-token-{}", uuid::Uuid::new_v4());
        let eng_id = format!("eng-{}", uuid::Uuid::new_v4());
        let sales_id = format!("sales-{}", uuid::Uuid::new_v4());
        let company_id = format!("company-{}", uuid::Uuid::new_v4());

        store
            .upsert(&sample_scoped(
                &eng_id,
                &format!("{token} engineering notes"),
                VisibilityScope::Team,
                Some("eng"),
            ))
            .await
            .unwrap();
        store
            .upsert(&sample_scoped(
                &sales_id,
                &format!("{token} sales notes"),
                VisibilityScope::Team,
                Some("sales"),
            ))
            .await
            .unwrap();
        store
            .upsert(&sample_scoped(
                &company_id,
                &format!("{token} company wide"),
                VisibilityScope::Company,
                None,
            ))
            .await
            .unwrap();

        let filter = SearchFilter::default().with_hub_team(Some("eng"));
        let hits = store.fts_search(&token, 10, filter).await.unwrap();
        let ids: Vec<_> = hits.iter().map(|(a, _)| a.id.as_str()).collect();
        assert!(ids.contains(&eng_id.as_str()), "eng team atom visible");
        assert!(ids.contains(&company_id.as_str()), "company atom visible");
        assert!(
            !ids.contains(&sales_id.as_str()),
            "sales team atom must not leak to eng caller (AE5)"
        );

        store.delete_atom(&eng_id).await.unwrap();
        store.delete_atom(&sales_id).await.unwrap();
        store.delete_atom(&company_id).await.unwrap();
    }
}
