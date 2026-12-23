//! Issued invoices: their record TOML and PDF, plus the facts the dashboard
//! and the API list them by.

use anyhow::{Result, bail};
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, params};
use toml::Value;

/// What an invoice is listed by, read from the invoice itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Facts {
    pub number: String,
    pub issue_date: String,
    pub client: String,
    pub total: f64,
    pub currency: String,
    pub cae: Option<String>,
    /// `issue_date` as a date, when it can be read as one.
    pub issued_on: Option<NaiveDate>,
}

impl Facts {
    /// The facts of an invoice record (the TOML `invoicy generate` writes).
    /// Records hold every field, including the ones a draft can't write, so
    /// they're read as plain TOML rather than parsed back into a draft.
    pub fn from_record(record: &str) -> Result<Self> {
        let value: Value = toml::from_str(record)?;
        let text = |path: &str| -> String {
            lookup(&value, path)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let number = |path: &str| lookup(&value, path).and_then(as_f64).unwrap_or(0.0);
        match value.get("format").and_then(Value::as_str) {
            Some("generic") => Ok(Facts {
                number: text("invoice.number"),
                issue_date: text("invoice.date"),
                client: text("client.name"),
                total: value
                    .get("items")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|i| i.get("rate").and_then(as_f64))
                            .sum()
                    })
                    .unwrap_or(0.0),
                currency: text("invoice.currency"),
                cae: None,
                issued_on: parse_date(&text("invoice.date"), GENERIC_DATES),
            }),
            Some("afip_c") => Ok(Facts {
                number: format!(
                    "{}-{}",
                    text("comprobante.punto_de_venta"),
                    text("comprobante.numero")
                ),
                issue_date: text("comprobante.fecha_emision"),
                client: Some(text("receptor.nombre"))
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "Consumidor final".into()),
                total: number("totales.total"),
                currency: "ARS".into(),
                cae: Some(text("cae.numero")).filter(|cae| !cae.is_empty()),
                issued_on: parse_date(&text("comprobante.fecha_emision"), &["%d/%m/%Y"]),
            }),
            other => bail!("not an invoice record (format {other:?})"),
        }
    }

    /// The issue date to sort and group the invoice by (`YYYY-MM-DD`): its
    /// own date, or else the day it was recorded (`recorded_at`, RFC 3339).
    pub fn issued_on_or(&self, recorded_at: &str) -> String {
        match self.issued_on {
            Some(date) => date.to_string(),
            None => recorded_at.chars().take(10).collect(),
        }
    }
}

/// The date formats a generic invoice's free-text `invoice.date` is tried
/// with, in order (month-first before day-first, as in English invoices).
const GENERIC_DATES: &[&str] = &[
    "%b %d %Y",
    "%B %d %Y",
    "%b %d, %Y",
    "%B %d, %Y",
    "%Y-%m-%d",
    "%m/%d/%Y",
    "%d/%m/%Y",
    "%d.%m.%Y",
];

fn parse_date(text: &str, formats: &[&str]) -> Option<NaiveDate> {
    let text = text.trim();
    formats
        .iter()
        .find_map(|format| NaiveDate::parse_from_str(text, format).ok())
}

/// The value at a dotted `path`.
fn lookup<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(value, |v, key| v.get(key))
}

fn as_f64(value: &Value) -> Option<f64> {
    value
        .as_float()
        .or_else(|| value.as_integer().map(|i| i as f64))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Being issued: saved before asking AFIP, so an invoice whose answer
    /// never got saved (the server stopped) stays visible.
    Pending,
    Issued,
    /// AFIP (or a check before it) rejected it; nothing was issued.
    Failed,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Pending => "pending",
            Status::Issued => "issued",
            Status::Failed => "failed",
        }
    }

    fn parse(s: &str) -> Status {
        match s {
            "pending" => Status::Pending,
            "failed" => Status::Failed,
            _ => Status::Issued,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Invoice {
    pub id: i64,
    pub profile: String,
    pub status: Status,
    pub number: Option<String>,
    pub issue_date: Option<String>,
    /// `YYYY-MM-DD`, see [`Facts::issued_on_or`].
    pub issued_on: Option<String>,
    pub client: Option<String>,
    pub total: Option<f64>,
    pub currency: Option<String>,
    pub cae: Option<String>,
    pub draft: Option<String>,
    pub source: String,
    pub error: Option<String>,
    pub created_at: String,
    pub has_pdf: bool,
}

const COLUMNS: &str = "i.id, p.slug, i.status, i.number, i.issue_date, i.client, i.total,
    i.currency, i.cae, i.draft, i.source, i.error, i.created_at, i.pdf IS NOT NULL, i.issued_on";

fn from_row(row: &rusqlite::Row) -> rusqlite::Result<Invoice> {
    Ok(Invoice {
        id: row.get(0)?,
        profile: row.get(1)?,
        status: Status::parse(&row.get::<_, String>(2)?),
        number: row.get(3)?,
        issue_date: row.get(4)?,
        client: row.get(5)?,
        total: row.get(6)?,
        currency: row.get(7)?,
        cae: row.get(8)?,
        draft: row.get(9)?,
        source: row.get(10)?,
        error: row.get(11)?,
        created_at: row.get(12)?,
        has_pdf: row.get(13)?,
        issued_on: row.get(14)?,
    })
}

#[derive(Debug, Default)]
pub struct Filter {
    pub profile: Option<String>,
    pub status: Option<String>,
    pub limit: Option<u32>,
}

/// Invoices matching `filter`, newest first.
pub fn list(conn: &Connection, filter: &Filter) -> Result<Vec<Invoice>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM invoices i JOIN profiles p ON p.id = i.profile_id
         WHERE (?1 IS NULL OR p.slug = ?1) AND (?2 IS NULL OR i.status = ?2)
         ORDER BY i.created_at DESC, i.id DESC LIMIT ?3"
    ))?;
    let rows = stmt.query_map(
        params![filter.profile, filter.status, filter.limit.unwrap_or(500)],
        from_row,
    )?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get(conn: &Connection, id: i64) -> Result<Option<Invoice>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {COLUMNS} FROM invoices i JOIN profiles p ON p.id = i.profile_id
                 WHERE i.id = ?1"
            ),
            [id],
            from_row,
        )
        .optional()?)
}

