//! The activity log: every action, successful or not.

use anyhow::Result;
use rusqlite::{Connection, params};

/// Who did something.
#[derive(Debug, Clone)]
pub enum Actor {
    /// The user, on the dashboard.
    Dashboard,
    /// A request authenticated with the named API token.
    Token(String),
    /// `invoicy-server import`.
    Import,
}

impl Actor {
    pub fn label(&self) -> String {
        match self {
            Actor::Dashboard => "dashboard".into(),
            Actor::Token(name) => format!("token:{name}"),
            Actor::Import => "import".into(),
        }
    }
}

pub struct Entry {
    pub at: String,
    pub actor: String,
    pub action: String,
    pub profile: Option<String>,
    pub ok: bool,
    pub detail: String,
}

/// Record an action. Logging must never make the action itself fail, so
/// errors are only reported on stderr.
pub fn log(
    conn: &Connection,
    actor: &Actor,
    action: &str,
    profile: Option<&str>,
    ok: bool,
    detail: &str,
) {
    let result = conn.execute(
        "INSERT INTO activity (at, actor, action, profile, ok, detail)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![crate::db::now(), actor.label(), action, profile, ok, detail],
    );
    if let Err(e) = result {
        eprintln!("activity log: {e}");
    }
}

/// The most recent entries, newest first.
pub fn recent(conn: &Connection, limit: u32) -> Result<Vec<Entry>> {
    let mut stmt = conn.prepare(
        "SELECT at, actor, action, profile, ok, detail FROM activity
         ORDER BY id DESC LIMIT ?1",
    )?;
    let rows = stmt.query_map([limit], |row| {
        Ok(Entry {
            at: row.get(0)?,
            actor: row.get(1)?,
            action: row.get(2)?,
            profile: row.get(3)?,
            ok: row.get(4)?,
            detail: row.get(5)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}
