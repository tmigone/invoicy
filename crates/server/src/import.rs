//! `invoicy-server import`: bring a CLI home and its output directory in.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result, anyhow, bail};
use invoicy::emisor::EmisorProfile;
use rusqlite::Connection;
use schema::generic::Company;

use crate::activity::{self, Actor};
use crate::invoices::{self, Facts, Recorded};
use crate::profiles::{self, Format, Profile};

/// One record found in the history directory.
struct Found {
    format: Format,
    facts: Facts,
    /// `generic` records: the issuer.
    company: Option<Company>,
    record: String,
    pdf: Option<Vec<u8>>,
    modified: SystemTime,
    path: PathBuf,
}

/// Import into profile `slug`:
/// - `home`: a CLI AFIP home (`emisor.toml`, `certs/`, `cache/`); creates an
///   `afip_c` profile from it.
/// - `history`: an output directory; every `invoice-*.toml` in it becomes an
///   issued invoice, with the PDF beside it. Without `home`, it creates a
///   `generic` profile whose company is the most recent invoice's.
///
/// Importing into an existing profile only adds the invoices it doesn't have.
pub fn run(
    conn: &Connection,
    data_dir: &Path,
    slug: &str,
    home: Option<&Path>,
    history: Option<&Path>,
) -> Result<()> {
    let found = match history {
        Some(dir) => read_history(dir)?,
        None => Vec::new(),
    };

    let profile = match (profiles::get(conn, slug)?, home) {
        (Some(profile), _) => {
            println!(
                "Profile {slug} exists ({}): adding its history.",
                profile.format.as_str()
            );
            profile
        }
        (None, Some(home)) => {
            let profile = import_home(conn, data_dir, slug, home)?;
            println!("Created afip_c profile {slug} from {}.", home.display());
            profile
        }
        (None, None) => {
            let Some(latest) = found.iter().rev().find_map(|f| f.company.as_ref()) else {
                bail!(
                    "--history has no generic invoices to take the company from; pass --home for an AFIP profile"
                );
            };
            let profile = profiles::create_generic(conn, slug, latest)?;
            println!("Created generic profile {slug} (company: {}).", latest.name);
            profile
        }
    };
    activity::log(conn, &Actor::Import, "import profile", Some(slug), true, "");

    let (mut imported, mut skipped) = (0, 0);
    for f in &found {
        let number = &f.facts.number;
        let why_not = if f.format != profile.format {
            Some(format!("a {} invoice", f.format.as_str()))
        } else if invoices::number_taken(conn, profile.id, number)? {
            Some(format!("number {number} is already in the profile"))
        } else {
            None
        };
        if let Some(why) = why_not {
            println!("  skipped {}: {why}", f.path.display());
            skipped += 1;
            continue;
        }
        let created_at = chrono::DateTime::<chrono::Utc>::from(f.modified)
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        invoices::insert_issued(
            conn,
            Recorded {
                profile_id: profile.id,
                record: &f.record,
                pdf: f.pdf.as_deref(),
                source: &Actor::Import.label(),
                created_at: &created_at,
            },
        )?;
        imported += 1;
    }
    if history.is_some() {
        let detail = format!("{imported} invoices imported, {skipped} skipped");
        activity::log(
            conn,
            &Actor::Import,
            "import history",
            Some(slug),
            true,
            &detail,
        );
        println!("{detail}.");
    }
    Ok(())
}

