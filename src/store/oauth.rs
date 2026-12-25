//! OAuth 2.1 storage for MCP agent sign-in: registered clients, authorization
//! codes and rotating opaque tokens. Only SHA-256 hashes of codes and tokens
//! are stored; callers hash plaintext with `crate::hashutil::sha256_hex`.
//! Every time-dependent function takes `now` so tests can inject a clock.

use crate::error::{KurultaiError, Result};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

/// Lifetime of an access token.
pub const ACCESS_TOKEN_TTL: Duration = Duration::hours(24);
/// A refresh token unused for this long is invalid.
pub const REFRESH_IDLE_TTL: Duration = Duration::days(90);
/// Window in which re-presenting a just-rotated refresh token is tolerated.
pub const REFRESH_GRACE: Duration = Duration::seconds(10);
/// Lifetime of an authorization code.
pub const AUTH_CODE_TTL: Duration = Duration::seconds(60);
/// Unapproved dynamically registered clients are pruned after this long.
pub const DCR_UNAPPROVED_TTL: Duration = Duration::hours(24);

/// Fixed-width UTC timestamp that sorts lexicographically.
pub fn oauth_ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Micros, true)
}

fn parse_ts(raw: &str, ctx: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|e| KurultaiError::Store(format!("{ctx}: bad timestamp {raw:?}: {e}")))
}

/// Which registration path produced a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientKind {
    Cimd,
    Dcr,
}

impl ClientKind {
    /// Value stored in `oauth_clients.kind`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cimd => "cimd",
            Self::Dcr => "dcr",
        }
    }
}

/// A registered OAuth client (`kind` is a [`ClientKind`] string).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct OAuthClient {
    pub client_id: String,
    pub kind: String,
    pub client_name: String,
    pub redirect_uris_json: String,
    pub metadata_json: String,
    pub created_at: String,
    pub approved_at: Option<String>,
    pub cache_expires_at: Option<String>,
}

/// Input for registering or refreshing a client.
#[derive(Debug, Clone)]
pub struct NewOAuthClient {
    pub client_id: String,
    pub kind: String,
    pub client_name: String,
    pub redirect_uris_json: String,
    pub metadata_json: String,
    pub cache_expires_at: Option<DateTime<Utc>>,
}

/// An agent seat as seen by the consent page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthSeat {
    pub codename: String,
    pub revoked: bool,
}

/// Input for a new authorization code (hash only).
#[derive(Debug, Clone)]
pub struct NewOAuthCode {
    pub code_hash: String,
    pub client_id: String,
    pub agent_id: String,
    pub instance_id: String,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub resource: String,
}

/// A stored authorization code returned by a successful single-use take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthCode {
    pub code_hash: String,
    pub client_id: String,
    pub agent_id: String,
    pub instance_id: String,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub resource: String,
    pub expires_at: String,
    pub created_at: String,
}

/// First token pair of a new family (hashes only).
#[derive(Debug, Clone)]
pub struct NewOAuthTokens {
    pub client_id: String,
    pub agent_id: String,
    pub instance_id: String,
    pub resource: String,
    pub access_hash: String,
    pub refresh_hash: String,
}

/// Identity behind a valid access token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthAccessGrant {
    pub codename: String,
    pub agent_id: String,
    pub instance_id: String,
    pub client_id: String,
    pub resource: String,
    pub family_id: String,
}

/// Grant details carried by a successful refresh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefreshGrant {
    pub family_id: String,
    pub agent_id: String,
    pub instance_id: String,
    pub client_id: String,
    pub resource: String,
}

/// Result of presenting a refresh token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefreshOutcome {
    /// Normal rotation: the presented row is now rotated and the caller's new hashes are stored.
    Rotated(RefreshGrant),
    /// Replay inside the grace window: the successor named by the caller's new
    /// hashes is still live, so the same pair may be returned. Nothing changed.
    GraceReplay(RefreshGrant),
    /// Unknown, revoked, idle, client-mismatched or seat-revoked token. Nothing changed.
    Invalid,
    /// A rotated token was replayed after the grace window; the whole family is now revoked.
    ReuseDetected,
}

fn store_err(ctx: &str, e: rusqlite::Error) -> KurultaiError {
    KurultaiError::Store(format!("{ctx}: {e}"))
}

pub(super) fn upsert_client(
    conn: &Connection,
    c: &NewOAuthClient,
    now: DateTime<Utc>,
) -> Result<()> {
    conn.execute(
        "INSERT INTO oauth_clients \
             (client_id, kind, client_name, redirect_uris_json, metadata_json, created_at, cache_expires_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
         ON CONFLICT(client_id) DO UPDATE SET \
             kind = excluded.kind, \
             client_name = excluded.client_name, \
             redirect_uris_json = excluded.redirect_uris_json, \
             metadata_json = excluded.metadata_json, \
             cache_expires_at = excluded.cache_expires_at",
        params![
            c.client_id,
            c.kind,
            c.client_name,
            c.redirect_uris_json,
            c.metadata_json,
            oauth_ts(now),
            c.cache_expires_at.map(oauth_ts)
        ],
    )
    .map_err(|e| store_err("oauth_upsert_client", e))?;
    Ok(())
}

