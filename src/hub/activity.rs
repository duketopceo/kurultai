//! Append-only hub write activity log (HUB-4).

use crate::error::{KurultaiError, Result};
use crate::store::postgres::{ensure_ddl, lock_schema_setup, run_ddl, unlock_schema_setup, Schema};
use chrono::Utc;
use sqlx::{PgPool, Row};

#[derive(Debug, Clone, serde::Serialize)]
pub struct HubActivityEntry {
    pub id: i64,
    pub at: String,
    pub agent_id: String,
    pub team_id: String,
    pub namespace: String,
    pub transport: String,
    pub reason: Option<String>,
    pub atom_id: Option<String>,
}

const STALE_INDEX: &str = "EXISTS (SELECT 1 FROM pg_index
     WHERE indexrelid = to_regclass('idx_hub_activity_at')
       AND pg_get_indexdef(indexrelid) NOT LIKE '%(at DESC, id DESC)')";

pub struct HubActivityStore {
    pool: PgPool,
}

impl HubActivityStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn migrate(pool: &PgPool) -> Result<()> {
        let mut conn = pool
            .acquire()
            .await
            .map_err(|e| KurultaiError::Store(format!("hub activity acquire: {e}")))?;
        lock_schema_setup(&mut conn).await?;
        let result = Self::migrate_conn(&mut conn).await;
        unlock_schema_setup(&mut conn).await;
        result
    }

    pub async fn migrate_conn(conn: &mut sqlx::postgres::PgConnection) -> Result<()> {
        ensure_ddl(
            conn,
            Schema::Table("hub_activity"),
            r#"
            CREATE TABLE IF NOT EXISTS hub_activity (
                id BIGSERIAL PRIMARY KEY,
                at TEXT NOT NULL,
                agent_id TEXT NOT NULL,
                team_id TEXT NOT NULL,
                namespace TEXT NOT NULL,
                transport TEXT NOT NULL,
                reason TEXT,
                atom_id TEXT
            )
            "#,
            "hub_activity ddl",
        )
        .await?;

        // An earlier release built this index ascending, under the same name.
        let stale: bool = sqlx::query_scalar(&format!("SELECT {STALE_INDEX}"))
            .fetch_one(&mut *conn)
            .await
            .map_err(|e| KurultaiError::Store(format!("hub_activity idx lookup: {e}")))?;
        if stale {
            // One statement, so the check, drop and rebuild share a transaction.
            let replace = format!(
                "DO $$ BEGIN IF {STALE_INDEX} THEN
                     DROP INDEX idx_hub_activity_at;
                     CREATE INDEX idx_hub_activity_at ON hub_activity(at DESC, id DESC);
                 END IF; END $$"
            );
            run_ddl(conn, &replace, "hub_activity replace old idx").await?;
        }
        ensure_ddl(
            conn,
            Schema::Index("hub_activity", "idx_hub_activity_at"),
            "CREATE INDEX IF NOT EXISTS idx_hub_activity_at ON hub_activity(at DESC, id DESC)",
            "hub_activity idx",
        )
        .await
    }

    pub async fn append(
        &self,
        agent_id: &str,
        team_id: &str,
        namespace: &str,
        transport: &str,
        reason: Option<&str>,
        atom_id: Option<&str>,
    ) -> Result<()> {
        if let Some(r) = reason {
            if r.chars().count() > 200 {
                return Err(KurultaiError::config(
                    "activity reason must be at most 200 characters",
                ));
            }
        }
        let at = Utc::now().to_rfc3339();
        sqlx::query(
            r#"
            INSERT INTO hub_activity (at, agent_id, team_id, namespace, transport, reason, atom_id)
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            "#,
        )
        .bind(&at)
        .bind(agent_id)
        .bind(team_id)
        .bind(namespace)
        .bind(transport)
        .bind(reason)
        .bind(atom_id)
        .execute(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("hub activity append: {e}")))?;
        Ok(())
    }

    pub async fn list(&self, limit: usize) -> Result<Vec<HubActivityEntry>> {
        self.list_scoped(None, limit).await
    }

    /// Activity limited to one team (`Some`), or every team (`None`, operator CLI).
    pub async fn list_scoped(
        &self,
        team_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<HubActivityEntry>> {
        let rows = sqlx::query(
            "SELECT id, at, agent_id, team_id, namespace, transport, reason, atom_id
             FROM hub_activity
             WHERE ($2::text IS NULL OR team_id = $2)
             ORDER BY at DESC, id DESC LIMIT $1",
        )
        .bind(limit as i64)
        .bind(team_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| KurultaiError::Store(format!("hub activity list: {e}")))?;

        rows.iter()
            .map(|row| {
                Ok(HubActivityEntry {
                    id: row
                        .try_get("id")
                        .map_err(|e| KurultaiError::Store(e.to_string()))?,
                    at: row
                        .try_get("at")
                        .map_err(|e| KurultaiError::Store(e.to_string()))?,
                    agent_id: row
                        .try_get("agent_id")
                        .map_err(|e| KurultaiError::Store(e.to_string()))?,
                    team_id: row
                        .try_get("team_id")
                        .map_err(|e| KurultaiError::Store(e.to_string()))?,
                    namespace: row
                        .try_get("namespace")
                        .map_err(|e| KurultaiError::Store(e.to_string()))?,
                    transport: row
                        .try_get("transport")
                        .map_err(|e| KurultaiError::Store(e.to_string()))?,
                    reason: row.try_get("reason").ok(),
                    atom_id: row.try_get("atom_id").ok(),
                })
            })
            .collect()
    }
}

#[cfg(all(test, feature = "postgres"))]
mod tests {
    use super::*;
    use crate::hub::HubKeyStore;

    #[tokio::test]
    async fn list_scoped_returns_only_the_requested_team() {
        let Ok(url) = std::env::var("KURULTAI_TEST_DATABASE_URL") else {
            assert!(
                std::env::var("CI").is_err(),
                "KURULTAI_TEST_DATABASE_URL must be set in CI for hub activity tests"
            );
            return;
        };
        let keys = HubKeyStore::connect(&url).await.unwrap();
        let store = HubActivityStore::new(keys.pool().clone());
        let run = uuid::Uuid::new_v4().simple().to_string();
        let (mine, theirs) = (format!("mine-{run}"), format!("theirs-{run}"));
        for team in [&mine, &theirs] {
            store
                .append("agent", team, "remember", "http", None, None)
                .await
                .unwrap();
        }
        let scoped = store.list_scoped(Some(&mine), 500).await.unwrap();
        assert_eq!(scoped.len(), 1, "{scoped:?}");
        assert_eq!(scoped[0].team_id, mine);
        let all = store.list_scoped(None, 500).await.unwrap();
        assert!(all.iter().any(|e| e.team_id == theirs), "operator sees all");
    }
}
