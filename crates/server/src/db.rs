//! The SQLite database: opening it and keeping its schema up to date.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::Result;
use rusqlite::Connection;

/// Schema changes, applied in order. `PRAGMA user_version` records how many
/// have run; append new ones, never edit or reorder applied ones.
const MIGRATIONS: &[&str] = &[
    // 1: dashboard sessions and the activity log.
    "CREATE TABLE sessions (
        token_hash TEXT PRIMARY KEY,
        created_at TEXT NOT NULL,
        expires_at TEXT NOT NULL
    );
    CREATE TABLE activity (
        id INTEGER PRIMARY KEY,
        at TEXT NOT NULL,
        actor TEXT NOT NULL,
        action TEXT NOT NULL,
        profile TEXT,
        ok INTEGER NOT NULL,
        detail TEXT NOT NULL DEFAULT ''
    );
    CREATE INDEX activity_at ON activity (at);",
    // 2: profiles. An afip_c profile's issuer lives in its home on disk; a
    // generic profile's issuer is `company` (JSON).
    "CREATE TABLE profiles (
        id INTEGER PRIMARY KEY,
        slug TEXT NOT NULL UNIQUE,
        format TEXT NOT NULL CHECK (format IN ('afip_c', 'generic')),
        company TEXT NOT NULL DEFAULT '',
        created_at TEXT NOT NULL
    );",
    // 3: invoices. `record` is the invoice's TOML as the CLI writes it; the
    // other columns are read from it, to list and filter invoices by.
    "CREATE TABLE invoices (
        id INTEGER PRIMARY KEY,
        profile_id INTEGER NOT NULL REFERENCES profiles (id),
        status TEXT NOT NULL CHECK (status IN ('pending', 'issued', 'failed')),
        number TEXT,
        issue_date TEXT,
        client TEXT,
        total REAL,
        currency TEXT,
        cae TEXT,
        record TEXT,
        pdf BLOB,
        draft TEXT,
        source TEXT NOT NULL,
        error TEXT,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL
    );
    CREATE INDEX invoices_created ON invoices (created_at);
    -- A profile never issues the same number twice.
    CREATE UNIQUE INDEX invoices_number ON invoices (profile_id, number)
        WHERE status = 'issued';",
    // 4: drafts.
    "CREATE TABLE drafts (
        id INTEGER PRIMARY KEY,
        profile_id INTEGER NOT NULL REFERENCES profiles (id),
        name TEXT NOT NULL,
        toml TEXT NOT NULL,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        UNIQUE (profile_id, name)
    );",
    // 5: API tokens, and the idempotency key of the API request that
    // created an invoice.
    "CREATE TABLE api_tokens (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        token_hash TEXT NOT NULL UNIQUE,
        created_at TEXT NOT NULL,
        last_used_at TEXT,
        revoked_at TEXT
    );
    ALTER TABLE invoices ADD COLUMN idempotency_key TEXT;
    CREATE UNIQUE INDEX invoices_idempotency ON invoices (idempotency_key)
        WHERE idempotency_key IS NOT NULL;",
    // 6: the issue date as a date (YYYY-MM-DD), to group invoices by month.
    // Filled in for existing invoices by invoices::backfill_issued_on.
    "ALTER TABLE invoices ADD COLUMN issued_on TEXT;
    CREATE INDEX invoices_issued_on ON invoices (issued_on);",
];

/// A shared connection. Every query is short, and there is one user: a single
/// connection behind a mutex is all the concurrency this needs.
#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    #[cfg(test)]
    pub fn memory() -> Self {
        Self::init(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        migrate(&mut conn)?;
        Ok(Self(Arc::new(Mutex::new(conn))))
    }

    pub fn conn(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves no half-applied state behind
        // (SQLite rolls back unfinished transactions), so keep going.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let applied: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(applied as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", i as i64 + 1)?;
        tx.commit()?;
    }
    Ok(())
}

/// Now, as stored in the database: RFC 3339 in UTC, so text order is time order.
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// A stored timestamp as Argentine local time (UTC−03:00), for display.
pub fn display_time(stored: &str) -> String {
    let offset = chrono::FixedOffset::west_opt(3 * 3600).expect("valid offset");
    chrono::DateTime::parse_from_rfc3339(stored)
        .map(|t| {
            t.with_timezone(&offset)
                .format("%d/%m/%Y %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| stored.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_run_once() {
        let db = Db::memory();
        let mut conn = db.conn();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version as usize, MIGRATIONS.len());
        migrate(&mut conn).unwrap();
    }

    #[test]
    fn times_display_in_argentina() {
        assert_eq!(display_time("2026-12-22T15:30:00Z"), "22/12/2026 12:30");
        assert_eq!(display_time("garbage"), "garbage");
    }
}