pub(super) fn get_client(conn: &Connection, client_id: &str) -> Result<Option<OAuthClient>> {
    conn.query_row(
        "SELECT client_id, kind, client_name, redirect_uris_json, metadata_json, created_at, \
                approved_at, cache_expires_at \
         FROM oauth_clients WHERE client_id = ?1",
        params![client_id],
        |r| {
            Ok(OAuthClient {
                client_id: r.get(0)?,
                kind: r.get(1)?,
                client_name: r.get(2)?,
                redirect_uris_json: r.get(3)?,
                metadata_json: r.get(4)?,
                created_at: r.get(5)?,
                approved_at: r.get(6)?,
                cache_expires_at: r.get(7)?,
            })
        },
    )
    .optional()
    .map_err(|e| store_err("oauth_get_client", e))
}

pub(super) fn mark_client_approved(
    conn: &Connection,
    client_id: &str,
    now: DateTime<Utc>,
) -> Result<()> {
    conn.execute(
        "UPDATE oauth_clients SET approved_at = COALESCE(approved_at, ?2) WHERE client_id = ?1",
        params![client_id, oauth_ts(now)],
    )
    .map_err(|e| store_err("oauth_mark_client_approved", e))?;
    Ok(())
}

pub(super) fn count_clients(conn: &Connection, kind: &str) -> Result<u64> {
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM oauth_clients WHERE kind = ?1",
            params![kind],
            |r| r.get(0),
        )
        .map_err(|e| store_err("oauth_count_clients", e))?;
    Ok(n.max(0) as u64)
}

pub(super) fn list_clients(conn: &Connection) -> Result<Vec<super::OAuthClientInfo>> {
    let err = |e| store_err("oauth_list_clients", e);
    let mut stmt = conn
        .prepare(
            "SELECT client_id, kind, client_name, redirect_uris_json, created_at, approved_at \
             FROM oauth_clients ORDER BY created_at DESC",
        )
        .map_err(err)?;
    let rows = stmt
        .query_map([], |r| {
            let uris: String = r.get(3)?;
            Ok(super::OAuthClientInfo {
                client_id: r.get(0)?,
                kind: r.get(1)?,
                client_name: r.get(2)?,
                redirect_uris: serde_json::from_str(&uris).unwrap_or_default(),
                created_at: r.get(4)?,
                approved_at: r.get(5)?,
            })
        })
        .map_err(err)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)
}

/// Revoke the client's tokens, drop its pending codes and forget it.
pub(super) fn delete_client(
    conn: &mut Connection,
    client_id: &str,
    now: DateTime<Utc>,
) -> Result<bool> {
    let err = |e| store_err("oauth_delete_client", e);
    let tx = conn.transaction().map_err(err)?;
    tx.execute(
        "UPDATE oauth_tokens SET revoked_at = ?2 WHERE client_id = ?1 AND revoked_at IS NULL",
        params![client_id, oauth_ts(now)],
    )
    .map_err(err)?;
    tx.execute(
        "DELETE FROM oauth_codes WHERE client_id = ?1",
        params![client_id],
    )
    .map_err(err)?;
    let n = tx
        .execute(
            "DELETE FROM oauth_clients WHERE client_id = ?1",
            params![client_id],
        )
        .map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(n > 0)
}

/// Delete the oldest dynamically registered client nobody has approved.
/// False when every stored one is approved.
pub(super) fn evict_oldest_unapproved_dcr(conn: &Connection) -> Result<bool> {
    let deleted = conn
        .execute(
            "DELETE FROM oauth_clients WHERE client_id = \
                 (SELECT client_id FROM oauth_clients \
                  WHERE kind = 'dcr' AND approved_at IS NULL \
                  ORDER BY created_at LIMIT 1)",
            [],
        )
        .map_err(|e| store_err("oauth_evict_oldest_unapproved_dcr", e))?;
    Ok(deleted > 0)
}

pub(super) fn seats_for_instance(conn: &Connection, instance_id: &str) -> Result<Vec<OAuthSeat>> {
    let ctx = "oauth_seats_for_instance";
    let mut stmt = conn
        .prepare(
            "SELECT a.codename, s.revoked_at IS NOT NULL \
             FROM agent_seats s JOIN agents a ON a.id = s.agent_id \
             WHERE s.instance_id = ?1 \
             ORDER BY s.created_at DESC",
        )
        .map_err(|e| store_err(ctx, e))?;
    let rows = stmt
        .query_map(params![instance_id], |r| {
            Ok(OAuthSeat {
                codename: r.get(0)?,
                revoked: r.get(1)?,
            })
        })
        .map_err(|e| store_err(ctx, e))?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| store_err(ctx, e))
}

pub(super) fn create_code(conn: &Connection, c: &NewOAuthCode, now: DateTime<Utc>) -> Result<()> {
    conn.execute(
        "INSERT INTO oauth_codes \
             (code_hash, client_id, agent_id, instance_id, redirect_uri, code_challenge, resource, expires_at, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            c.code_hash,
            c.client_id,
            c.agent_id,
            c.instance_id,
            c.redirect_uri,
            c.code_challenge,
            c.resource,
            oauth_ts(now + AUTH_CODE_TTL),
            oauth_ts(now)
        ],
    )
    .map_err(|e| store_err("oauth_create_code", e))?;
    Ok(())
}

