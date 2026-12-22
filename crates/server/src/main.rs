//! invoicy-server: keeps invoicy's profiles, drafts and invoices, issues
//! invoices, and serves a dashboard and an HTTP API. See docs/server.md.

mod activity;
mod api;
mod app;
mod auth;
mod config;
mod db;
mod drafts;
mod import;
mod invoices;
mod issue;
mod profiles;
mod stats;
mod tokens;
mod web;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};

use crate::config::Config;
use crate::db::Db;

#[derive(Parser)]
#[command(name = "invoicy-server", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Serve the dashboard and the API (the default).
    Serve,
    /// Import a CLI home, output directory and drafts into a profile.
    ///
    /// With --home, creates an afip_c profile from the home (emisor.toml,
    /// certificate, key, login cache). Without it, creates a generic profile
    /// whose company is the most recent invoice's in --history. If the
    /// profile exists, only adds the invoices it doesn't have.
    Import {
        /// Profile name (lowercase letters, digits, - and _).
        #[arg(long)]
        profile: String,
        /// A CLI AFIP home (the directory with emisor.toml).
        #[arg(long)]
        home: Option<PathBuf>,
        /// A CLI output directory: every invoice-*.toml (and its PDF) in it.
        #[arg(long)]
        history: Option<PathBuf>,
        /// CLI drafts (TOML files) to add as the profile's drafts, named
        /// after the file. Their home/output keys and the issuer the profile
        /// provides are dropped.
        #[arg(long = "draft", value_name = "FILE")]
        drafts: Vec<PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command.unwrap_or(Command::Serve) {
        Command::Serve => serve(),
        Command::Import {
            profile,
            home,
            history,
            drafts,
        } => {
            let data_dir = Config::data_dir()?;
            let db = open_db(&data_dir)?;
            let conn = db.conn();
            if home.is_some() || history.is_some() {
                import::run(
                    &conn,
                    &data_dir,
                    &profile,
                    home.as_deref(),
                    history.as_deref(),
                )?;
            } else if drafts.is_empty() {
                anyhow::bail!("pass --home, --history and/or --draft");
            }
            import::drafts(&conn, &profile, &drafts)
        }
    }
}

fn open_db(data_dir: &std::path::Path) -> Result<Db> {
    Db::open(&data_dir.join("invoicy.db"))
}

#[tokio::main]
async fn serve() -> Result<()> {
    let config = Config::from_env()?;
    let db = open_db(&config.data_dir)?;
    profiles::fix_home_paths(&db.conn(), &config.data_dir)?;
    invoices::backfill_issued_on(&db.conn())?;
    let listen = config.listen;
    println!(
        "invoicy-server: data in {}, listening on http://{listen}",
        config.data_dir.display()
    );
    let app = app::router(app::AppState::new(db, config));
    let listener = tokio::net::TcpListener::bind(listen).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