/// Add CLI drafts to profile `slug`, each named after its file (`acme.toml`
/// → `acme`). What the profile decides or provides is dropped: `home`,
/// `output` and, for a generic profile, `[company]`.
pub fn drafts(conn: &Connection, slug: &str, files: &[PathBuf]) -> Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    let profile = profiles::get(conn, slug)?
        .ok_or_else(|| anyhow!("no profile named {slug}: import its home or history first"))?;
    for file in files {
        let raw =
            std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
        let mut value: toml::Value =
            toml::from_str(&raw).with_context(|| format!("{} isn't TOML", file.display()))?;
        if let Some(root) = value.as_table_mut() {
            root.remove("home");
            root.remove("output");
            if profile.format == Format::Generic {
                root.remove("company");
            }
        }
        let name = file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_lowercase()
            .replace([' ', '.'], "-");
        crate::drafts::save(conn, &profile, &name, &toml::to_string_pretty(&value)?)
            .with_context(|| format!("importing {}", file.display()))?;
        activity::log(
            conn,
            &Actor::Import,
            "import draft",
            Some(slug),
            true,
            &name,
        );
        println!("Draft {name} saved to {slug}.");
    }
    Ok(())
}

/// Copy a CLI home into a new `afip_c` profile: `emisor.toml`, the key,
/// certificate and CSR, and the WSAA ticket cache.
fn import_home(conn: &Connection, data_dir: &Path, slug: &str, home: &Path) -> Result<Profile> {
    let emisor = EmisorProfile::load(home).map_err(|e| anyhow!("{e}"))?;
    // The CLI stores paths as given to `afip configure`; they may be relative
    // to wherever it ran. Fall back to the usual place in the home.
    let pick = |configured: &Path, usual: PathBuf| {
        if configured.exists() {
            configured.to_path_buf()
        } else {
            usual
        }
    };
    let key = pick(&emisor.key_path, home.join("certs/invoicy.key"));
    let cert = pick(&emisor.cert_path, home.join("certs/invoicy.crt"));
    let csr = key.with_extension("csr");

    let profile = profiles::create_afip(conn, data_dir, slug, emisor)?;
    let new_home = profile.home(data_dir);
    if key.exists() {
        let pem =
            std::fs::read_to_string(&key).with_context(|| format!("reading {}", key.display()))?;
        profiles::write_private_key(&profiles::key_path(&new_home), &pem)?;
    }
    for (from, to) in [
        (cert, profiles::cert_path(&new_home)),
        (csr, profiles::csr_path(&new_home)),
    ] {
        if from.exists() {
            std::fs::copy(&from, &to).with_context(|| format!("copying {}", from.display()))?;
        }
    }
    let cache = home.join("cache");
    if cache.is_dir() {
        std::fs::create_dir_all(new_home.join("cache"))?;
        for entry in std::fs::read_dir(&cache)? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                std::fs::copy(entry.path(), new_home.join("cache").join(entry.file_name()))?;
            }
        }
    }
    Ok(profile)
}