pub(super) fn take_code(
    conn: &mut Connection,
    code_hash: &str,
    now: DateTime<Utc>,
) -> Result<Option<OAuthCode>> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| store_err("oauth_take_code begin", e))?;
    let row = tx
        .query_row(
            "DELETE FROM oauth_codes WHERE code_hash = ?1 \
             RETURNING code_hash, client_id, agent_id, instance_id, redirect_uri, code_challenge, \
                       resource, expires_at, created_at",
            params![code_hash],
            |r| {
                Ok(OAuthCode {
                    code_hash: r.get(0)?,
                    client_id: r.get(1)?,
                    agent_id: r.get(2)?,
                    instance_id: r.get(3)?,
                    redirect_uri: r.get(4)?,
                    code_challenge: r.get(5)?,
                    resource: r.get(6)?,
                    expires_at: r.get(7)?,
                    created_at: r.get(8)?,
                })
            },
        )
        .optional()
        .map_err(|e| store_err("oauth_take_code delete", e))?;
    tx.commit()
        .map_err(|e| store_err("oauth_take_code commit", e))?;
    match row {
        Some(code) if code.expires_at.as_str() > oauth_ts(now).as_str() => Ok(Some(code)),
        _ => Ok(None),
    }
}

fn insert_token_row(
    conn: &Connection,
    family_id: &str,
    t: &NewOAuthTokens,
    now: DateTime<Utc>,
) -> Result<()> {
    conn.execute(
        "INSERT INTO oauth_tokens \
             (id, family_id, client_id, agent_id, instance_id, resource, access_hash, refresh_hash, \
              access_expires_at, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            uuid::Uuid::new_v4().to_string(),
            family_id,
            t.client_id,
            t.agent_id,
            t.instance_id,
            t.resource,
            t.access_hash,
            t.refresh_hash,
            oauth_ts(now + ACCESS_TOKEN_TTL),
            oauth_ts(now)
        ],
    )
    .map_err(|e| store_err("oauth token insert", e))?;
    Ok(())
}

pub(super) fn issue_tokens(
    conn: &Connection,
    t: &NewOAuthTokens,
    now: DateTime<Utc>,
) -> Result<String> {
    let family_id = uuid::Uuid::new_v4().to_string();
    insert_token_row(conn, &family_id, t, now)?;
    Ok(family_id)
}

pub(super) fn resolve_access(
    conn: &Connection,
    access_hash: &str,
    now: DateTime<Utc>,
) -> Result<Option<OAuthAccessGrant>> {
    conn.query_row(
        "SELECT a.codename, t.agent_id, t.instance_id, t.client_id, t.resource, t.family_id \
         FROM oauth_tokens t \
         JOIN agent_seats s ON s.agent_id = t.agent_id AND s.instance_id = t.instance_id \
         JOIN agents a ON a.id = t.agent_id \
         WHERE t.access_hash = ?1 \
           AND t.revoked_at IS NULL \
           AND t.access_expires_at > ?2 \
           AND s.revoked_at IS NULL",
        params![access_hash, oauth_ts(now)],
        |r| {
            Ok(OAuthAccessGrant {
                codename: r.get(0)?,
                agent_id: r.get(1)?,
                instance_id: r.get(2)?,
                client_id: r.get(3)?,
                resource: r.get(4)?,
                family_id: r.get(5)?,
            })
        },
    )
    .optional()
    .map_err(|e| store_err("resolve_oauth_access", e))
}

struct RefreshRow {
    family_id: String,
    client_id: String,
    agent_id: String,
    instance_id: String,
    resource: String,
    created_at: String,
    rotated_at: Option<String>,
    revoked_at: Option<String>,
}

fn revoke_family(conn: &Connection, family_id: &str, now: DateTime<Utc>) -> Result<()> {
    conn.execute(
        "UPDATE oauth_tokens SET revoked_at = ?2 WHERE family_id = ?1 AND revoked_at IS NULL",
        params![family_id, oauth_ts(now)],
    )
    .map_err(|e| store_err("oauth revoke family", e))?;
    Ok(())
}

