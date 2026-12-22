//! Profiles: the personas that issue invoices.
//!
//! An `afip_c` profile owns an AFIP home under `<data>/homes/<slug>/`, laid
//! out like the CLI's `--home` (`emisor.toml`, `certs/`, `cache/`), so the
//! invoicy library reads it as it would for the CLI. A `generic` profile holds
//! the `[company]` block its invoices are issued from.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use afip::Environment;
use anyhow::{Context, Result, anyhow, bail};
use invoicy::emisor::EmisorProfile;
use rusqlite::{Connection, OptionalExtension, params};
use schema::generic::Company;

/// The invoice format a profile issues.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    AfipC,
    Generic,
}

impl Format {
    pub fn as_str(self) -> &'static str {
        match self {
            Format::AfipC => "afip_c",
            Format::Generic => "generic",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "afip_c" => Ok(Format::AfipC),
            "generic" => Ok(Format::Generic),
            other => bail!("unknown format {other}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Profile {
    pub id: i64,
    pub slug: String,
    pub format: Format,
    /// `generic` only: the issuer, as JSON.
    pub(crate) company: String,
}

impl Profile {
    /// The AFIP home (`afip_c` profiles).
    pub fn home(&self, data_dir: &Path) -> PathBuf {
        homes_dir(data_dir).join(&self.slug)
    }

    /// The issuer of a `generic` profile.
    pub fn company(&self) -> Result<Company> {
        serde_json::from_str(&self.company).context("reading the profile's company")
    }

    /// The issuer profile (`emisor.toml`) of an `afip_c` profile.
    pub fn emisor(&self, data_dir: &Path) -> Result<EmisorProfile> {
        EmisorProfile::load(&self.home(data_dir)).map_err(|e| anyhow!("{e}"))
    }

    /// What the dashboard calls the profile besides its slug.
    pub fn display_name(&self, data_dir: &Path) -> String {
        match self.format {
            Format::AfipC => match self.emisor(data_dir) {
                Ok(emisor) => format!(
                    "{} · {}",
                    emisor.razon_social,
                    environment_label(emisor.environment)
                ),
                Err(_) => "(emisor.toml missing)".into(),
            },
            Format::Generic => self.company().map(|c| c.name).unwrap_or_default(),
        }
    }
}

pub fn environment_label(environment: Environment) -> &'static str {
    match environment {
        Environment::Homologacion => "homologación",
        Environment::Produccion => "producción",
    }
}

pub fn homes_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("homes")
}

/// Slugs name profiles in URLs, the API and directories: lowercase letters,
/// digits, `-` and `_`.
pub fn check_slug(slug: &str) -> Result<()> {
    let valid = !slug.is_empty()
        && slug.len() <= 40
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if !valid {
        bail!("the name must be 1–40 lowercase letters, digits, - or _");
    }
    Ok(())
}

fn from_row(row: &rusqlite::Row) -> rusqlite::Result<(i64, String, String, String)> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
}

fn build((id, slug, format, company): (i64, String, String, String)) -> Result<Profile> {
    Ok(Profile {
        id,
        slug,
        format: Format::parse(&format)?,
        company,
    })
}

pub fn list(conn: &Connection) -> Result<Vec<Profile>> {
    let mut stmt = conn.prepare("SELECT id, slug, format, company FROM profiles ORDER BY slug")?;
    let rows = stmt.query_map([], from_row)?;
    rows.map(|row| build(row?)).collect()
}

pub fn get(conn: &Connection, slug: &str) -> Result<Option<Profile>> {
    conn.query_row(
        "SELECT id, slug, format, company FROM profiles WHERE slug = ?1",
        [slug],
        from_row,
    )
    .optional()?
    .map(build)
    .transpose()
}

fn insert(conn: &Connection, slug: &str, format: Format, company: &str) -> Result<Profile> {
    check_slug(slug)?;
    if get(conn, slug)?.is_some() {
        bail!("a profile named {slug} already exists");
    }
    conn.execute(
        "INSERT INTO profiles (slug, format, company, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![slug, format.as_str(), company, crate::db::now()],
    )?;
    Ok(get(conn, slug)?.expect("just inserted"))
}

/// Create a `generic` profile.
pub fn create_generic(conn: &Connection, slug: &str, company: &Company) -> Result<Profile> {
    insert(
        conn,
        slug,
        Format::Generic,
        &serde_json::to_string(company)?,
    )
}

pub fn set_company(conn: &Connection, profile: &Profile, company: &Company) -> Result<()> {
    conn.execute(
        "UPDATE profiles SET company = ?1 WHERE id = ?2",
        params![serde_json::to_string(company)?, profile.id],
    )?;
    Ok(())
}

/// Create an `afip_c` profile and its home. `emisor`'s certificate and key
/// paths are replaced with the home's.
pub fn create_afip(
    conn: &Connection,
    data_dir: &Path,
    slug: &str,
    mut emisor: EmisorProfile,
) -> Result<Profile> {
    check_slug(slug)?;
    let home = homes_dir(data_dir).join(slug);
    if home.join("emisor.toml").exists() {
        bail!("{} already exists", home.display());
    }
    std::fs::create_dir_all(home.join("certs"))?;
    set_home_paths(&mut emisor, &home);
    emisor.save(&home).map_err(|e| anyhow!("{e}"))?;
    insert(conn, slug, Format::AfipC, "")
}