/// The invoice's record TOML, once it has one.
pub fn record(conn: &Connection, id: i64) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT record FROM invoices WHERE id = ?1", [id], |row| {
            row.get(0)
        })
        .optional()?
        .flatten())
}

pub fn pdf(conn: &Connection, id: i64) -> Result<Option<Vec<u8>>> {
    Ok(conn
        .query_row("SELECT pdf FROM invoices WHERE id = ?1", [id], |row| {
            row.get(0)
        })
        .optional()?
        .flatten())
}

/// Whether `profile_id` already issued an invoice numbered `number`.
pub fn number_taken(conn: &Connection, profile_id: i64, number: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM invoices WHERE profile_id = ?1 AND number = ?2 AND status = 'issued'",
            params![profile_id, number],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// The invoice a request with idempotency key `key` created, if any.
pub fn by_idempotency_key(conn: &Connection, key: &str) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM invoices WHERE idempotency_key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()?)
}

/// An issued invoice, as it was recorded elsewhere (e.g. by the CLI).
pub struct Recorded<'a> {
    pub profile_id: i64,
    pub record: &'a str,
    pub pdf: Option<&'a [u8]>,
    pub source: &'a str,
    pub created_at: &'a str,
}

pub fn insert_issued(conn: &Connection, invoice: Recorded) -> Result<i64> {
    let facts = Facts::from_record(invoice.record)?;
    conn.execute(
        "INSERT INTO invoices (profile_id, status, number, issue_date, client, total, currency,
             cae, record, pdf, source, created_at, updated_at, issued_on)
         VALUES (?1, 'issued', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11, ?12)",
        params![
            invoice.profile_id,
            facts.number,
            facts.issue_date,
            facts.client,
            facts.total,
            facts.currency,
            facts.cae,
            invoice.record,
            invoice.pdf,
            invoice.source,
            invoice.created_at,
            facts.issued_on_or(invoice.created_at),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Fill in `issued_on` for issued invoices recorded before it existed.
pub fn backfill_issued_on(conn: &Connection) -> Result<()> {
    let rows: Vec<(i64, String, String)> = conn
        .prepare(
            "SELECT id, record, created_at FROM invoices
             WHERE issued_on IS NULL AND record IS NOT NULL",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?;
    for (id, record, created_at) in rows {
        let issued_on = match Facts::from_record(&record) {
            Ok(facts) => facts.issued_on_or(&created_at),
            Err(_) => created_at.chars().take(10).collect(),
        };
        conn.execute(
            "UPDATE invoices SET issued_on = ?1 WHERE id = ?2",
            params![issued_on, id],
        )?;
    }
    Ok(())
}

/// An amount the way invoices print it: `1.234,50` for pesos, `1,234.50`
/// otherwise.
pub fn money(total: f64, currency: &str) -> String {
    let cents = (total * 100.0).round() as i64;
    let (int, frac) = (cents.abs() / 100, cents.abs() % 100);
    let (thousands, decimal) = if currency == "ARS" {
        ('.', ',')
    } else {
        (',', '.')
    };
    let digits = int.to_string();
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push(thousands);
        }
        grouped.push(c);
    }
    let sign = if cents < 0 { "-" } else { "" };
    format!("{currency} {sign}{grouped}{decimal}{frac:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facts_come_from_the_record() {
        let afip = r#"
            format = "afip_c"
            [receptor]
            nombre = "Cliente SA"
            [comprobante]
            punto_de_venta = "00003"
            numero = "00000005"
            fecha_emision = "01/12/2026"
            [totales]
            total = 1500
            [cae]
            numero = "76123456789012"
        "#;
        let facts = Facts::from_record(afip).unwrap();
        assert_eq!(facts.number, "00003-00000005");
        assert_eq!(facts.client, "Cliente SA");
        assert_eq!(facts.total, 1500.0);
        assert_eq!(facts.cae.as_deref(), Some("76123456789012"));
        assert_eq!(facts.issued_on_or("x"), "2026-12-01");

        let generic = r#"
            format = "generic"
            [client]
            name = "Client Inc"
            [invoice]
            number = "2026.12"
            date = "Dec 1 2026"
            currency = "USD"
            [[items]]
            rate = 1000.0
            [[items]]
            rate = 250.5
        "#;
        let facts = Facts::from_record(generic).unwrap();
        assert_eq!((facts.number.as_str(), facts.total), ("2026.12", 1250.5));
        assert_eq!(facts.cae, None);
        assert_eq!(facts.issued_on_or("2027-01-02T00:00:00Z"), "2026-12-01");

        assert!(Facts::from_record("x = 1").is_err());
    }

    #[test]
    fn money_groups_digits_per_currency() {
        assert_eq!(money(100000.0, "ARS"), "ARS 100.000,00");
        assert_eq!(money(1234.5, "USD"), "USD 1,234.50");
        assert_eq!(money(12.0, "USD"), "USD 12.00");
        assert_eq!(money(-5.25, "EUR"), "EUR -5.25");
    }
}
