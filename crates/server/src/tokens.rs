//! API tokens: named bearer tokens, stored hashed.

use anyhow::{Result, bail};
use rusqlite::{Connection, OptionalExtension, params};

use crate::auth::{hash_secret, random_secret};
use crate::db;

/// Tokens start with this, so they're easy to recognize (and to scan for).
const PREFIX: &str = "invoicy_";

#[derive(Debug, Clone)]
pub struct Token {
    pub id: i64,
    pub name: String,
    pub created_at: String,
    pub last_used_at: Option<String>,
    pub revoked_at: Option<String>,
}

/// Create a token named `name`; returns its secret, which isn't stored.
pub fn create(conn: &Connection, name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 60 {
        bail!("the token name must be 1–60 characters");
    }
    let taken: bool = conn
        .query_row("SELECT 1 FROM api_tokens WHERE name = ?1", [name], |_| {
            Ok(())
        })
        .optional()?
        .is_some();
    if taken {
        bail!("a token named {name} already exists");
    }
    let secret = format!("{PREFIX}{}", random_secret());
    conn.execute(
        "INSERT INTO api_tokens (name, token_hash, created_at) VALUES (?1, ?2, ?3)",
        params![name, hash_secret(&secret), db::now()],
    )?;
    Ok(secret)
}

pub fn list(conn: &Connection) -> Result<Vec<Token>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, created_at, last_used_at, revoked_at FROM api_tokens
         ORDER BY revoked_at IS NOT NULL, name",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(Token {
            id: row.get(0)?,
            name: row.get(1)?,
            created_at: row.get(2)?,
            last_used_at: row.get(3)?,
            revoked_at: row.get(4)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Revoke a token; returns its name.
pub fn revoke(conn: &Connection, id: i64) -> Result<Option<String>> {
    let name: Option<String> = conn
        .query_row(
            "UPDATE api_tokens SET revoked_at = ?1 WHERE id = ?2 AND revoked_at IS NULL
             RETURNING name",
            params![db::now(), id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(name)
}

/// The name of the live token whose secret is `secret`, recording its use.
pub fn authenticate(conn: &Connection, secret: &str) -> Result<Option<String>> {
    if !secret.starts_with(PREFIX) {
        return Ok(None);
    }
    Ok(conn
        .query_row(
            "UPDATE api_tokens SET last_used_at = ?1
             WHERE token_hash = ?2 AND revoked_at IS NULL
             RETURNING name",
            params![db::now(), hash_secret(secret)],
            |row| row.get(0),
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    #[test]
    fn tokens_authenticate_until_revoked() {
        let db = Db::memory();
        let conn = db.conn();
        let secret = create(&conn, "agent").unwrap();
        assert!(secret.starts_with(PREFIX));
        assert!(create(&conn, "agent").is_err());

        assert_eq!(
            authenticate(&conn, &secret).unwrap().as_deref(),
            Some("agent")
        );
        assert_eq!(authenticate(&conn, "invoicy_nope").unwrap(), None);
        assert_eq!(authenticate(&conn, "").unwrap(), None);
        let token = &list(&conn).unwrap()[0];
        assert!(token.last_used_at.is_some());

        assert_eq!(revoke(&conn, token.id).unwrap().as_deref(), Some("agent"));
        assert_eq!(revoke(&conn, token.id).unwrap(), None);
        assert_eq!(authenticate(&conn, &secret).unwrap(), None);
    }
}