/// Every `invoice-*.toml` in `dir`, oldest first.
fn read_history(dir: &Path) -> Result<Vec<Found>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !(name.starts_with("invoice-") && name.ends_with(".toml")) {
            continue;
        }
        let record = std::fs::read_to_string(&path)?;
        let not_a_record = || format!("{} is not an invoice record", path.display());
        let facts = Facts::from_record(&record).with_context(not_a_record)?;
        let value: toml::Value = toml::from_str(&record).with_context(not_a_record)?;
        let format = Format::parse(value.get("format").and_then(|f| f.as_str()).unwrap_or(""))?;
        let company = match format {
            Format::Generic => Some(
                value
                    .get("company")
                    .cloned()
                    .ok_or_else(|| anyhow!("{} has no [company]", path.display()))?
                    .try_into()
                    .with_context(not_a_record)?,
            ),
            Format::AfipC => None,
        };
        let pdf = std::fs::read(path.with_extension("pdf")).ok();
        let modified = std::fs::metadata(&path)?.modified()?;
        found.push(Found {
            format,
            facts,
            company,
            record,
            pdf,
            modified,
            path,
        });
    }
    found.sort_by_key(|f| f.modified);
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("invoicy-import-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn generic_record(number: &str, company: &str) -> String {
        format!(
            r#"format = "generic"
            [company]
            name = "{company}"
            address = ""
            address2 = ""
            city_state_zip = ""
            country = ""
            [client]
            name = "Client"
            address = ""
            address2 = ""
            city_state_zip = ""
            country = ""
            [invoice]
            number = "{number}"
            date = "Dec 1 2026"
            due_date = "Dec 15 2026"
            currency = "USD"
            [[items]]
            description = "Work"
            rate = 100.0
            "#
        )
    }

    #[test]
    fn generic_history_creates_the_profile_once() {
        let db = Db::memory();
        let conn = db.conn();
        let data = scratch("data");
        let history = scratch("history");
        std::fs::write(
            history.join("invoice-1.toml"),
            generic_record("1", "Old Name"),
        )
        .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(
            history.join("invoice-2.toml"),
            generic_record("2", "New Name"),
        )
        .unwrap();
        std::fs::write(history.join("invoice-2.pdf"), b"%PDF-fake").unwrap();
        std::fs::write(history.join("notes.toml"), "x = 1").unwrap();

        run(&conn, &data, "acme", None, Some(&history)).unwrap();
        let profile = profiles::get(&conn, "acme").unwrap().unwrap();
        assert_eq!(profile.company().unwrap().name, "New Name");
        let list = invoices::list(&conn, &Default::default()).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].number.as_deref(), Some("2"));
        assert!(list[0].has_pdf && !list[1].has_pdf);

        // Again: nothing new.
        run(&conn, &data, "acme", None, Some(&history)).unwrap();
        assert_eq!(invoices::list(&conn, &Default::default()).unwrap().len(), 2);
    }

    #[test]
    fn drafts_drop_what_the_profile_provides() {
        let db = Db::memory();
        let conn = db.conn();
        let data = scratch("drafts-data");
        let history = scratch("drafts-history");
        std::fs::write(history.join("invoice-1.toml"), generic_record("1", "Acme")).unwrap();
        run(&conn, &data, "acme", None, Some(&history)).unwrap();

        let file = history.join("Acme Monthly.toml");
        std::fs::write(
            &file,
            format!("home = \"~/x\"\n{}", generic_record("2", "Acme")),
        )
        .unwrap();
        drafts(&conn, "acme", &[file]).unwrap();
        let draft = crate::drafts::get(&conn, "acme", "acme-monthly")
            .unwrap()
            .unwrap();
        assert!(!draft.toml.contains("home") && !draft.toml.contains("[company]"));

        assert!(drafts(&conn, "nobody", &[history.join("invoice-1.toml")]).is_err());
    }

    #[test]
    fn afip_homes_are_copied_with_their_certificates() {
        let db = Db::memory();
        let conn = db.conn();
        let data = scratch("afip-data");
        let home = scratch("afip-home");
        let mut emisor = crate::profiles::tests::emisor();
        emisor.cert_path = home.join("certs/invoicy.crt");
        emisor.key_path = home.join("certs/invoicy.key");
        emisor.save(&home).unwrap();
        std::fs::create_dir_all(home.join("certs")).unwrap();
        std::fs::write(&emisor.key_path, "KEY").unwrap();
        std::fs::write(&emisor.cert_path, "CERT").unwrap();
        std::fs::create_dir_all(home.join("cache")).unwrap();
        std::fs::write(home.join("cache/wsaa-homo-wsfe.json"), "{}").unwrap();

        run(&conn, &data, "tomi", Some(&home), None).unwrap();
        let profile = profiles::get(&conn, "tomi").unwrap().unwrap();
        let new_home = profile.home(&data);
        assert_eq!(
            std::fs::read_to_string(profiles::key_path(&new_home)).unwrap(),
            "KEY"
        );
        assert_eq!(
            std::fs::read_to_string(profiles::cert_path(&new_home)).unwrap(),
            "CERT"
        );
        assert!(new_home.join("cache/wsaa-homo-wsfe.json").exists());
        assert_eq!(
            profile.emisor(&data).unwrap().key_path,
            profiles::key_path(&new_home)
        );
    }
}
