//! Drafts: named, reusable invoice drafts of a profile.
//!
//! A draft is written like a CLI draft, minus what its profile provides: the
//! issuer (`[emisor]` for `afip_c`, `[company]` for `generic`) and the
//! `home` / `output` keys.

use anyhow::{Result, bail};
use rusqlite::{Connection, OptionalExtension, params};
use toml::Value;

use crate::profiles::{Format, Profile};

#[derive(Debug, Clone)]
pub struct Draft {
    pub profile: String,
    pub name: String,
    pub toml: String,
    pub updated_at: String,
}

fn from_row(row: &rusqlite::Row) -> rusqlite::Result<Draft> {
    Ok(Draft {
        profile: row.get(0)?,
        name: row.get(1)?,
        toml: row.get(2)?,
        updated_at: row.get(3)?,
    })
}

/// Drafts of `profile` (or all), by profile and name.
pub fn list(conn: &Connection, profile: Option<&str>) -> Result<Vec<Draft>> {
    let mut stmt = conn.prepare(
        "SELECT p.slug, d.name, d.toml, d.updated_at FROM drafts d
         JOIN profiles p ON p.id = d.profile_id
         WHERE ?1 IS NULL OR p.slug = ?1
         ORDER BY p.slug, d.name",
    )?;
    let rows = stmt.query_map([profile], from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get(conn: &Connection, profile: &str, name: &str) -> Result<Option<Draft>> {
    Ok(conn
        .query_row(
            "SELECT p.slug, d.name, d.toml, d.updated_at FROM drafts d
             JOIN profiles p ON p.id = d.profile_id
             WHERE p.slug = ?1 AND d.name = ?2",
            [profile, name],
            from_row,
        )
        .optional()?)
}

/// Create or replace a draft. Fails on what can never be issued (invalid
/// TOML, another format, keys the profile provides); see [`completeness`]
/// for what a draft may still lack.
pub fn save(conn: &Connection, profile: &Profile, name: &str, toml: &str) -> Result<()> {
    crate::profiles::check_slug(name)?;
    check(profile, toml)?;
    let now = crate::db::now();
    conn.execute(
        "INSERT INTO drafts (profile_id, name, toml, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?4)
         ON CONFLICT (profile_id, name) DO UPDATE SET toml = ?3, updated_at = ?4",
        params![profile.id, name, toml, now],
    )?;
    Ok(())
}

pub fn delete(conn: &Connection, profile: &Profile, name: &str) -> Result<bool> {
    Ok(conn.execute(
        "DELETE FROM drafts WHERE profile_id = ?1 AND name = ?2",
        params![profile.id, name],
    )? > 0)
}

/// Parse a draft (stored or inline) of `profile` and complete it with what the
/// profile provides, ready for [`invoicy::invoice::build`].
pub fn prepare(profile: &Profile, toml: &str) -> Result<Value> {
    let mut value: Value = toml::from_str(toml)?;
    let Some(root) = value.as_table_mut() else {
        bail!("a draft is a TOML table");
    };
    for key in ["home", "output"] {
        if root.contains_key(key) {
            bail!(
                "`{key}` isn't allowed: the profile decides who issues the invoice and where it's kept"
            );
        }
    }
    match root.get("format").map(|f| f.as_str()) {
        None => {
            root.insert("format".into(), profile.format.as_str().into());
        }
        Some(Some(format)) if format == profile.format.as_str() => {}
        Some(other) => bail!(
            "this profile issues {} invoices, not {}",
            profile.format.as_str(),
            other.unwrap_or("?")
        ),
    }
    if profile.format == Format::Generic {
        if root.contains_key("company") {
            bail!("[company] comes from the profile; remove it from the draft");
        }
        root.insert("company".into(), Value::try_from(profile.company()?)?);
    }
    Ok(value)
}

fn check(profile: &Profile, toml: &str) -> Result<()> {
    prepare(profile, toml).map(|_| ())
}

/// Why a draft isn't a complete invoice yet (e.g. a missing field that
/// `set` will provide when issuing), or `None` if it is one.
pub fn completeness(profile: &Profile, toml: &str) -> Option<String> {
    let value = match prepare(profile, toml) {
        Ok(value) => value,
        Err(e) => return Some(e.to_string()),
    };
    invoicy::invoice::build(value, &[])
        .err()
        .map(|e| e.to_string().trim().to_string())
}

/// A starting point for a new draft of `format`.
pub fn template(format: Format) -> &'static str {
    match format {
        Format::AfipC => {
            r#"format = "afip_c"

[receptor]
nombre = "Cliente SA"
domicilio = "Calle Falsa 123"
condicion_iva = "responsable_inscripto"
doc_tipo = "cuit"
doc_nro = 30123456789
condicion_venta = "Cuenta Corriente"

[comprobante]
concepto = "servicios"
periodo_desde = "01/12/2026"
periodo_hasta = "31/12/2026"

[[items]]
codigo = "1"
descripcion = "Servicios profesionales"
cantidad = 1.0
unidad = "unidades"
precio_unitario = 50000.00
"#
        }
        Format::Generic => {
            r#"format = "generic"

[client]
name = "Client Inc"
address = "456 Commerce St"
address2 = ""
city_state_zip = "Los Angeles, CA, 90001"
country = "United States"
tax_id = "12-3456789"

[invoice]
number = "INV-001"
date = "Dec 1 2026"
due_date = "Dec 15 2026"
currency = "USD"

[[items]]
description = "Consulting Services"
rate = 5000.00
"#
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::profiles;
    use schema::generic::Company;

    fn generic(conn: &Connection) -> Profile {
        let company = Company {
            name: "Acme".into(),
            address: String::new(),
            address2: String::new(),
            city_state_zip: String::new(),
            country: String::new(),
        };
        profiles::create_generic(conn, "acme", &company).unwrap()
    }

    #[test]
    fn templates_are_complete_drafts() {
        let db = Db::memory();
        let conn = db.conn();
        let profile = generic(&conn);
        assert_eq!(completeness(&profile, template(Format::Generic)), None);
        // An afip_c draft only becomes an invoice with its issuer: building it
        // checks the draft's own fields.
        let afip = Profile {
            format: Format::AfipC,
            ..profile
        };
        assert_eq!(completeness(&afip, template(Format::AfipC)), None);
    }

    #[test]
    fn the_profile_provides_the_issuer() {
        let db = Db::memory();
        let conn = db.conn();
        let profile = generic(&conn);
        let value = prepare(&profile, "[invoice]\nnumber = \"1\"").unwrap();
        assert_eq!(value["format"].as_str(), Some("generic"));
        assert_eq!(value["company"]["name"].as_str(), Some("Acme"));

        for bad in [
            "[company]\nname = \"Other\"",
            "home = \"~/invoicy/ana\"",
            "output = \"x\"",
            "format = \"afip_c\"",
            "not toml",
        ] {
            assert!(prepare(&profile, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn drafts_save_incomplete_but_not_invalid() {
        let db = Db::memory();
        let conn = db.conn();
        let profile = generic(&conn);
        save(&conn, &profile, "monthly", "[invoice]\ncurrency = \"USD\"").unwrap();
        let draft = get(&conn, "acme", "monthly").unwrap().unwrap();
        assert!(completeness(&profile, &draft.toml).is_some());

        save(&conn, &profile, "monthly", template(Format::Generic)).unwrap();
        assert_eq!(list(&conn, Some("acme")).unwrap().len(), 1);
        assert!(save(&conn, &profile, "Bad Name", "").is_err());
        assert!(save(&conn, &profile, "x", "[company]\nname = \"y\"").is_err());

        assert!(delete(&conn, &profile, "monthly").unwrap());
        assert!(get(&conn, "acme", "monthly").unwrap().is_none());
    }
}
