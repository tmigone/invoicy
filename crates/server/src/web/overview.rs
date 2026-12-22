//! The overview: what was billed, and what needs attention.

use axum::extract::State;
use chrono::{Datelike, FixedOffset, NaiveDate, Utc};
use maud::{Html, html};

use super::icons::icon;
use super::layout;
use crate::app::{AppState, PageResult};
use crate::auth::User;
use crate::invoices::{self, Filter, Invoice};
use crate::stats::{self, MONTHS, Monthly, Overview};

/// Today in Argentina (UTC−03:00).
fn today() -> NaiveDate {
    let offset = FixedOffset::west_opt(3 * 3600).expect("valid offset");
    Utc::now().with_timezone(&offset).date_naive()
}

pub async fn page(_: User, State(state): State<AppState>) -> PageResult<Html> {
    let (overview, recent) = {
        let conn = state.db.conn();
        let overview = stats::overview(&conn, &state.config.data_dir, today())?;
        let recent = invoices::list(
            &conn,
            &Filter {
                limit: Some(6),
                ..Default::default()
            },
        )?;
        (overview, recent)
    };
    Ok(layout::page(
        "Overview",
        "/",
        html! {
            h1 { "Overview" }
            (tiles(&overview))
            div.overview {
                div {
                    @if overview.monthly.is_empty() {
                        div.card.pad { p.muted style="margin: 0" { "No invoices in the last 12 months yet." } }
                    }
                    @for monthly in &overview.monthly {
                        (chart(monthly))
                    }
                    h2 { "Recent invoices" }
                    @if recent.is_empty() {
                        p.muted { "No invoices yet." }
                    } @else {
                        (recent_table(&recent))
                        p { a href="/invoices" { "All invoices →" } }
                    }
                }
                aside {
                    h2 { "Needs attention" }
                    @if overview.attention.is_empty() {
                        div.all-clear { (icon("check")) "All clear. Nothing pending, failed or expiring." }
                    } @else {
                        div.attention {
                            @for item in &overview.attention {
                                a href=(item.link) { (layout::callout("warn", html! { (item.text) })) }
                            }
                        }
                    }
                    @if !overview.windows.is_empty() {
                        h2 { "Last 12 months" }
                        div.card.pad style="padding-top: 4px; padding-bottom: 4px" {
                            @for w in &overview.windows {
                                div.kv {
                                    div.row {
                                        a href={ "/invoices?profile=" (w.profile) } { (w.profile) }
                                        span.muted { (w.count) " invoices" }
                                    }
                                    span.amount { (invoices::money(w.total, "ARS")) }
                                    span.muted { (w.name) }
                                }
                            }
                        }
                        p.muted style="font-size: 0.85rem" {
                            "Billed in the last 12 months: the figure Monotributo's recategorization looks at."
                        }
                    }
                }
            }
        },
    ))
}

/// The latest invoices, without the columns the overview has no room for.
fn recent_table(recent: &[Invoice]) -> Html {
    html! {
        div.table-wrap { table {
            thead { tr { th { "Number" } th { "Profile" } th { "Client" } th.num { "Total" } th { "Status" } } }
            tbody {
                @for inv in recent {
                    tr {
                        td.nowrap { a href={ "/invoices/" (inv.id) } { (inv.number.as_deref().unwrap_or("—")) } }
                        td { (inv.profile) }
                        td { (inv.client.as_deref().unwrap_or("")) }
                        td.num { @if let (Some(t), Some(c)) = (inv.total, &inv.currency) { (invoices::money(t, c)) } }
                        td { (super::invoices::status_badge(inv.status)) }
                    }
                }
            }
        } }
    }
}

fn tiles(o: &Overview) -> Html {
    html! {
        div.stats {
            div.card.stat {
                div.label { "Invoices issued" }
                div.value { (o.issued) }
                div.hint { (o.issued_this_month) " this month" }
            }
            @for (currency, total) in &o.year_totals {
                div.card.stat title=(invoices::money(*total, currency)) {
                    div.label { "Billed in " (o.year) }
                    div.value { small { (currency) } (stats::compact(*total)) }
                    div.hint { (invoices::money(*total, currency)) }
                }
            }
            div.card.stat {
                div.label { "Needs attention" }
                div.value class=[(!o.attention.is_empty()).then_some("warn")] { (o.attention.len()) }
                div.hint {
                    @if o.test_invoices > 0 {
                        (o.test_invoices) " homologación invoices not counted"
                    } @else {
                        "pending, failed or expiring"
                    }
                }
            }
        }
    }
}

const W: f64 = 720.0;
const H: f64 = 220.0;
const LEFT: f64 = 48.0;
const TOP: f64 = 10.0;
const BOTTOM: f64 = 24.0;

/// A round number at or above `max`, for the top gridline.
fn nice_max(max: f64) -> f64 {
    if max <= 0.0 {
        return 1.0;
    }
    let magnitude = 10f64.powf(max.log10().floor());
    [1.0, 2.0, 2.5, 5.0, 10.0]
        .iter()
        .map(|step| step * magnitude)
        .find(|candidate| *candidate >= max)
        .unwrap_or(10.0 * magnitude)
}

fn color(slot: usize) -> String {
    if slot < 3 {
        format!("var(--series-{})", slot + 1)
    } else {
        "var(--muted)".into()
    }
}

