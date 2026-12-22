//! The numbers on the overview page.
//!
//! Only invoices that count are counted: generic profiles and AFIP profiles
//! in producción. Homologación invoices are tests.

use std::collections::BTreeMap;
use std::path::Path;

use afip::Environment;
use anyhow::Result;
use chrono::{Datelike, Months, NaiveDate};
use rusqlite::Connection;

use crate::invoices::{self, Filter, Invoice, Status};
use crate::profiles::{self, Certificate, Format, Profile};

/// Months shown in the billing chart.
pub const MONTHS: usize = 12;

/// Certificates expiring within this many days need attention.
const CERTIFICATE_WARNING_DAYS: i64 = 45;

/// One profile's billing per month, oldest month first.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub profile: String,
    /// Fixed per profile (its position among the counted profiles), so a
    /// profile keeps its color whatever else is shown.
    pub slot: usize,
    pub values: [f64; MONTHS],
}

/// Billing per month in one currency.
#[derive(Debug, Clone, PartialEq)]
pub struct Monthly {
    pub currency: String,
    /// First day of each month, oldest first.
    pub months: [NaiveDate; MONTHS],
    pub series: Vec<Series>,
}

/// An AFIP profile's billing over the last 12 months: what Monotributo's
/// recategorization looks at.
#[derive(Debug, Clone)]
pub struct Window {
    pub profile: String,
    pub name: String,
    pub total: f64,
    pub count: usize,
}

/// Something to look at.
#[derive(Debug, Clone)]
pub struct Attention {
    pub text: String,
    pub link: String,
}

#[derive(Debug, Clone)]
pub struct Overview {
    pub issued: usize,
    pub issued_this_month: usize,
    pub year: i32,
    /// Billed this calendar year, per currency.
    pub year_totals: BTreeMap<String, f64>,
    pub monthly: Vec<Monthly>,
    pub windows: Vec<Window>,
    pub attention: Vec<Attention>,
    /// Issued homologación invoices, left out of everything above.
    pub test_invoices: usize,
}

/// Whether a profile's invoices count (not homologación).
fn counts(profile: &Profile, data_dir: &Path) -> bool {
    match profile.format {
        Format::Generic => true,
        Format::AfipC => profile
            .emisor(data_dir)
            .is_ok_and(|e| e.environment == Environment::Produccion),
    }
}

fn first_of_month(date: NaiveDate) -> NaiveDate {
    date.with_day(1).expect("day 1 exists")
}

pub fn overview(conn: &Connection, data_dir: &Path, today: NaiveDate) -> Result<Overview> {
    let profiles = profiles::list(conn)?;
    let counted: Vec<&Profile> = profiles.iter().filter(|p| counts(p, data_dir)).collect();
    let slot = |slug: &str| counted.iter().position(|p| p.slug == slug);

    let all = invoices::list(
        conn,
        &Filter {
            limit: Some(u32::MAX),
            ..Default::default()
        },
    )?;
    let issued: Vec<&Invoice> = all.iter().filter(|i| i.status == Status::Issued).collect();
    let (real, tests): (Vec<&Invoice>, Vec<&Invoice>) =
        issued.iter().partition(|i| slot(&i.profile).is_some());
    let date = |i: &Invoice| {
        i.issued_on
            .as_deref()
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
    };

    let this_month = first_of_month(today);
    let first_month = this_month - Months::new(MONTHS as u32 - 1);
    let months: [NaiveDate; MONTHS] = std::array::from_fn(|n| first_month + Months::new(n as u32));
    let window_start = today - Months::new(12);

    let mut year_totals = BTreeMap::new();
    let mut monthly: BTreeMap<String, BTreeMap<String, [f64; MONTHS]>> = BTreeMap::new();
    let mut issued_this_month = 0;
    for invoice in &real {
        let (Some(total), Some(currency)) = (invoice.total, invoice.currency.clone()) else {
            continue;
        };
        let Some(on) = date(invoice) else { continue };
        if on.year() == today.year() {
            *year_totals.entry(currency.clone()).or_insert(0.0) += total;
        }
        let month = first_of_month(on);
        if month == this_month {
            issued_this_month += 1;
        }
        if let Some(n) = months.iter().position(|m| *m == month) {
            monthly
                .entry(currency)
                .or_default()
                .entry(invoice.profile.clone())
                .or_insert([0.0; MONTHS])[n] += total;
        }
    }
    let monthly = monthly
        .into_iter()
        .map(|(currency, by_profile)| {
            let mut series: Vec<Series> = by_profile
                .into_iter()
                .map(|(profile, values)| Series {
                    slot: slot(&profile).unwrap_or(0),
                    profile,
                    values,
                })
                .collect();
            series.sort_by_key(|s| s.slot);
            Monthly {
                currency,
                months,
                series,
            }
        })
        .collect();

    let windows = counted
        .iter()
        .filter(|p| p.format == Format::AfipC)
        .map(|p| {
            let recent: Vec<&&Invoice> = real
                .iter()
                .filter(|i| i.profile == p.slug && date(i).is_some_and(|d| d > window_start))
                .collect();
            Window {
                profile: p.slug.clone(),
                name: p.display_name(data_dir),
                total: recent.iter().filter_map(|i| i.total).sum(),
                count: recent.len(),
            }
        })
        .collect();

    Ok(Overview {
        issued: real.len(),
        issued_this_month,
        year: today.year(),
        year_totals,
        monthly,
        windows,
        attention: attention(&all, &profiles, data_dir, today),
        test_invoices: tests.len(),
    })
}