pub(super) fn rotate_refresh(
    conn: &mut Connection,
    refresh_hash: &str,
    client_id: &str,
    new_access_hash: &str,
    new_refresh_hash: &str,
    now: DateTime<Utc>,
) -> Result<RefreshOutcome> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| store_err("oauth_rotate_refresh begin", e))?;

    let row = tx
        .query_row(
            "SELECT family_id, client_id, agent_id, instance_id, resource, created_at, rotated_at, revoked_at \
             FROM oauth_tokens WHERE refresh_hash = ?1",
            params![refresh_hash],
            |r| {
                Ok(RefreshRow {
                    family_id: r.get(0)?,
                    client_id: r.get(1)?,
                    agent_id: r.get(2)?,
                    instance_id: r.get(3)?,
                    resource: r.get(4)?,
                    created_at: r.get(5)?,
                    rotated_at: r.get(6)?,
                    revoked_at: r.get(7)?,
                })
            },
        )
        .optional()
        .map_err(|e| store_err("oauth_rotate_refresh select", e))?;
    let Some(row) = row else {
        return Ok(RefreshOutcome::Invalid);
    };
    if row.revoked_at.is_some() || row.client_id != client_id {
        return Ok(RefreshOutcome::Invalid);
    }
    let created = parse_ts(&row.created_at, "oauth_rotate_refresh created_at")?;
    if now - created >= REFRESH_IDLE_TTL {
        return Ok(RefreshOutcome::Invalid);
    }
    let seat_active: bool = tx
        .query_row(
            "SELECT 1 FROM agent_seats WHERE agent_id = ?1 AND instance_id = ?2 AND revoked_at IS NULL",
            params![row.agent_id, row.instance_id],
            |_| Ok(true),
        )
        .optional()
        .map_err(|e| store_err("oauth_rotate_refresh seat check", e))?
        .unwrap_or(false);
    if !seat_active {
        return Ok(RefreshOutcome::Invalid);
    }

    let grant = RefreshGrant {
        family_id: row.family_id.clone(),
        agent_id: row.agent_id.clone(),
        instance_id: row.instance_id.clone(),
        client_id: row.client_id.clone(),
        resource: row.resource.clone(),
    };
    let outcome = match &row.rotated_at {
        None => {
            let successor = NewOAuthTokens {
                client_id: row.client_id,
                agent_id: row.agent_id,
                instance_id: row.instance_id,
                resource: row.resource,
                access_hash: new_access_hash.to_string(),
                refresh_hash: new_refresh_hash.to_string(),
            };
            tx.execute(
                "UPDATE oauth_tokens SET rotated_at = ?2 WHERE refresh_hash = ?1",
                params![refresh_hash, oauth_ts(now)],
            )
            .map_err(|e| store_err("oauth_rotate_refresh mark rotated", e))?;
            insert_token_row(&tx, &row.family_id, &successor, now)?;
            RefreshOutcome::Rotated(grant)
        }
        Some(rotated_raw) => {
            let rotated = parse_ts(rotated_raw, "oauth_rotate_refresh rotated_at")?;
            if now - rotated >= REFRESH_GRACE {
                revoke_family(&tx, &row.family_id, now)?;
                RefreshOutcome::ReuseDetected
            } else {
                // `(rotated, revoked)` of the successor the caller derived.
                let successor: Option<(bool, bool)> = tx
                    .query_row(
                        "SELECT rotated_at IS NOT NULL, revoked_at IS NOT NULL \
                         FROM oauth_tokens WHERE refresh_hash = ?1 AND family_id = ?2",
                        params![new_refresh_hash, row.family_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(|e| store_err("oauth_rotate_refresh successor", e))?;
                match successor {
                    Some((false, false)) => RefreshOutcome::GraceReplay(grant),
                    // The successor was already spent: two holders of one lineage.
                    Some((true, false)) => {
                        revoke_family(&tx, &row.family_id, now)?;
                        RefreshOutcome::ReuseDetected
                    }
                    _ => RefreshOutcome::Invalid,
                }
            }
        }
    };
    tx.commit()
        .map_err(|e| store_err("oauth_rotate_refresh commit", e))?;
    Ok(outcome)
}

pub(super) fn prune(conn: &mut Connection, now: DateTime<Utc>) -> Result<u64> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| store_err("oauth_prune begin", e))?;
    let now_s = oauth_ts(now);
    let mut total = 0usize;
    total += tx
        .execute(
            "DELETE FROM oauth_codes WHERE expires_at <= ?1",
            params![now_s],
        )
        .map_err(|e| store_err("oauth_prune codes", e))?;
    total += tx
        .execute(
            "DELETE FROM oauth_clients WHERE kind = 'dcr' AND approved_at IS NULL AND created_at < ?1",
            params![oauth_ts(now - DCR_UNAPPROVED_TTL)],
        )
        .map_err(|e| store_err("oauth_prune clients", e))?;
    total += tx
        .execute(
            "DELETE FROM oauth_clients \
             WHERE kind = 'cimd' AND approved_at IS NULL AND cache_expires_at <= ?1",
            params![now_s],
        )
        .map_err(|e| store_err("oauth_prune cimd clients", e))?;
    total += tx
        .execute(
            "DELETE FROM oauth_tokens WHERE created_at <= ?1 AND access_expires_at <= ?2",
            params![oauth_ts(now - REFRESH_IDLE_TTL), now_s],
        )
        .map_err(|e| store_err("oauth_prune tokens", e))?;
    tx.commit()
        .map_err(|e| store_err("oauth_prune commit", e))?;
    Ok(total as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hashutil::sha256_hex;
    use crate::store::{SqliteVecStore, Store};
    use chrono::TimeZone;

    fn t0() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap()
    }

    fn temp_dir() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kurultai-oauth-test-{}-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn temp_store() -> SqliteVecStore {
        SqliteVecStore::open(temp_dir().join("store.db"), 4).unwrap()
    }

    struct Seat {
        agent_id: String,
        instance_id: String,
    }

    async fn seat(store: &SqliteVecStore, codename: &str, instance: &str) -> Seat {
        let (agent, _key) = store
            .issue_agent_seat_token(codename, instance, "luke@x")
            .await
            .unwrap();
        Seat {
            agent_id: agent.id,
            instance_id: instance.to_string(),
        }
    }

    fn new_tokens(seat: &Seat, tag: &str) -> NewOAuthTokens {
        NewOAuthTokens {
            client_id: "client-a".into(),
            agent_id: seat.agent_id.clone(),
            instance_id: seat.instance_id.clone(),
            resource: "https://api.example/mcp".into(),
            access_hash: sha256_hex(&format!("access-{tag}")),
            refresh_hash: sha256_hex(&format!("refresh-{tag}")),
        }
    }

    fn h(s: &str) -> String {
        sha256_hex(s)
    }

    fn code(hash: &str, seat: &Seat) -> NewOAuthCode {
        NewOAuthCode {
            code_hash: hash.into(),
            client_id: "client-a".into(),
            agent_id: seat.agent_id.clone(),
            instance_id: seat.instance_id.clone(),
            redirect_uri: "http://127.0.0.1:9/cb".into(),
            code_challenge: "challenge".into(),
            resource: "https://api.example/mcp".into(),
        }
    }

    #[tokio::test]
    async fn code_is_single_use_and_returns_stored_fields() {
        let store = temp_store();
        let s = seat(&store, "devin", "a").await;
        store
            .oauth_create_code(&code("c1", &s), t0())
            .await
            .unwrap();
        let got = store
            .oauth_take_code("c1", t0() + Duration::seconds(5))
            .await
            .unwrap()
            .expect("code present");
        assert_eq!(got.client_id, "client-a");
        assert_eq!(got.agent_id, s.agent_id);
        assert_eq!(got.instance_id, "a");
        assert_eq!(got.redirect_uri, "http://127.0.0.1:9/cb");
        assert_eq!(got.code_challenge, "challenge");
        assert_eq!(got.resource, "https://api.example/mcp");
        assert!(store
            .oauth_take_code("c1", t0() + Duration::seconds(6))
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn expired_code_returns_none_and_is_deleted() {
        let store = temp_store();
        let s = seat(&store, "devin", "a").await;
        store
            .oauth_create_code(&code("c1", &s), t0())
            .await
            .unwrap();
        assert!(store
            .oauth_take_code("c1", t0() + AUTH_CODE_TTL)
            .await
            .unwrap()
            .is_none());
        assert!(store
            .oauth_take_code("c1", t0() + Duration::seconds(1))
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn issue_then_resolve_access_and_expiry() {
        let store = temp_store();
        let s = seat(&store, "devin", "a").await;
        let tok = new_tokens(&s, "1");
        let family = store.oauth_issue_tokens(&tok, t0()).await.unwrap();
        let grant = store
            .resolve_oauth_access(&tok.access_hash, t0() + Duration::hours(1))
            .await
            .unwrap()
            .expect("valid");
        assert_eq!(grant.codename, "devin");
        assert_eq!(grant.agent_id, s.agent_id);
        assert_eq!(grant.instance_id, "a");
        assert_eq!(grant.client_id, "client-a");
        assert_eq!(grant.resource, "https://api.example/mcp");
        assert_eq!(grant.family_id, family);
        assert!(store
            .resolve_oauth_access(&tok.access_hash, t0() + ACCESS_TOKEN_TTL)
            .await
            .unwrap()
            .is_none());
        assert!(store
            .resolve_oauth_access(&h("unknown"), t0())
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn revoke_agent_instance_branch_kills_only_that_seat() {
        let store = temp_store();
        let a = seat(&store, "devin", "a").await;
        let b = seat(&store, "devin", "b").await;
        let ta = new_tokens(&a, "a");
        let tb = new_tokens(&b, "b");
        store.oauth_issue_tokens(&ta, t0()).await.unwrap();
        store.oauth_issue_tokens(&tb, t0()).await.unwrap();
        store.revoke_agent("devin", Some("a")).await.unwrap();
        assert!(store
            .resolve_oauth_access(&ta.access_hash, t0())
            .await
            .unwrap()
            .is_none());
        assert!(store
            .resolve_oauth_access(&tb.access_hash, t0())
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn revoke_agent_codename_branch_kills_all_seats() {
        let store = temp_store();
        let a = seat(&store, "devin", "a").await;
        let b = seat(&store, "devin", "b").await;
        let other = seat(&store, "cursor", "a").await;
        let ta = new_tokens(&a, "a");
        let tb = new_tokens(&b, "b");
        let to = new_tokens(&other, "o");
        for t in [&ta, &tb, &to] {
            store.oauth_issue_tokens(t, t0()).await.unwrap();
        }
        store.revoke_agent("devin", None).await.unwrap();
        for t in [&ta, &tb] {
            assert!(store
                .resolve_oauth_access(&t.access_hash, t0())
                .await
                .unwrap()
                .is_none());
        }
        assert!(store
            .resolve_oauth_access(&to.access_hash, t0())
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn a_code_issued_before_revoke_is_dead_after_a_regrant() {
        for instance in [Some("a"), None] {
            let store = temp_store();
            let s = seat(&store, "devin", "a").await;
            store
                .oauth_create_code(&code(&h("code"), &s), t0())
                .await
                .unwrap();
            store.revoke_agent("devin", instance).await.unwrap();
            store
                .issue_agent_seat_token("devin", "a", "luke@x")
                .await
                .unwrap();
            assert!(
                store
                    .oauth_take_code(&h("code"), t0())
                    .await
                    .unwrap()
                    .is_none(),
                "{instance:?}"
            );
        }
    }

    #[tokio::test]
    async fn reapproving_seat_does_not_revive_revoked_tokens() {
        let store = temp_store();
        let s = seat(&store, "devin", "a").await;
        let tok = new_tokens(&s, "1");
        store.oauth_issue_tokens(&tok, t0()).await.unwrap();
        store.revoke_agent("devin", Some("a")).await.unwrap();
        store
            .issue_agent_seat_token("devin", "a", "luke@x")
            .await
            .unwrap();
        assert!(store
            .resolve_oauth_access(&tok.access_hash, t0())
            .await
            .unwrap()
            .is_none());
        let out = store
            .oauth_rotate_refresh(&tok.refresh_hash, "client-a", &h("na"), &h("nr"), t0())
            .await
            .unwrap();
        assert_eq!(out, RefreshOutcome::Invalid);
    }

    #[tokio::test]
    async fn rotation_happy_path_keeps_old_access_until_expiry() {
        let store = temp_store();
        let s = seat(&store, "devin", "a").await;
        let tok = new_tokens(&s, "1");
        let family = store.oauth_issue_tokens(&tok, t0()).await.unwrap();
        let now = t0() + Duration::hours(2);
        let out = store
            .oauth_rotate_refresh(&tok.refresh_hash, "client-a", &h("a2"), &h("r2"), now)
            .await
            .unwrap();
        match out {
            RefreshOutcome::Rotated(g) => {
                assert_eq!(g.family_id, family);
                assert_eq!(g.agent_id, s.agent_id);
                assert_eq!(g.instance_id, "a");
                assert_eq!(g.client_id, "client-a");
                assert_eq!(g.resource, "https://api.example/mcp");
            }
            other => panic!("expected Rotated, got {other:?}"),
        }
        let rotated_at: Option<String> = store
            .lock()
            .unwrap()
            .query_row(
                "SELECT rotated_at FROM oauth_tokens WHERE refresh_hash = ?1",
                params![&tok.refresh_hash],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rotated_at, Some(oauth_ts(now)));
        assert!(store
            .resolve_oauth_access(&h("a2"), now)
            .await
            .unwrap()
            .is_some());
        assert!(store
            .resolve_oauth_access(&tok.access_hash, now)
            .await
            .unwrap()
            .is_some());
        assert!(store
            .resolve_oauth_access(&tok.access_hash, t0() + ACCESS_TOKEN_TTL)
            .await
            .unwrap()
            .is_none());
    }

    /// A family whose first token was rotated to `a2`/`r2` at the returned time.
    async fn rotated_once(store: &SqliteVecStore) -> (NewOAuthTokens, DateTime<Utc>) {
        let s = seat(store, "devin", "a").await;
        let tok = new_tokens(&s, "1");
        store.oauth_issue_tokens(&tok, t0()).await.unwrap();
        let first = t0() + Duration::hours(1);
        rotate(store, &tok.refresh_hash, "2", first).await;
        (tok, first)
    }

    async fn rotate(
        store: &SqliteVecStore,
        refresh_hash: &str,
        next: &str,
        now: DateTime<Utc>,
    ) -> RefreshOutcome {
        store
            .oauth_rotate_refresh(
                refresh_hash,
                "client-a",
                &h(&format!("a{next}")),
                &h(&format!("r{next}")),
                now,
            )
            .await
            .unwrap()
    }

    fn row_count(store: &SqliteVecStore) -> i64 {
        store
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM oauth_tokens", [], |r| r.get(0))
            .unwrap()
    }

    #[tokio::test]
    async fn replay_inside_grace_inserts_nothing() {
        let store = temp_store();
        let (tok, first) = rotated_once(&store).await;
        let replay = first + Duration::seconds(9);
        let out = rotate(&store, &tok.refresh_hash, "2", replay).await;
        assert!(matches!(out, RefreshOutcome::GraceReplay(_)));
        assert_eq!(row_count(&store), 2);
        let out = rotate(&store, &h("r2"), "3", replay).await;
        assert!(matches!(out, RefreshOutcome::Rotated(_)));
    }

    #[tokio::test]
    async fn replay_without_the_matching_successor_is_invalid() {
        let store = temp_store();
        let (tok, first) = rotated_once(&store).await;
        let out = rotate(&store, &tok.refresh_hash, "other", first).await;
        assert_eq!(out, RefreshOutcome::Invalid);
        assert_eq!(row_count(&store), 2);
        assert!(store
            .resolve_oauth_access(&h("a2"), first)
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn replay_after_the_successor_rotated_revokes_the_family() {
        let store = temp_store();
        let (tok, first) = rotated_once(&store).await;
        rotate(&store, &h("r2"), "3", first).await;
        let out = rotate(&store, &tok.refresh_hash, "2", first).await;
        assert_eq!(out, RefreshOutcome::ReuseDetected);
        for a in ["a2", "a3"] {
            assert!(store
                .resolve_oauth_access(&h(a), first)
                .await
                .unwrap()
                .is_none());
        }
    }

    #[tokio::test]
    async fn replays_inside_the_window_do_not_extend_it() {
        let store = temp_store();
        let (tok, first) = rotated_once(&store).await;
        let out = rotate(&store, &tok.refresh_hash, "2", first + Duration::seconds(9)).await;
        assert!(matches!(out, RefreshOutcome::GraceReplay(_)));
        let out = rotate(&store, &tok.refresh_hash, "2", first + REFRESH_GRACE).await;
        assert_eq!(out, RefreshOutcome::ReuseDetected);
    }

    #[tokio::test]
    async fn replay_at_grace_boundary_revokes_whole_family() {
        let store = temp_store();
        let s = seat(&store, "devin", "a").await;
        let tok = new_tokens(&s, "1");
        store.oauth_issue_tokens(&tok, t0()).await.unwrap();
        let first = t0() + Duration::hours(1);
        store
            .oauth_rotate_refresh(&tok.refresh_hash, "client-a", &h("a2"), &h("r2"), first)
            .await
            .unwrap();
        let late = first + REFRESH_GRACE;
        let out = store
            .oauth_rotate_refresh(&tok.refresh_hash, "client-a", &h("a3"), &h("r3"), late)
            .await
            .unwrap();
        assert_eq!(out, RefreshOutcome::ReuseDetected);
        for a in [tok.access_hash.as_str(), &h("a2")] {
            assert!(store.resolve_oauth_access(a, late).await.unwrap().is_none());
        }
        let out = store
            .oauth_rotate_refresh(&h("r2"), "client-a", &h("a4"), &h("r4"), late)
            .await
            .unwrap();
        assert_eq!(out, RefreshOutcome::Invalid);
    }

    #[tokio::test]
    async fn mismatched_client_is_invalid_without_revocation() {
        let store = temp_store();
        let s = seat(&store, "devin", "a").await;
        let tok = new_tokens(&s, "1");
        store.oauth_issue_tokens(&tok, t0()).await.unwrap();
        let out = store
            .oauth_rotate_refresh(&tok.refresh_hash, "client-b", &h("a2"), &h("r2"), t0())
            .await
            .unwrap();
        assert_eq!(out, RefreshOutcome::Invalid);
        assert!(store
            .resolve_oauth_access(&tok.access_hash, t0())
            .await
            .unwrap()
            .is_some());
        let out = store
            .oauth_rotate_refresh(&tok.refresh_hash, "client-a", &h("a2"), &h("r2"), t0())
            .await
            .unwrap();
        assert!(matches!(out, RefreshOutcome::Rotated(_)));
    }

    #[tokio::test]
    async fn idle_refresh_token_expires_at_ninety_days() {
        let store = temp_store();
        let s = seat(&store, "devin", "a").await;
        let tok = new_tokens(&s, "1");
        store.oauth_issue_tokens(&tok, t0()).await.unwrap();
        let out = store
            .oauth_rotate_refresh(
                &tok.refresh_hash,
                "client-a",
                &h("a2"),
                &h("r2"),
                t0() + REFRESH_IDLE_TTL,
            )
            .await
            .unwrap();
        assert_eq!(out, RefreshOutcome::Invalid);
        let out = store
            .oauth_rotate_refresh(
                &tok.refresh_hash,
                "client-a",
                &h("a2"),
                &h("r2"),
                t0() + REFRESH_IDLE_TTL - Duration::seconds(1),
            )
            .await
            .unwrap();
        assert!(matches!(out, RefreshOutcome::Rotated(_)));
    }

    #[tokio::test]
    async fn unknown_refresh_token_is_invalid() {
        let store = temp_store();
        let out = store
            .oauth_rotate_refresh(&h("nope"), "client-a", &h("a"), &h("r"), t0())
            .await
            .unwrap();
        assert_eq!(out, RefreshOutcome::Invalid);
    }

    #[tokio::test]
    async fn prune_removes_expired_codes_and_stale_unapproved_dcr_clients() {
        let store = temp_store();
        let s = seat(&store, "devin", "a").await;
        let client = |id: &str, kind: &str| NewOAuthClient {
            client_id: id.into(),
            kind: kind.into(),
            client_name: id.into(),
            redirect_uris_json: "[]".into(),
            metadata_json: "{}".into(),
            cache_expires_at: None,
        };
        store
            .oauth_upsert_client(&client("dcr-stale", "dcr"), t0())
            .await
            .unwrap();
        store
            .oauth_upsert_client(&client("dcr-approved", "dcr"), t0())
            .await
            .unwrap();
        store
            .oauth_mark_client_approved("dcr-approved", t0())
            .await
            .unwrap();
        store
            .oauth_upsert_client(&client("https://c.example/m.json", "cimd"), t0())
            .await
            .unwrap();
        store
            .oauth_upsert_client(&client("dcr-fresh", "dcr"), t0() + Duration::hours(23))
            .await
            .unwrap();
        store
            .oauth_create_code(&code("old", &s), t0())
            .await
            .unwrap();
        let now = t0() + Duration::hours(25);
        store
            .oauth_create_code(&code("new", &s), now)
            .await
            .unwrap();
        let tok = new_tokens(&s, "live");
        store.oauth_issue_tokens(&tok, now).await.unwrap();

        let deleted = store.oauth_prune(now).await.unwrap();
        assert_eq!(deleted, 2);
        assert!(store.oauth_get_client("dcr-stale").await.unwrap().is_none());
        assert!(store
            .oauth_get_client("dcr-approved")
            .await
            .unwrap()
            .is_some());
        assert!(store
            .oauth_get_client("https://c.example/m.json")
            .await
            .unwrap()
            .is_some());
        assert!(store.oauth_get_client("dcr-fresh").await.unwrap().is_some());
        assert_eq!(store.oauth_count_clients("dcr").await.unwrap(), 2);
        assert_eq!(store.oauth_count_clients("cimd").await.unwrap(), 1);
        assert!(store.oauth_take_code("old", now).await.unwrap().is_none());
        assert!(store.oauth_take_code("new", now).await.unwrap().is_some());
        assert!(store
            .resolve_oauth_access(&tok.access_hash, now)
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn prune_removes_dead_token_families_only() {
        let store = temp_store();
        let s = seat(&store, "devin", "a").await;
        let dead = new_tokens(&s, "dead");
        let live = new_tokens(&s, "live");
        store.oauth_issue_tokens(&dead, t0()).await.unwrap();
        store
            .oauth_issue_tokens(&live, t0() + Duration::days(80))
            .await
            .unwrap();
        let now = t0() + Duration::days(95);
        assert_eq!(store.oauth_prune(now).await.unwrap(), 1);
        let n: i64 = store
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM oauth_tokens", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        let out = store
            .oauth_rotate_refresh(&live.refresh_hash, "client-a", &h("a2"), &h("r2"), now)
            .await
            .unwrap();
        assert!(matches!(out, RefreshOutcome::Rotated(_)));
    }

    #[tokio::test]
    async fn prune_removes_idle_rotated_row_from_an_active_family() {
        let store = temp_store();
        let s = seat(&store, "devin", "a").await;
        let first = new_tokens(&s, "first");
        store.oauth_issue_tokens(&first, t0()).await.unwrap();
        let rotated = store
            .oauth_rotate_refresh(
                &first.refresh_hash,
                "client-a",
                &h("a2"),
                &h("r2"),
                t0() + Duration::days(80),
            )
            .await
            .unwrap();
        assert!(matches!(rotated, RefreshOutcome::Rotated(_)));

        let now = t0() + Duration::days(91);
        assert_eq!(store.oauth_prune(now).await.unwrap(), 1);
        let remaining: String = store
            .lock()
            .unwrap()
            .query_row("SELECT refresh_hash FROM oauth_tokens", [], |r| r.get(0))
            .unwrap();
        assert_eq!(remaining, h("r2"));
        let out = store
            .oauth_rotate_refresh(&h("r2"), "client-a", &h("a3"), &h("r3"), now)
            .await
            .unwrap();
        assert!(matches!(out, RefreshOutcome::Rotated(_)));
    }

    #[tokio::test]
    async fn prune_removes_only_stale_unapproved_cimd_clients() {
        let store = temp_store();
        let client = |id: &str, expires: DateTime<Utc>| NewOAuthClient {
            client_id: id.into(),
            kind: "cimd".into(),
            client_name: id.into(),
            redirect_uris_json: "[]".into(),
            metadata_json: "{}".into(),
            cache_expires_at: Some(expires),
        };
        let now = t0() + Duration::hours(1);
        for c in [
            client("https://c.example/stale", now),
            client("https://c.example/approved", now),
            client("https://c.example/fresh", now + Duration::seconds(1)),
        ] {
            store.oauth_upsert_client(&c, t0()).await.unwrap();
        }
        store
            .oauth_mark_client_approved("https://c.example/approved", t0())
            .await
            .unwrap();

        assert_eq!(store.oauth_prune(now).await.unwrap(), 1);
        assert!(store
            .oauth_get_client("https://c.example/stale")
            .await
            .unwrap()
            .is_none());
        for kept in ["https://c.example/approved", "https://c.example/fresh"] {
            assert!(store.oauth_get_client(kept).await.unwrap().is_some());
        }
    }

    #[tokio::test]
    async fn client_upsert_keeps_approval_and_created_at() {
        let store = temp_store();
        let mut c = NewOAuthClient {
            client_id: "https://c.example/m.json".into(),
            kind: "cimd".into(),
            client_name: "One".into(),
            redirect_uris_json: "[\"http://127.0.0.1/cb\"]".into(),
            metadata_json: "{}".into(),
            cache_expires_at: Some(t0() + Duration::hours(1)),
        };
        store.oauth_upsert_client(&c, t0()).await.unwrap();
        store
            .oauth_mark_client_approved(&c.client_id, t0())
            .await
            .unwrap();
        c.client_name = "Two".into();
        store
            .oauth_upsert_client(&c, t0() + Duration::hours(2))
            .await
            .unwrap();
        let got = store.oauth_get_client(&c.client_id).await.unwrap().unwrap();
        assert_eq!(got.client_name, "Two");
        assert_eq!(got.created_at, oauth_ts(t0()));
        assert_eq!(got.approved_at, Some(oauth_ts(t0())));
        assert_eq!(
            got.cache_expires_at,
            Some(oauth_ts(t0() + Duration::hours(1)))
        );
        assert!(store.oauth_get_client("missing").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn only_hashes_are_stored() {
        let store = temp_store();
        let s = seat(&store, "devin", "a").await;
        let tok = new_tokens(&s, "1");
        store.oauth_issue_tokens(&tok, t0()).await.unwrap();
        store
            .oauth_rotate_refresh(&tok.refresh_hash, "client-a", &h("a2"), &h("r2"), t0())
            .await
            .unwrap();
        store
            .oauth_create_code(&code(&h("code"), &s), t0())
            .await
            .unwrap();

        let conn = store.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT access_hash, refresh_hash FROM oauth_tokens")
            .unwrap();
        let rows: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        let allowed: Vec<String> = [
            tok.access_hash.clone(),
            tok.refresh_hash.clone(),
            h("a2"),
            h("r2"),
        ]
        .to_vec();
        assert_eq!(rows.len(), 2);
        for (a, r) in &rows {
            assert!(allowed.contains(a), "access column not a provided hash");
            assert!(allowed.contains(r), "refresh column not a provided hash");
            assert_eq!(a.len(), 64);
            assert_eq!(r.len(), 64);
        }
        let stored_code: String = conn
            .query_row("SELECT code_hash FROM oauth_codes", [], |r| r.get(0))
            .unwrap();
        assert_eq!(stored_code, h("code"));
    }

    #[test]
    fn migration_runs_from_empty_and_from_v19() {
        let dir = temp_dir();
        let path = dir.join("store.db");
        let store = SqliteVecStore::open(path.clone(), 4).unwrap();
        {
            let conn = store.lock().unwrap();
            let version: i32 = conn
                .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(version, crate::store::migrations::CURRENT_SCHEMA_VERSION);
            assert_eq!(version, 24);
            conn.execute_batch(
                "DROP TABLE oauth_clients; DROP TABLE oauth_codes; DROP TABLE oauth_tokens; \
                 DELETE FROM schema_migrations WHERE version >= 21;",
            )
            .unwrap();
        }
        drop(store);

        let store = SqliteVecStore::open(path, 4).unwrap();
        let conn = store.lock().unwrap();
        let version: i32 = conn
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(version, 24);
        for table in ["oauth_clients", "oauth_codes", "oauth_tokens"] {
            let n: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    params![table],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "{table} missing after re-running v21");
        }
    }
}