/// A bar segment with its top corners rounded.
fn rounded_top(x: f64, y: f64, w: f64, h: f64) -> String {
    let r = 4f64.min(h).min(w / 2.0);
    format!(
        "M{x:.1},{b:.1}V{yr:.1}Q{x:.1},{y:.1} {xr:.1},{y:.1}H{xw:.1}Q{xe:.1},{y:.1} {xe:.1},{yr:.1}V{b:.1}Z",
        b = y + h,
        yr = y + r,
        xr = x + r,
        xw = x + w - r,
        xe = x + w,
    )
}

fn month_label(month: NaiveDate, first: bool) -> String {
    if first || month.month() == 1 {
        month.format("%b %y").to_string()
    } else {
        month.format("%b").to_string()
    }
}

/// One profile's part of a month's bar.
struct Segment {
    slot: usize,
    y: f64,
    h: f64,
    /// The top of the stack (gets rounded corners).
    top: bool,
}

/// Month `n`'s bar, bottom up, with 2px of surface between segments.
fn segments(m: &Monthly, n: usize, y: &dyn Fn(f64) -> f64) -> Vec<Segment> {
    let present: Vec<_> = m.series.iter().filter(|s| s.values[n] > 0.0).collect();
    let mut base = 0.0;
    let mut out = Vec::new();
    for (i, s) in present.iter().enumerate() {
        let next = base + s.values[n];
        let (y0, y1) = (y(next), y(base));
        let top = i + 1 == present.len();
        let gap = if top { 0.0 } else { 2.0 };
        out.push(Segment {
            slot: s.slot,
            y: y0 + gap,
            h: (y1 - y0 - gap).max(0.0),
            top,
        });
        base = next;
    }
    out
}

/// Billing per month in one currency: bars stacked by profile.
fn chart(m: &Monthly) -> Html {
    let totals: Vec<f64> = (0..MONTHS)
        .map(|n| m.series.iter().map(|s| s.values[n]).sum())
        .collect();
    let max = nice_max(totals.iter().cloned().fold(0.0, f64::max));
    let plot_h = H - TOP - BOTTOM;
    let band = (W - LEFT) / MONTHS as f64;
    let bar = (band * 0.56).min(34.0);
    let y = |v: f64| TOP + plot_h - v / max * plot_h;
    let multi = m.series.len() > 1;
    let total_in_view: f64 = totals.iter().sum();

    html! {
        div.card.chart-card {
            div.chart-head {
                strong { "Billed per month" }
                span.muted { (m.currency) " · " (invoices::money(total_in_view, &m.currency)) " in 12 months"
                    @if !multi { @if let Some(s) = m.series.first() { " · " (s.profile) } }
                }
                @if multi {
                    div.legend style="margin-left: auto" {
                        @for s in &m.series {
                            span { i style={ "background:" (color(s.slot)) } {} (s.profile) }
                        }
                    }
                }
            }
            svg.chart viewBox={ "0 0 " (W) " " (H) } role="img"
                aria-label={ (m.currency) " billed per month, last 12 months" } {
                @for step in [0.0, 0.5, 1.0] {
                    @let v = max * step;
                    line.gridline x1=(LEFT) x2=(W) y1=(y(v)) y2=(y(v)) {}
                    text x=(LEFT - 8.0) y=(y(v) + 4.0) text-anchor="end" { (stats::compact(v)) }
                }
                @for n in 0..MONTHS {
                    @let x = LEFT + band * n as f64 + (band - bar) / 2.0;
                    @let month = m.months[n];
                    g.month {
                        title {
                            (month.format("%B %Y")) "\n"
                            @for s in &m.series {
                                @if s.values[n] > 0.0 { (s.profile) ": " (invoices::money(s.values[n], &m.currency)) "\n" }
                            }
                            "Total: " (invoices::money(totals[n], &m.currency))
                        }
                        rect.hit x=(LEFT + band * n as f64) y=(TOP) width=(band) height=(plot_h) {}
                        @for seg in segments(m, n, &y) {
                            @if seg.top {
                                path.bar d=(rounded_top(x, seg.y, bar, seg.h)) fill=(color(seg.slot)) {}
                            } @else {
                                rect.bar x=(x) y=(seg.y) width=(bar) height=(seg.h) fill=(color(seg.slot)) {}
                            }
                        }
                        text x=(x + bar / 2.0) y=(H - 6.0) text-anchor="middle" { (month_label(month, n == 0)) }
                    }
                }
            }
            details {
                summary { "Show as table" }
                div.table-wrap { table {
                    thead { tr {
                        th { "Month" }
                        @for s in &m.series { th.num { (s.profile) } }
                        @if multi { th.num { "Total" } }
                    } }
                    tbody {
                        @for n in (0..MONTHS).rev() {
                            tr {
                                td { (m.months[n].format("%B %Y")) }
                                @for s in &m.series { td.num { (invoices::money(s.values[n], &m.currency)) } }
                                @if multi { td.num { (invoices::money(totals[n], &m.currency)) } }
                            }
                        }
                    }
                } }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gridlines_end_on_round_numbers() {
        assert_eq!(nice_max(0.0), 1.0);
        assert_eq!(nice_max(19_000.0), 20_000.0);
        assert_eq!(nice_max(13_133_818.0), 20_000_000.0);
        assert_eq!(nice_max(21_000.0), 25_000.0);
        assert_eq!(nice_max(100.0), 100.0);
    }
}