fn attention(
    all: &[Invoice],
    profiles: &[Profile],
    data_dir: &Path,
    today: NaiveDate,
) -> Vec<Attention> {
    let mut items = Vec::new();
    for invoice in all.iter().filter(|i| i.status == Status::Pending) {
        items.push(Attention {
            text: format!(
                "{}: an invoice was left pending. Check AFIP's last voucher before issuing again.",
                invoice.profile
            ),
            link: format!("/invoices/{}", invoice.id),
        });
    }
    let week_ago = (today - chrono::Days::new(7)).to_string();
    for invoice in all
        .iter()
        .filter(|i| i.status == Status::Failed && i.created_at.as_str() >= week_ago.as_str())
    {
        items.push(Attention {
            text: format!("{}: AFIP rejected an invoice this week.", invoice.profile),
            link: format!("/invoices/{}", invoice.id),
        });
    }
    for profile in profiles.iter().filter(|p| p.format == Format::AfipC) {
        let link = format!("/profiles/{}", profile.slug);
        let text = match profiles::certificate(&profile.home(data_dir)) {
            Certificate::Ready(info) => match certificate_days_left(&info.not_after, today) {
                Some(days) if days < 0 => {
                    Some(format!("{}: the AFIP certificate expired.", profile.slug))
                }
                Some(days) if days <= CERTIFICATE_WARNING_DAYS => Some(format!(
                    "{}: the AFIP certificate expires in {days} days.",
                    profile.slug
                )),
                _ => None,
            },
            Certificate::NoKey | Certificate::Awaiting => Some(format!(
                "{}: the AFIP certificate isn't set up yet.",
                profile.slug
            )),
            Certificate::Mismatch => Some(format!(
                "{}: the certificate doesn't match the key.",
                profile.slug
            )),
        };
        if let Some(text) = text {
            items.push(Attention { text, link });
        }
    }
    items
}

/// Days from `today` until a certificate's `not_after` (OpenSSL's format,
/// e.g. `Jul  1 20:00:24 2028 GMT`).
fn certificate_days_left(not_after: &str, today: NaiveDate) -> Option<i64> {
    let normalized = not_after.split_whitespace().collect::<Vec<_>>().join(" ");
    let date = chrono::NaiveDateTime::parse_from_str(&normalized, "%b %d %H:%M:%S %Y GMT").ok()?;
    Some((date.date() - today).num_days())
}

/// A short amount: `950`, `12.9K`, `4.2M`.
pub fn compact(value: f64) -> String {
    let abs = value.abs();
    let (scaled, suffix) = if abs >= 1e9 {
        (value / 1e9, "B")
    } else if abs >= 1e6 {
        (value / 1e6, "M")
    } else if abs >= 1e3 {
        (value / 1e3, "K")
    } else {
        return format!("{value:.0}");
    };
    let text = if scaled.abs() >= 100.0 {
        format!("{scaled:.0}")
    } else {
        format!("{scaled:.1}")
    };
    format!("{}{suffix}", text.trim_end_matches(".0"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::invoices::Recorded;
    use schema::generic::Company;

    fn record(number: &str, date: &str, rate: f64) -> String {
        format!(
            r#"format = "generic"
            [client]
            name = "Client"
            [invoice]
            number = "{number}"
            date = "{date}"
            currency = "USD"
            [[items]]
            rate = {rate}
            "#
        )
    }

    #[test]
    fn overview_groups_billing_by_month_and_year() {
        let db = Db::memory();
        let conn = db.conn();
        let company = Company {
            name: "Acme".into(),
            address: String::new(),
            address2: String::new(),
            city_state_zip: String::new(),
            country: String::new(),
        };
        let profile = profiles::create_generic(&conn, "acme", &company).unwrap();
        for (number, date, rate) in [
            ("1", "Dec 1 2026", 100.0),
            ("2", "Dec 15 2026", 50.0),
            ("3", "Nov 30 2026", 10.0),
            ("4", "Dec 1 2025", 1000.0),
        ] {
            invoices::insert_issued(
                &conn,
                Recorded {
                    profile_id: profile.id,
                    record: &record(number, date, rate),
                    pdf: None,
                    source: "test",
                    created_at: "2026-12-20T00:00:00Z",
                },
            )
            .unwrap();
        }

        let today = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let o = overview(&conn, Path::new("/nonexistent"), today).unwrap();
        assert_eq!(o.issued, 4);
        assert_eq!(o.issued_this_month, 2);
        assert_eq!(o.year_totals["USD"], 160.0);
        let usd = &o.monthly[0];
        assert_eq!(usd.months[0], NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        assert_eq!(usd.series[0].values[11], 150.0);
        assert_eq!(usd.series[0].values[10], 10.0);
        // December 2025 is outside the chart's 12 months.
        assert_eq!(usd.series[0].values.iter().sum::<f64>(), 160.0);
        assert!(o.attention.is_empty());
    }

    #[test]
    fn amounts_compact() {
        assert_eq!(compact(950.0), "950");
        assert_eq!(compact(12_900.0), "12.9K");
        assert_eq!(compact(19_000.0), "19K");
        assert_eq!(compact(4_200_000.0), "4.2M");
        assert_eq!(compact(63_179_740.0), "63.2M");
        assert_eq!(compact(250_000_000.0), "250M");
    }

    #[test]
    fn certificate_expiry_is_read_from_openssl_dates() {
        let today = NaiveDate::from_ymd_opt(2028, 6, 1).unwrap();
        assert_eq!(
            certificate_days_left("Jul  1 20:00:24 2028 GMT", today),
            Some(30)
        );
        assert_eq!(certificate_days_left("garbage", today), None);
    }
}
