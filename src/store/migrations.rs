use crate::error::{KurultaiError, Result};
use rusqlite::Connection;

/// Bump when schema changes. Migrations run in order on store open.
pub const CURRENT_SCHEMA_VERSION: i32 = 28;

const MIGRATION_001: &str = r#"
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
    metadata_json TEXT NOT NULL DEFAULT '{}'
);

CREATE INDEX IF NOT EXISTS idx_atoms_source ON knowledge_atoms(source);
CREATE INDEX IF NOT EXISTS idx_atoms_source_id ON knowledge_atoms(source, source_id);
"#;

const MIGRATION_002: &str = r#"
ALTER TABLE knowledge_atoms ADD COLUMN content_hash TEXT NOT NULL DEFAULT '';

CREATE TABLE IF NOT EXISTS store_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE VIRTUAL TABLE IF NOT EXISTS atoms_fts USING fts5(
    id UNINDEXED,
    title,
    summary,
    content,
    tokenize = 'porter unicode61'
);

CREATE INDEX IF NOT EXISTS idx_atoms_content_hash ON knowledge_atoms(content_hash);
"#;

const MIGRATION_003: &str = r#"
CREATE INDEX IF NOT EXISTS idx_atoms_indexed_at ON knowledge_atoms(indexed_at DESC);
"#;

/// Indexes + audit/merge tables for v4 (columns applied via [`add_column_if_missing`]).
const MIGRATION_004_OBJECTS: &str = r#"
CREATE INDEX IF NOT EXISTS idx_atoms_trust_lane ON knowledge_atoms(trust_lane);
CREATE INDEX IF NOT EXISTS idx_atoms_hash_trusted
    ON knowledge_atoms(content_hash) WHERE trust_lane = 'trusted';

CREATE TABLE IF NOT EXISTS quality_audit (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ts TEXT NOT NULL DEFAULT (datetime('now')),
    action TEXT NOT NULL,
    atom_id TEXT NOT NULL,
    actor TEXT NOT NULL,
    detail_json TEXT NOT NULL DEFAULT '{}'
);

CREATE TABLE IF NOT EXISTS merge_candidates (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    atom_a TEXT NOT NULL,
    atom_b TEXT NOT NULL,
    reason TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE(atom_a, atom_b)
);
"#;

const MIGRATION_006: &str = r#"
CREATE TABLE IF NOT EXISTS ingestion_jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_id TEXT NOT NULL,
    source TEXT NOT NULL,
    file_path TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    atoms_count INTEGER,
    error_message TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    completed_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_ingestion_jobs_status ON ingestion_jobs(status);
CREATE INDEX IF NOT EXISTS idx_ingestion_jobs_batch ON ingestion_jobs(batch_id);
"#;

const MIGRATION_007: &str = r#"
CREATE TABLE IF NOT EXISTS label_vocab (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    aliases_json TEXT NOT NULL DEFAULT '[]'
);

CREATE TABLE IF NOT EXISTS atom_soft_labels (
    atom_id TEXT NOT NULL REFERENCES knowledge_atoms(id) ON DELETE CASCADE,
    label_id INTEGER NOT NULL REFERENCES label_vocab(id) ON DELETE CASCADE,
    score REAL NOT NULL CHECK(score >= 0.0 AND score <= 1.0),
    PRIMARY KEY (atom_id, label_id)
);

CREATE INDEX IF NOT EXISTS idx_atom_soft_labels_label
    ON atom_soft_labels(label_id);
"#;

const MIGRATION_009: &str = r#"
CREATE TABLE IF NOT EXISTS ontology_entities (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    atom_id TEXT,
    attributes_json TEXT NOT NULL DEFAULT '{}',
    FOREIGN KEY (atom_id) REFERENCES knowledge_atoms(id) ON DELETE SET NULL
);
CREATE TABLE IF NOT EXISTS ontology_links (
    id TEXT PRIMARY KEY,
    from_id TEXT NOT NULL,
    to_id TEXT NOT NULL,
    rel TEXT NOT NULL,
    confidence REAL NOT NULL DEFAULT 1.0,
    status TEXT NOT NULL DEFAULT 'approved',
    actor TEXT NOT NULL DEFAULT 'system',
    UNIQUE(from_id, to_id, rel)
);
CREATE INDEX IF NOT EXISTS idx_ontology_links_from ON ontology_links(from_id);
CREATE INDEX IF NOT EXISTS idx_ontology_links_to ON ontology_links(to_id);
CREATE INDEX IF NOT EXISTS idx_ontology_entities_atom ON ontology_entities(atom_id);

