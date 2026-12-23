//! Server configuration, read from the environment.

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};

#[derive(Debug, Clone)]
pub struct Config {
    /// Dashboard user (`INVOICY_USER`).
    pub user: String,
    /// Dashboard password (`INVOICY_PASSWORD`).
    pub password: String,
    /// Where the database and the AFIP homes live (`INVOICY_DATA`), absolute.
    pub data_dir: PathBuf,
    /// Address to listen on (`INVOICY_LISTEN`).
    pub listen: SocketAddr,
    /// Mark the session cookie `Secure` (`INVOICY_SECURE_COOKIE`): set it when
    /// the dashboard is served over HTTPS.
    pub secure_cookie: bool,
}

impl Config {
    /// The data directory alone, for commands that don't serve the dashboard.
    pub fn data_dir() -> Result<PathBuf> {
        let dir = PathBuf::from(std::env::var("INVOICY_DATA").unwrap_or_else(|_| "data".into()));
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("creating the data directory {}", dir.display()))?;
        // Absolute, so the paths written into AFIP profiles don't depend on
        // the directory the server is started from.
        Ok(std::fs::canonicalize(&dir)?)
    }

    pub fn from_env() -> Result<Self> {
        let required = |name: &str| match std::env::var(name) {
            Ok(value) if !value.is_empty() => Ok(value),
            _ => bail!("{name} must be set"),
        };
        let listen = std::env::var("INVOICY_LISTEN").unwrap_or_else(|_| "0.0.0.0:8080".into());
        Ok(Self {
            user: required("INVOICY_USER")?,
            password: required("INVOICY_PASSWORD")?,
            data_dir: Self::data_dir()?,
            listen: listen
                .parse()
                .with_context(|| format!("INVOICY_LISTEN is not an address: {listen}"))?,
            secure_cookie: matches!(
                std::env::var("INVOICY_SECURE_COOKIE").as_deref(),
                Ok("1" | "true" | "yes")
            ),
        })
    }
}
