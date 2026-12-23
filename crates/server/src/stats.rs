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
use crate::profiles::{self, Format, Profile};

/// Months shown in the billing chart.
pub const MONTHS: usize = 12;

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

#[derive(Debug, Clone)]
pub struct Overview {
    pub issued: usize,
    pub issued_this_month: usize,
    pub year: i32,
    /// Billed this calendar year, per currency.
    pub year_totals: BTreeMap<String, f64>,
    pub monthly: Vec<Monthly>,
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

    Ok(Overview {
        issued: real.len(),
        issued_this_month,
        year: today.year(),
        year_totals,
        monthly,
        test_invoices: tests.len(),
    })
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
}