/// Point the profile's certificate and key at `<home>/certs/invoicy.{crt,key}`.
pub fn set_home_paths(emisor: &mut EmisorProfile, home: &Path) {
    emisor.cert_path = cert_path(home);
    emisor.key_path = key_path(home);
}

pub fn cert_path(home: &Path) -> PathBuf {
    home.join("certs/invoicy.crt")
}

pub fn key_path(home: &Path) -> PathBuf {
    home.join("certs/invoicy.key")
}

pub fn csr_path(home: &Path) -> PathBuf {
    home.join("certs/invoicy.csr")
}

/// Make every `afip_c` profile's certificate and key paths point into its
/// home, wherever the data directory is now (e.g. mounted elsewhere in a
/// container than where it was created).
pub fn fix_home_paths(conn: &Connection, data_dir: &Path) -> Result<()> {
    for profile in list(conn)? {
        if profile.format != Format::AfipC {
            continue;
        }
        let home = profile.home(data_dir);
        let Ok(mut emisor) = EmisorProfile::load(&home) else {
            continue;
        };
        if emisor.cert_path != cert_path(&home) || emisor.key_path != key_path(&home) {
            set_home_paths(&mut emisor, &home);
            emisor.save(&home).map_err(|e| anyhow!("{e}"))?;
        }
    }
    Ok(())
}

/// Write a private key (owner-only permissions on Unix).
pub fn write_private_key(path: &Path, pem: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, pem)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// The state of an `afip_c` profile's certificate.
pub enum Certificate {
    /// No private key yet: generate one (and its CSR).
    NoKey,
    /// A key and CSR, waiting for the certificate ARCA issues for it.
    Awaiting,
    /// A certificate that doesn't belong to the key.
    Mismatch,
    Ready(afip::cert::CertificateInfo),
}

pub fn certificate(home: &Path) -> Certificate {
    let Ok(key) = std::fs::read(key_path(home)) else {
        return Certificate::NoKey;
    };
    let Ok(cert) = std::fs::read(cert_path(home)) else {
        return Certificate::Awaiting;
    };
    match afip::cert::certificate_matches_key(&cert, &key) {
        Ok(true) => match afip::cert::certificate_info(&cert) {
            Ok(info) => Certificate::Ready(info),
            Err(_) => Certificate::Mismatch,
        },
        _ => Certificate::Mismatch,
    }
}

/// One lock per profile, held while talking to AFIP: a profile logs in to
/// WSAA, caches its ticket and takes voucher numbers one request at a time.
#[derive(Default)]
pub struct AfipLocks(Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>);

impl AfipLocks {
    pub fn get(&self, slug: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.0.lock().unwrap_or_else(|e| e.into_inner());
        locks.entry(slug.to_string()).or_default().clone()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::db::Db;

    pub fn emisor() -> EmisorProfile {
        EmisorProfile {
            cuit: 20111111112,
            razon_social: "Test".into(),
            domicilio_comercial: String::new(),
            condicion_iva: "Responsable Monotributo".into(),
            ingresos_brutos: String::new(),
            inicio_actividades: String::new(),
            punto_venta: 3,
            environment: Environment::Homologacion,
            cert_path: "elsewhere.crt".into(),
            key_path: "elsewhere.key".into(),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("invoicy-server-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn slugs_are_lowercase_names() {
        assert!(check_slug("tomi").is_ok());
        assert!(check_slug("acme-2_b").is_ok());
        for bad in ["", "Tomi", "a b", "../x", "ñ", &"a".repeat(41)] {
            assert!(check_slug(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn afip_profiles_live_in_their_home() {
        let db = Db::memory();
        let data = scratch("afip");
        let conn = db.conn();
        let profile = create_afip(&conn, &data, "tomi", emisor()).unwrap();
        assert_eq!(profile.format, Format::AfipC);

        let home = profile.home(&data);
        let loaded = profile.emisor(&data).unwrap();
        assert_eq!(loaded.cert_path, home.join("certs/invoicy.crt"));
        assert!(matches!(certificate(&home), Certificate::NoKey));
        assert!(profile.display_name(&data).contains("homologación"));

        // The same name can't be taken twice.
        assert!(create_afip(&conn, &data, "tomi", emisor()).is_err());
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn home_paths_follow_the_data_directory() {
        let db = Db::memory();
        let data = scratch("moved");
        let conn = db.conn();
        let profile = create_afip(&conn, &data, "luchi", emisor()).unwrap();
        let home = profile.home(&data);
        let mut moved = profile.emisor(&data).unwrap();
        moved.cert_path = "/old/place/invoicy.crt".into();
        moved.save(&home).unwrap();

        fix_home_paths(&conn, &data).unwrap();
        assert_eq!(profile.emisor(&data).unwrap().cert_path, cert_path(&home));
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn generic_profiles_hold_their_company() {
        let db = Db::memory();
        let conn = db.conn();
        let company = Company {
            name: "Acme".into(),
            address: "1 St".into(),
            address2: String::new(),
            city_state_zip: "NY".into(),
            country: "US".into(),
        };
        let profile = create_generic(&conn, "acme", &company).unwrap();
        assert_eq!(
            get(&conn, "acme").unwrap().unwrap().company().unwrap().name,
            "Acme"
        );
        assert_eq!(profile.display_name(Path::new("/")), "Acme");
        assert_eq!(list(&conn).unwrap().len(), 1);
    }
}