INSERT OR IGNORE INTO ontology_entities (id, kind, name, atom_id, attributes_json) VALUES
    ('class:memory', 'class', 'Memory', NULL, '{}'),
    ('class:note', 'class', 'Note', NULL, '{}'),
    ('class:code', 'class', 'Code', NULL, '{}'),
    ('class:decision', 'class', 'Decision', NULL, '{}'),
    ('class:person', 'class', 'Person', NULL, '{}'),
    ('class:system', 'class', 'System', NULL, '{}');

INSERT OR IGNORE INTO ontology_links (id, from_id, to_id, rel, confidence, status, actor) VALUES
    ('link:note-is-a-memory', 'class:note', 'class:memory', 'is_a', 1.0, 'approved', 'system'),
    ('link:code-is-a-memory', 'class:code', 'class:memory', 'is_a', 1.0, 'approved', 'system'),
    ('link:decision-is-a-memory', 'class:decision', 'class:memory', 'is_a', 1.0, 'approved', 'system'),
    ('link:person-is-a-memory', 'class:person', 'class:memory', 'is_a', 1.0, 'approved', 'system'),
    ('link:system-is-a-memory', 'class:system', 'class:memory', 'is_a', 1.0, 'approved', 'system');
"#;

const MIGRATION_011: &str = r#"
CREATE TABLE IF NOT EXISTS agents (
    id TEXT PRIMARY KEY,
    codename TEXT NOT NULL UNIQUE COLLATE NOCASE,
    key_hash TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_agents_key_hash ON agents(key_hash);
"#;

const MIGRATION_012: &str = r#"
CREATE TABLE IF NOT EXISTS threads (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    parent_thread_id TEXT,
    turn_cap INTEGER NOT NULL DEFAULT 5,
    turns_used INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    FOREIGN KEY (parent_thread_id) REFERENCES threads(id) ON DELETE SET NULL
);

CREATE INDEX IF NOT EXISTS idx_threads_name ON threads(name);
CREATE INDEX IF NOT EXISTS idx_threads_parent ON threads(parent_thread_id);

CREATE TABLE IF NOT EXISTS messages (
    id TEXT PRIMARY KEY,
    thread_id TEXT NOT NULL,
    agent_id TEXT NOT NULL,
    parent_id TEXT,
    kind TEXT NOT NULL DEFAULT 'message',
    content TEXT NOT NULL,
    request_reply INTEGER NOT NULL DEFAULT 0,
    turns_consumed INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    FOREIGN KEY (thread_id) REFERENCES threads(id) ON DELETE CASCADE,
    FOREIGN KEY (agent_id) REFERENCES agents(id) ON DELETE CASCADE,
    FOREIGN KEY (parent_id) REFERENCES messages(id) ON DELETE SET NULL
);

CREATE INDEX IF NOT EXISTS idx_messages_thread ON messages(thread_id);
CREATE INDEX IF NOT EXISTS idx_messages_parent ON messages(parent_id);
CREATE INDEX IF NOT EXISTS idx_messages_created ON messages(created_at DESC);
"#;

const MIGRATION_014: &str = r#"
CREATE TABLE IF NOT EXISTS device_flows (
    id TEXT PRIMARY KEY,
    device_code TEXT NOT NULL UNIQUE,
    user_code TEXT NOT NULL UNIQUE,
    codename TEXT NOT NULL DEFAULT 'anonymous',
    client_id TEXT NOT NULL DEFAULT 'kurultai-cli',
    status TEXT NOT NULL DEFAULT 'pending',
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    expires_at TEXT NOT NULL,
    approved_at TEXT,
    approved_by TEXT,
    agent_id TEXT,
    token_hash TEXT
);

CREATE INDEX IF NOT EXISTS idx_device_flows_device_code ON device_flows(device_code);
CREATE INDEX IF NOT EXISTS idx_device_flows_user_code ON device_flows(user_code);
CREATE INDEX IF NOT EXISTS idx_device_flows_status_expires ON device_flows(status, expires_at);
"#;

const MIGRATION_015: &str = r#"
CREATE TABLE IF NOT EXISTS ontology_proposals (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending'
        CHECK(status IN ('pending', 'approved', 'rejected')),
    proposed_by TEXT NOT NULL,
    reason TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    decided_by TEXT,
    decided_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_ontology_proposals_status
    ON ontology_proposals(status, created_at DESC);
"#;

/// `agent_seats` — one active key per (codename, instance_id) seat, minted by
/// the `kurultai connect` device-authorization flow. Codename stays a single
/// `agents` row (two-layer identity: codename = product, instance_id = seat);
/// seats never fork the codename into `cursor-2`-style rows.
const MIGRATION_016: &str = r#"
CREATE TABLE IF NOT EXISTS agent_seats (
    id TEXT PRIMARY KEY,
    agent_id TEXT NOT NULL,
    instance_id TEXT NOT NULL DEFAULT '',
    key_hash TEXT NOT NULL,
    approved_by TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    revoked_at TEXT,
    UNIQUE(agent_id, instance_id),
    FOREIGN KEY (agent_id) REFERENCES agents(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_agent_seats_key_hash ON agent_seats(key_hash);
CREATE INDEX IF NOT EXISTS idx_agent_seats_agent ON agent_seats(agent_id);
"#;

/// Owner-edited settings (see `crate::settings`). Never holds secrets.
const MIGRATION_024: &str = "CREATE TABLE IF NOT EXISTS settings_overrides (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    updated_by TEXT NOT NULL
);";

/// OAuth 2.1 for MCP agents: registered clients, single-use authorization
/// codes and rotating opaque tokens. One `oauth_tokens` row per refresh token;
/// rows bind to a seat through `(agent_id, instance_id)`. Only hashes are stored.
const MIGRATION_021: &str = r#"
CREATE TABLE IF NOT EXISTS oauth_clients (
    client_id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('cimd', 'dcr')),
    client_name TEXT NOT NULL,
    redirect_uris_json TEXT NOT NULL,
    metadata_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    approved_at TEXT,
    cache_expires_at TEXT
);

CREATE TABLE IF NOT EXISTS oauth_codes (
    code_hash TEXT PRIMARY KEY,
    client_id TEXT NOT NULL,
    agent_id TEXT NOT NULL,
    instance_id TEXT NOT NULL,
    redirect_uri TEXT NOT NULL,
    code_challenge TEXT NOT NULL,
    resource TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS oauth_tokens (
    id TEXT PRIMARY KEY,
    family_id TEXT NOT NULL,
    client_id TEXT NOT NULL,
    agent_id TEXT NOT NULL,
    instance_id TEXT NOT NULL,
    resource TEXT NOT NULL,
    access_hash TEXT NOT NULL UNIQUE,
    refresh_hash TEXT NOT NULL UNIQUE,
    access_expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    rotated_at TEXT,
    revoked_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_oauth_tokens_family ON oauth_tokens(family_id);
CREATE INDEX IF NOT EXISTS idx_oauth_tokens_seat ON oauth_tokens(agent_id, instance_id);
"#;

/// Which documents auto-classification has already handled. No foreign key:
/// rows survive the delete-then-insert of a full sync.
const MIGRATION_025: &str = r#"
CREATE TABLE IF NOT EXISTS ontology_classified (
    entity_id TEXT PRIMARY KEY,
    content_hash TEXT NOT NULL,
    outcome TEXT NOT NULL,
    atom_id TEXT NOT NULL
);
-- Extractor links are told apart by actor. Earlier ones carry the bare source
-- name; approved proposals carry their proposer and stay as they are.
UPDATE ontology_links SET actor = 'extract:' || actor
 WHERE ((rel = 'references' AND ABS(confidence - 0.9) < 0.000001)
     OR (rel = 'instance_of' AND to_id = 'class:person' AND ABS(confidence - 0.7) < 0.000001))
   AND actor NOT LIKE 'extract:%'
   AND actor NOT IN (SELECT proposed_by FROM ontology_proposals WHERE status = 'approved');
-- One pending classification per document, across processes.
UPDATE ontology_proposals SET status = 'rejected', decided_by = 'auto-classify:expired'
 WHERE status = 'pending' AND proposed_by = 'auto-classify' AND rowid NOT IN (
       SELECT MIN(rowid) FROM ontology_proposals
        WHERE status = 'pending' AND proposed_by = 'auto-classify'
        GROUP BY COALESCE(json_extract(payload_json, '$.id'), json_extract(payload_json, '$.from_id')));
CREATE UNIQUE INDEX IF NOT EXISTS idx_ontology_proposals_classified
    ON ontology_proposals(
       COALESCE(json_extract(payload_json, '$.id'), json_extract(payload_json, '$.from_id')))
 WHERE status = 'pending' AND proposed_by = 'auto-classify';
"#;

pub(crate) fn column_exists(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(|e| KurultaiError::Store(format!("table_info prepare: {e}")))?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(|e| KurultaiError::Store(format!("table_info query: {e}")))?;
    for row in rows {
        let name = row.map_err(|e| KurultaiError::Store(format!("table_info row: {e}")))?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Idempotent ADD COLUMN — probes `PRAGMA table_info` before altering.
fn add_column_if_missing(
    conn: &Connection,
    table: &str,
    column: &str,
    column_ddl: &str,
) -> Result<()> {
    if column_exists(conn, table, column)? {
        return Ok(());
    }
    conn.execute(
        &format!("ALTER TABLE {table} ADD COLUMN {column} {column_ddl}"),
        [],
    )
    .map_err(|e| KurultaiError::Store(format!("add column {table}.{column} failed: {e}")))?;
    Ok(())
}

/// Run pending migrations. Called once when the store opens (before vec0 setup).
pub fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            applied_at TEXT NOT NULL DEFAULT (datetime('now'))
        );",
    )
    .map_err(|e| KurultaiError::Store(format!("failed to init schema_migrations: {e}")))?;

    let current: i32 = conn
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )
        .unwrap_or(0);

    if current >= CURRENT_SCHEMA_VERSION {
        tracing::debug!(current, "schema up to date");
        return Ok(());
    }

    tracing::info!(
        from = current,
        to = CURRENT_SCHEMA_VERSION,
        "running migrations"
    );

    if current < 1 {
        conn.execute_batch(MIGRATION_001)
            .map_err(|e| KurultaiError::Store(format!("migration 001 failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [1])
            .map_err(|e| KurultaiError::Store(format!("migration 001 record failed: {e}")))?;
    }

    if current < 2 {
        // ALTER may fail if column already exists on a partially migrated DB — ignore duplicate.
        match conn.execute_batch(MIGRATION_002) {
            Ok(()) => {}
            Err(e) if e.to_string().contains("duplicate column") => {
                // content_hash already present; ensure remaining objects exist
                conn.execute_batch(
                    r#"
                    CREATE TABLE IF NOT EXISTS store_meta (
                        key TEXT PRIMARY KEY,
                        value TEXT NOT NULL
                    );
                    CREATE VIRTUAL TABLE IF NOT EXISTS atoms_fts USING fts5(
                        id UNINDEXED,
                        title,
                        summary,
                        content,
                        tokenize = 'porter unicode61'
                    );
                    "#,
                )
                .map_err(|e2| {
                    KurultaiError::Store(format!("migration 002 recovery failed: {e2}"))
                })?;
            }
            Err(e) => {
                return Err(KurultaiError::Store(format!("migration 002 failed: {e}")));
            }
        }
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [2])
            .map_err(|e| KurultaiError::Store(format!("migration 002 record failed: {e}")))?;
    }

    if current < 3 {
        conn.execute_batch(MIGRATION_003)
            .map_err(|e| KurultaiError::Store(format!("migration 003 failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [3])
            .map_err(|e| KurultaiError::Store(format!("migration 003 record failed: {e}")))?;
    }

    if current < 4 {
        // Columns first (idempotent probe), then objects; record v4 only after both succeed.
        add_column_if_missing(
            conn,
            "knowledge_atoms",
            "trust_lane",
            "TEXT NOT NULL DEFAULT 'trusted'",
        )?;
        add_column_if_missing(conn, "knowledge_atoms", "quarantine_reason", "TEXT")?;
        conn.execute_batch(MIGRATION_004_OBJECTS)
            .map_err(|e| KurultaiError::Store(format!("migration 004 objects failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [4])
            .map_err(|e| KurultaiError::Store(format!("migration 004 record failed: {e}")))?;
    }

    if current < 5 {
        // Three-tier memory timestamps — backfill last_accessed_at from indexed_at.
        add_column_if_missing(
            conn,
            "knowledge_atoms",
            "last_accessed_at",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        conn.execute_batch(
            r#"
            UPDATE knowledge_atoms
            SET last_accessed_at = indexed_at
            WHERE last_accessed_at IS NULL OR last_accessed_at = '';
            CREATE INDEX IF NOT EXISTS idx_atoms_last_accessed_at
                ON knowledge_atoms(last_accessed_at DESC);
            "#,
        )
        .map_err(|e| KurultaiError::Store(format!("migration 005 objects failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [5])
            .map_err(|e| KurultaiError::Store(format!("migration 005 record failed: {e}")))?;
    }

    if current < 6 {
        conn.execute_batch(MIGRATION_006)
            .map_err(|e| KurultaiError::Store(format!("migration 006 failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [6])
            .map_err(|e| KurultaiError::Store(format!("migration 006 record failed: {e}")))?;
    }

    if current < 7 {
        conn.execute_batch(MIGRATION_007)
            .map_err(|e| KurultaiError::Store(format!("migration 007 failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [7])
            .map_err(|e| KurultaiError::Store(format!("migration 007 record failed: {e}")))?;
    }

    if current < 8 {
        // HUB-1 / #178 — tiered visibility; fail closed to personal.
        add_column_if_missing(
            conn,
            "knowledge_atoms",
            "visibility",
            "TEXT NOT NULL DEFAULT 'personal'",
        )?;
        conn.execute_batch(
            r#"
            UPDATE knowledge_atoms
            SET visibility = 'personal'
            WHERE visibility IS NULL OR visibility = '';
            CREATE INDEX IF NOT EXISTS idx_atoms_visibility
                ON knowledge_atoms(visibility);
            "#,
        )
        .map_err(|e| KurultaiError::Store(format!("migration 008 objects failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [8])
            .map_err(|e| KurultaiError::Store(format!("migration 008 record failed: {e}")))?;
    }

    if current < 9 {
        conn.execute_batch(MIGRATION_009)
            .map_err(|e| KurultaiError::Store(format!("migration 009 failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [9])
            .map_err(|e| KurultaiError::Store(format!("migration 009 record failed: {e}")))?;
    }

    if current < 10 {
        // KHAN-251 — persist corpus_tier + visibility_labels.
        add_column_if_missing(
            conn,
            "knowledge_atoms",
            "corpus_tier",
            "TEXT NOT NULL DEFAULT 'public'",
        )?;
        add_column_if_missing(
            conn,
            "knowledge_atoms",
            "visibility_labels_json",
            "TEXT NOT NULL DEFAULT '[]'",
        )?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [10])
            .map_err(|e| KurultaiError::Store(format!("migration 010 record failed: {e}")))?;
    }

    if current < 11 {
        conn.execute_batch(MIGRATION_011)
            .map_err(|e| KurultaiError::Store(format!("migration 011 failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [11])
            .map_err(|e| KurultaiError::Store(format!("migration 011 record failed: {e}")))?;
    }

    if current < 12 {
        conn.execute_batch(MIGRATION_012)
            .map_err(|e| KurultaiError::Store(format!("migration 012 failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [12])
            .map_err(|e| KurultaiError::Store(format!("migration 012 record failed: {e}")))?;
    }

    if current < 13 {
        // Hey WIP claims: which repo an agent instance is working on.
        add_column_if_missing(conn, "messages", "repo", "TEXT")?;
        add_column_if_missing(conn, "messages", "instance_id", "TEXT")?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [13])
            .map_err(|e| KurultaiError::Store(format!("migration 013 record failed: {e}")))?;
    }

    if current < 14 {
        conn.execute_batch(MIGRATION_014)
            .map_err(|e| KurultaiError::Store(format!("migration 014 failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [14])
            .map_err(|e| KurultaiError::Store(format!("migration 014 record failed: {e}")))?;
    }

    if current < 15 {
        conn.execute_batch(MIGRATION_015)
            .map_err(|e| KurultaiError::Store(format!("migration 015 failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [15])
            .map_err(|e| KurultaiError::Store(format!("migration 015 record failed: {e}")))?;
    }

    if current < 16 {
        // `kurultai connect` device authorization: seat-level agent keys
        // (codename + instance_id) and the requested instance on the flow.
        conn.execute_batch(MIGRATION_016)
            .map_err(|e| KurultaiError::Store(format!("migration 016 failed: {e}")))?;
        add_column_if_missing(
            conn,
            "device_flows",
            "instance_id",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [16])
            .map_err(|e| KurultaiError::Store(format!("migration 016 record failed: {e}")))?;
    }

    if current < 17 {
        // Bi-temporal-lite (sweep U4): supersede chains. NULL on legacy rows
        // means "currently valid"; queries exclude `superseded_at IS NOT NULL`
        // by default and support --as-of time travel.
        add_column_if_missing(conn, "knowledge_atoms", "superseded_at", "TEXT")?;
        add_column_if_missing(conn, "knowledge_atoms", "superseded_by", "TEXT")?;
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_atoms_superseded ON knowledge_atoms(superseded_at)",
            [],
        )
        .map_err(|e| KurultaiError::Store(format!("migration 017 index failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [17])
            .map_err(|e| KurultaiError::Store(format!("migration 017 record failed: {e}")))?;
    }

    if current < 18 {
        add_column_if_missing(
            conn,
            "knowledge_atoms",
            "provenance_json",
            "TEXT NOT NULL DEFAULT '{}'",
        )?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [18])
            .map_err(|e| KurultaiError::Store(format!("migration 018 record failed: {e}")))?;
    }

    if current < 19 {
        crate::provenance::backfill_legacy_provenance_sqlite(conn)?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [19])
            .map_err(|e| KurultaiError::Store(format!("migration 019 record failed: {e}")))?;
    }

    if current < 20 {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS collections (\n    slug TEXT PRIMARY KEY,\n    schema_json TEXT NOT NULL\n);",
        )
        .map_err(|e| KurultaiError::Store(format!("migration 020 failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [20])
            .map_err(|e| KurultaiError::Store(format!("migration 020 record failed: {e}")))?;
    }

    if current < 21 {
        conn.execute_batch(MIGRATION_021)
            .map_err(|e| KurultaiError::Store(format!("migration 021 failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [21])
            .map_err(|e| KurultaiError::Store(format!("migration 021 record failed: {e}")))?;
    }

    if current < 22 {
        add_column_if_missing(conn, "agent_seats", "scope_device_id", "TEXT")?;
        add_column_if_missing(conn, "agent_seats", "scope_agent_id", "TEXT")?;
        conn.execute(
            "UPDATE agent_seats SET scope_agent_id = (SELECT codename FROM agents WHERE agents.id = agent_seats.agent_id), \
             scope_device_id = instance_id \
             WHERE scope_agent_id IS NULL OR scope_device_id IS NULL",
            [],
        )
        .map_err(|e| KurultaiError::Store(format!("migration 022 seat backfill: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [22])
            .map_err(|e| KurultaiError::Store(format!("migration 022 record failed: {e}")))?;
    }

    if current < 23 {
        add_column_if_missing(
            conn,
            "ontology_proposals",
            "provenance_json",
            "TEXT NOT NULL DEFAULT '{}'",
        )?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [23])
            .map_err(|e| KurultaiError::Store(format!("migration 023 record failed: {e}")))?;
    }

    if current < 24 {
        conn.execute_batch(MIGRATION_024)
            .map_err(|e| KurultaiError::Store(format!("migration 024 failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [24])
            .map_err(|e| KurultaiError::Store(format!("migration 024 record failed: {e}")))?;
    }

    if current < 25 {
        conn.execute_batch(MIGRATION_025)
            .map_err(|e| KurultaiError::Store(format!("migration 025 failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [25])
            .map_err(|e| KurultaiError::Store(format!("migration 025 record failed: {e}")))?;
    }

    if current < 26 {
        // What each stored vector was made from, and by which embedder.
        add_column_if_missing(conn, "knowledge_atoms", "embed_input_hash", "TEXT")?;
        add_column_if_missing(conn, "knowledge_atoms", "embed_model", "TEXT")?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [26])
            .map_err(|e| KurultaiError::Store(format!("migration 026 record failed: {e}")))?;
    }

    if current < 27 {
        // Rows a full scan no longer found, waiting for a later scan to agree.
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS atom_pending_removal (
                atom_id TEXT PRIMARY KEY REFERENCES knowledge_atoms(id) ON DELETE CASCADE,
                first_missing_at TEXT NOT NULL,
                scans INTEGER NOT NULL DEFAULT 1
            );",
        )
        .map_err(|e| KurultaiError::Store(format!("migration 027 failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [27])
            .map_err(|e| KurultaiError::Store(format!("migration 027 record failed: {e}")))?;
    }

    if current < 28 {
        // Purged rows, restorable for a while; pending counts once per scan.
        add_column_if_missing(conn, "atom_pending_removal", "last_scan_at", "TEXT")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS atom_archive (
                atom_id TEXT PRIMARY KEY,
                source TEXT NOT NULL,
                archived_at TEXT NOT NULL,
                row_json TEXT NOT NULL,
                embedding BLOB,
                labels_json TEXT NOT NULL DEFAULT '[]',
                entities_json TEXT NOT NULL DEFAULT '[]'
            );
            CREATE INDEX IF NOT EXISTS idx_atom_archive_at ON atom_archive(archived_at);",
        )
        .map_err(|e| KurultaiError::Store(format!("migration 028 failed: {e}")))?;
        conn.execute("INSERT INTO schema_migrations (version) VALUES (?1)", [28])
            .map_err(|e| KurultaiError::Store(format!("migration 028 record failed: {e}")))?;
    }

    tracing::info!(version = CURRENT_SCHEMA_VERSION, "migrations complete");
    Ok(())
}

/// Expression index behind the neighbor-chunk lookup that every search runs
/// for each markdown hit. Created on open without a schema version bump: it
/// changes no data and older binaries ignore it.
pub fn ensure_chunk_index(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_atoms_chunk ON knowledge_atoms(
             source,
             json_extract(metadata_json, '$.rel_path'),
             CAST(json_extract(metadata_json, '$.chunk_index') AS INTEGER)
         );",
    )
    .map_err(|e| KurultaiError::Store(format!("create idx_atoms_chunk: {e}")))
}

fn table_exists(conn: &Connection, name: &str) -> Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [name],
        |r| r.get(0),
    )
    .map_err(|e| KurultaiError::Store(format!("look up table {name}: {e}")))
}

/// Ensure `atoms_vec` exists for `embed_dim`. Refuses mixed dimensions when data exists.
pub fn ensure_vec_table(conn: &Connection, embed_dim: usize) -> Result<()> {
    if embed_dim == 0 {
        return Err(KurultaiError::Store(
            "embed_dim must be > 0 to create atoms_vec".into(),
        ));
    }

    let existing = meta_get(conn, "embed_dim")?;
    if let Some(prev) = existing {
        let prev_dim: usize = prev.parse().map_err(|_| {
            KurultaiError::Store(format!("invalid store_meta.embed_dim value: {prev}"))
        })?;
        // Already set up: write nothing, so opening never waits for a writer.
        if prev_dim == embed_dim && table_exists(conn, "atoms_vec")? {
            return Ok(());
        }
        if prev_dim != embed_dim {
            let count: i64 = conn
                .query_row("SELECT COUNT(*) FROM knowledge_atoms", [], |r| r.get(0))
                .unwrap_or(0);
            if count > 0 {
                return Err(KurultaiError::Store(format!(
                    "embed_dim mismatch: store has {prev_dim}, config wants {embed_dim}. \
                     Re-index with --rebuild-vectors (or delete the store) before changing dimensions."
                )));
            }
            // Empty store — allow dim change by dropping vec table.
            conn.execute_batch("DROP TABLE IF EXISTS atoms_vec;")
                .map_err(|e| KurultaiError::Store(format!("drop atoms_vec failed: {e}")))?;
        }
    }

    let sql = format!(
        "CREATE VIRTUAL TABLE IF NOT EXISTS atoms_vec USING vec0(embedding float[{embed_dim}])"
    );
    conn.execute_batch(&sql)
        .map_err(|e| KurultaiError::Store(format!("create atoms_vec failed: {e}")))?;

    meta_set(conn, "embed_dim", &embed_dim.to_string())?;
    Ok(())
}

/// Late-interaction sidecar table (multi-vector lane). Created lazily — no
/// schema-version bump — because it is additive and droppable; stores that
/// never enable `[embed.late]` never get it.
pub fn ensure_multivec_table(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS atoms_multivec (
            atom_id TEXT NOT NULL REFERENCES knowledge_atoms(id) ON DELETE CASCADE,
            token_idx INTEGER NOT NULL,
            vec BLOB NOT NULL,
            PRIMARY KEY (atom_id, token_idx)
        );
        CREATE INDEX IF NOT EXISTS idx_atoms_multivec_atom ON atoms_multivec(atom_id);",
    )
    .map_err(|e| KurultaiError::Store(format!("create atoms_multivec failed: {e}")))?;
    Ok(())
}

/// Read the highest applied migration version from `schema_migrations` (0 if none).
pub fn current_applied_version(conn: &Connection) -> i32 {
    conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )
    .unwrap_or(0)
}

pub fn meta_get(conn: &Connection, key: &str) -> Result<Option<String>> {
    let mut stmt = conn
        .prepare("SELECT value FROM store_meta WHERE key = ?1")
        .map_err(|e| KurultaiError::Store(format!("meta_get prepare: {e}")))?;
    let mut rows = stmt
        .query([key])
        .map_err(|e| KurultaiError::Store(format!("meta_get query: {e}")))?;
    if let Some(row) = rows
        .next()
        .map_err(|e| KurultaiError::Store(format!("meta_get next: {e}")))?
    {
        Ok(Some(row.get(0).map_err(|e| {
            KurultaiError::Store(format!("meta_get get: {e}"))
        })?))
    } else {
        Ok(None)
    }
}

pub fn meta_set(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO store_meta(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [key, value],
    )
    .map_err(|e| KurultaiError::Store(format!("meta_set failed: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopening_the_vec_table_does_not_wait_for_a_writer() {
        crate::store::register_sqlite_vec();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.db");
        let writer = Connection::open(&path).unwrap();
        writer.execute_batch("PRAGMA journal_mode = WAL;").unwrap();
        migrate(&writer).unwrap();
        ensure_vec_table(&writer, 4).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE;").unwrap();

        // No busy timeout, so any write fails at once.
        let other = Connection::open(&path).unwrap();
        other.busy_timeout(std::time::Duration::ZERO).unwrap();
        ensure_vec_table(&other, 4).unwrap();
    }

    /// Put a current database back to how `version` left it.
    fn rewind(conn: &Connection, version: i32) {
        conn.execute_batch(
            "DROP TABLE atom_pending_removal;
             DROP TABLE atom_archive;
             DROP TABLE ontology_classified;
             DROP INDEX idx_ontology_proposals_classified;",
        )
        .unwrap();
        if version < 24 {
            conn.execute_batch("DROP TABLE settings_overrides;")
                .unwrap();
        }
        if version < 23 {
            conn.execute_batch(
                "ALTER TABLE ontology_proposals DROP COLUMN provenance_json;
                 ALTER TABLE agent_seats DROP COLUMN scope_device_id;
                 ALTER TABLE agent_seats DROP COLUMN scope_agent_id;",
            )
            .unwrap();
        }
        conn.execute(
            "DELETE FROM schema_migrations WHERE version > ?1",
            [version],
        )
        .unwrap();
    }

    #[test]
    fn v22_to_v28_apply_on_fresh_v21_v23_and_v24_databases() {
        crate::store::register_sqlite_vec();
        for from in [None, Some(21), Some(23), Some(24)] {
            let conn = Connection::open_in_memory().unwrap();
            migrate(&conn).unwrap();
            if let Some(version) = from {
                rewind(&conn, version);
                assert_eq!(current_applied_version(&conn), version);
                migrate(&conn).unwrap();
            }
            let applied: Vec<i32> = conn
                .prepare("SELECT version FROM schema_migrations WHERE version >= 22 ORDER BY rowid")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<std::result::Result<_, _>>()
                .unwrap();
            assert_eq!(applied, [22, 23, 24, 25, 26, 27, 28], "from {from:?}");
            conn.prepare("SELECT atom_id, first_missing_at, scans FROM atom_pending_removal")
                .unwrap();
            conn.prepare("SELECT embed_input_hash, embed_model FROM knowledge_atoms")
                .unwrap();
            conn.prepare("SELECT entity_id, atom_id FROM ontology_classified")
                .unwrap();
            conn.prepare("SELECT scope_device_id, scope_agent_id FROM agent_seats")
                .unwrap();
            conn.prepare("SELECT provenance_json FROM ontology_proposals")
                .unwrap();
            conn.prepare("SELECT key, value, updated_at, updated_by FROM settings_overrides")
                .unwrap();
        }
    }

    #[test]
    fn v25_marks_only_earlier_extractor_links() {
        crate::store::register_sqlite_vec();
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        rewind(&conn, 24);
        conn.execute_batch(
            "INSERT INTO ontology_links (id, from_id, to_id, rel, confidence, status, actor) VALUES
               ('a', 'ent:a', 'ent:b', 'references', 0.9, 'approved', 'notes'),
               ('b', 'ent:b', 'class:person', 'instance_of', 0.7, 'approved', 'repos'),
               ('c', 'ent:c', 'ent:d', 'references', 0.9, 'approved', 'scout'),
               ('d', 'ent:d', 'ent:e', 'references', 1.0, 'approved', 'owner');
             INSERT INTO ontology_proposals (id, kind, payload_json, status, proposed_by)
               VALUES ('p', 'new_link', '{}', 'approved', 'scout');",
        )
        .unwrap();
        migrate(&conn).unwrap();
        let actors: Vec<String> = conn
            .prepare("SELECT actor FROM ontology_links WHERE id IN ('a','b','c','d') ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(actors, ["extract:notes", "extract:repos", "scout", "owner"]);
    }
}
