//! The library database (SQLite, WAL). Migrations are SQL files compiled
//! into the binary and applied in order; `PRAGMA user_version` stores the
//! number of the last one applied.

use crate::models::{AuthState, ProviderId, RunnerRecord};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Migrations in order. Index + 1 = the `user_version` after applying it.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_initial.sql"),
    include_str!("../migrations/0002_library.sql"),
    include_str!("../migrations/0003_steam_direct.sql"),
    include_str!("../migrations/0004_epic.sql"),
    include_str!("../migrations/0005_tags.sql"),
    include_str!("../migrations/0006_epic_install.sql"),
];

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error("database schema version {found} is newer than this Hearth ({supported}); update Hearth")]
    TooNew { found: u32, supported: u32 },
}

pub struct Database {
    conn: Connection,
}

impl Database {
    /// Opens (creating if needed) and migrates the database file.
    pub fn open(path: &Path) -> Result<Self, DbError> {
        Self::setup(Connection::open(path)?, true)
    }

    /// A private in-memory database (tests).
    pub fn open_in_memory() -> Result<Self, DbError> {
        Self::setup(Connection::open_in_memory()?, false)
    }

    fn setup(conn: Connection, wal: bool) -> Result<Self, DbError> {
        if wal {
            // journal_mode returns the new mode as a row.
            let _: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        }
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;")?;
        let mut db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    pub fn schema_version(&self) -> Result<u32, DbError> {
        Ok(self.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    pub fn supported_version() -> u32 {
        MIGRATIONS.len() as u32
    }

    fn migrate(&mut self) -> Result<(), DbError> {
        let current = self.schema_version()?;
        let supported = Self::supported_version();
        if current > supported {
            return Err(DbError::TooNew { found: current, supported });
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)?;
            // PRAGMA does not take bound parameters; the value is our own constant.
            tx.execute_batch(&format!("PRAGMA user_version = {}", i + 1))?;
            tx.commit()?;
            tracing::info!(version = i + 1, "applied database migration");
        }
        Ok(())
    }

    /// Records detected runners: inserts new ones, refreshes name/version of
    /// known paths. User-added rows keep `detected = 0`.
    pub fn upsert_runners(&mut self, runners: &[RunnerRecord]) -> Result<(), DbError> {
        let now = unix_now();
        let tx = self.conn.transaction()?;
        for r in runners {
            tx.execute(
                "INSERT INTO runners (kind, name, version, path, detected, added_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (path) DO UPDATE SET
                     kind = excluded.kind, name = excluded.name, version = excluded.version",
                params![
                    r.kind.as_str(),
                    r.name,
                    r.version,
                    r.path.to_string_lossy(),
                    r.detected as i64,
                    now
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn runner_count(&self) -> Result<u32, DbError> {
        Ok(self.conn.query_row("SELECT count(*) FROM runners", [], |r| r.get(0))?)
    }

    /// Version stored for a runner path, if known.
    pub fn runner_version(&self, path: &Path) -> Result<Option<Option<String>>, DbError> {
        Ok(self
            .conn
            .query_row(
                "SELECT version FROM runners WHERE path = ?1",
                params![path.to_string_lossy()],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Records a signed-in (or signed-out) store account. `account_id` is
    /// the provider's id (a SteamID64 for Steam); tokens are never stored
    /// here, only the key they have in hearth-secrets.
    pub fn upsert_account(&self, a: &AccountRow) -> Result<(), DbError> {
        let now = unix_now();
        self.conn.execute(
            "INSERT INTO accounts (provider, account_id, display_name, state, secret_ref, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
             ON CONFLICT (provider, account_id) DO UPDATE SET
                 display_name = excluded.display_name, state = excluded.state,
                 secret_ref = excluded.secret_ref, updated_at = excluded.updated_at",
            params![a.provider.as_str(), a.account_id, a.display_name, a.state.as_str(), a.secret_ref, now],
        )?;
        Ok(())
    }

    /// Accounts of one provider, most recently updated first.
    pub fn accounts(&self, provider: ProviderId) -> Result<Vec<AccountRow>, DbError> {
        let mut st = self.conn.prepare(
            "SELECT account_id, display_name, state, secret_ref FROM accounts
             WHERE provider = ?1 ORDER BY updated_at DESC, id DESC",
        )?;
        let rows = st.query_map(params![provider.as_str()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?, r.get(3)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (account_id, display_name, state, secret_ref) = row?;
            out.push(AccountRow {
                provider,
                account_id,
                display_name,
                state: state.parse().unwrap_or(AuthState::SignedOut),
                secret_ref,
            });
        }
        Ok(out)
    }

    pub(crate) fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }
}

/// A row of the `accounts` table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
    pub provider: ProviderId,
    pub account_id: String,
    pub display_name: Option<String>,
    pub state: AuthState,
    pub secret_ref: Option<String>,
}

pub fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::RunnerKind;

    #[test]
    fn migrates_to_latest_with_foreign_keys() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(db.schema_version().unwrap(), Database::supported_version());
        let fk: i64 = db.connection().query_row("PRAGMA foreign_keys", [], |r| r.get(0)).unwrap();
        assert_eq!(fk, 1);
        let tables: i64 = db
            .connection()
            .query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(tables, 15); // 0004 added epic_games
    }

    #[test]
    fn reopening_a_file_does_not_reapply() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lib.sqlite3");
        drop(Database::open(&path).unwrap());
        let db = Database::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), Database::supported_version());
        let mode: String = db.connection().query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
        assert_eq!(mode, "wal");
    }

    #[test]
    fn refuses_a_newer_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lib.sqlite3");
        Connection::open(&path).unwrap().execute_batch("PRAGMA user_version = 99").unwrap();
        assert!(matches!(Database::open(&path), Err(DbError::TooNew { found: 99, .. })));
    }

    #[test]
    fn check_constraints_reject_bad_values() {
        let db = Database::open_in_memory().unwrap();
        let bad = db.connection().execute(
            "INSERT INTO games (provider, provider_game_id, title, category, added_at, updated_at)
             VALUES ('steam', '1', 'x', 'movie', 0, 0)",
            [],
        );
        assert!(bad.is_err());
    }

    #[test]
    fn accounts_upsert_and_list() {
        let db = Database::open_in_memory().unwrap();
        let mut a = AccountRow {
            provider: ProviderId::Steam,
            account_id: "76561198000000000".into(),
            display_name: Some("someone".into()),
            state: AuthState::SignedIn,
            secret_ref: Some("steam:refresh:someone".into()),
        };
        db.upsert_account(&a).unwrap();
        a.state = AuthState::SignedOut;
        a.secret_ref = None;
        db.upsert_account(&a).unwrap();
        let all = db.accounts(ProviderId::Steam).unwrap();
        assert_eq!(all, vec![a]);
        assert!(db.accounts(ProviderId::Epic).unwrap().is_empty());
    }

    #[test]
    fn upsert_runners_updates_version() {
        let mut db = Database::open_in_memory().unwrap();
        let mut r = RunnerRecord {
            kind: RunnerKind::ProtonCachyos,
            name: "proton-cachyos".into(),
            version: Some("1".into()),
            path: "/usr/local/proton-cachyos".into(),
            detected: true,
        };
        db.upsert_runners(std::slice::from_ref(&r)).unwrap();
        r.version = Some("2".into());
        db.upsert_runners(&[r.clone()]).unwrap();
        assert_eq!(db.runner_count().unwrap(), 1);
        assert_eq!(db.runner_version(&r.path).unwrap(), Some(Some("2".into())));
    }
}
