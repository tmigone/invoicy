//! Invoice history: the list, one invoice, and its files.

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;
use maud::{Html, html};
use serde::Deserialize;

use super::icons::icon;
use super::layout::{self, Flash};
use crate::app::{AppError, AppState, PageResult};
use crate::auth::User;
use crate::db;
use crate::invoices::{self, Filter, Invoice, Status};
use crate::profiles;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/invoices", get(list))
        .route("/invoices/{id}", get(show))
        .route("/invoices/{id}/pdf", get(pdf))
        .route("/invoices/{id}/record", get(record))
}

#[derive(Deserialize)]
struct ListQuery {
    profile: Option<String>,
    status: Option<String>,
}

/// `None` for a missing or empty query value (an unselected filter).
fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|v| !v.is_empty())
}

async fn list(
    _: User,
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> PageResult<Html> {
    let filter = Filter {
        profile: non_empty(query.profile),
        status: non_empty(query.status),
        limit: None,
    };
    let (invoices, profiles) = {
        let conn = state.db.conn();
        (invoices::list(&conn, &filter)?, profiles::list(&conn)?)
    };
    let selected = |value: &str, current: &Option<String>| current.as_deref() == Some(value);
    Ok(layout::page(
        "Invoices",
        "/invoices",
        html! {
            h1 { "Invoices" }
            form.toolbar method="get" action="/invoices" {
                label { "Profile"
                    select name="profile" onchange="this.form.submit()" {
                        option value="" { "All" }
                        @for p in &profiles {
                            option value=(p.slug) selected[selected(&p.slug, &filter.profile)] { (p.slug) }
                        }
                    }
                }
                label { "Status"
                    select name="status" onchange="this.form.submit()" {
                        option value="" { "All" }
                        @for s in [Status::Issued, Status::Pending, Status::Failed] {
                            option value=(s.as_str()) selected[selected(s.as_str(), &filter.status)] { (s.as_str()) }
                        }
                    }
                }
                noscript { button { "Filter" } }
            }
            @if invoices.is_empty() {
                p.muted { "No invoices." }
            } @else {
                (table(&invoices))
            }
        },
    ))
}

pub fn status_badge(status: Status) -> Html {
    let class = match status {
        Status::Issued => "ok",
        Status::Pending => "warn",
        Status::Failed => "error",
    };
    html! { span class={ "badge " (class) } { (status.as_str()) } }
}

fn total(invoice: &Invoice) -> String {
    match (invoice.total, &invoice.currency) {
        (Some(total), Some(currency)) => invoices::money(total, currency),
        _ => String::new(),
    }
}

fn table(invoices: &[Invoice]) -> Html {
    html! {
        div.table-wrap { table {
            thead { tr {
                th { "Number" } th { "Profile" } th { "Date" } th { "Client" }
                th.num { "Total" } th { "Status" } th { "Recorded" }
            } }
            tbody {
                @for inv in invoices {
                    tr {
                        td.nowrap { a href={ "/invoices/" (inv.id) } { (inv.number.as_deref().unwrap_or("—")) } }
                        td { (inv.profile) }
                        td { (inv.issue_date.as_deref().unwrap_or("")) }
                        td { (inv.client.as_deref().unwrap_or("")) }
                        td.num { (total(inv)) }
                        td { (status_badge(inv.status)) }
                        td.num.muted { (db::display_time(&inv.created_at)) }
                    }
                }
            }
        } }
    }
}

fn find(state: &AppState, id: i64) -> Result<Invoice, AppError> {
    invoices::get(&state.db.conn(), id)?.ok_or_else(|| AppError::not_found("Invoice"))
}

async fn show(
    _: User,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(flash): Query<Flash>,
) -> PageResult<Html> {
    let invoice = find(&state, id)?;
    let record = invoices::record(&state.db.conn(), id)?;
    let title = invoice
        .number
        .clone()
        .unwrap_or_else(|| format!("Invoice {id}"));
    Ok(layout::page(
        &title,
        "/invoices",
        html! {
            h1 { (title) " " (status_badge(invoice.status)) }
            (flash.render())
            @if invoice.status == Status::Pending {
                (layout::callout("warn", html! { "This invoice was being issued when the server stopped, or still is. Check the profile's last voucher on AFIP before issuing it again." }))
            }
            @if let Some(error) = &invoice.error { (layout::callout("error", html! { (error) })) }
            dl.fields {
                dt { "Profile" } dd { a href={ "/profiles/" (invoice.profile) } { (invoice.profile) } }
                @if let Some(date) = &invoice.issue_date { dt { "Date" } dd { (date) } }
                @if let Some(client) = &invoice.client { dt { "Client" } dd { (client) } }
                @if invoice.total.is_some() { dt { "Total" } dd { (total(&invoice)) } }
                @if let Some(cae) = &invoice.cae { dt { "CAE" } dd { (cae) } }
                @if let Some(draft) = &invoice.draft { dt { "Draft" } dd { (draft) } }
                dt { "Recorded" } dd { (db::display_time(&invoice.created_at)) " by " (invoice.source) }
            }
            div.actions {
                @if invoice.has_pdf {
                    a.button.primary href={ "/invoices/" (id) "/pdf?download=1" } { (icon("download")) "Download PDF" }
                }
                @if record.is_some() {
                    a.button href={ "/invoices/" (id) "/record" } { (icon("download")) "Record (TOML)" }
                }
            }
            @if invoice.has_pdf {
                iframe.pdf src={ "/invoices/" (id) "/pdf" } title="Invoice PDF" {}
            }
            @if let Some(record) = &record {
                details { summary { "Record" } pre { (record) } }
            }
        },
    ))
}

/// `invoice-<number>`, as the CLI names the files.
fn file_stem(invoice: &Invoice) -> String {
    format!(
        "invoice-{}",
        invoice.number.as_deref().unwrap_or(&invoice.id.to_string())
    )
}

#[derive(Deserialize)]
struct PdfQuery {
    download: Option<String>,
}

async fn pdf(
    _: User,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<PdfQuery>,
) -> PageResult {
    let invoice = find(&state, id)?;
    pdf_response(&state, &invoice, query.download.is_some())
}

/// The invoice's PDF, shown in the browser or (`download`) saved.
pub fn pdf_response(state: &AppState, invoice: &Invoice, download: bool) -> PageResult {
    let pdf =
        invoices::pdf(&state.db.conn(), invoice.id)?.ok_or_else(|| AppError::not_found("PDF"))?;
    let disposition = format!(
        "{}; filename=\"{}.pdf\"",
        if download { "attachment" } else { "inline" },
        file_stem(invoice)
    );
    Ok((
        [
            (header::CONTENT_TYPE, "application/pdf".to_string()),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        pdf,
    )
        .into_response())
}

async fn record(_: User, State(state): State<AppState>, Path(id): Path<i64>) -> PageResult {
    let invoice = find(&state, id)?;
    let record =
        invoices::record(&state.db.conn(), id)?.ok_or_else(|| AppError::not_found("Record"))?;
    let disposition = format!("attachment; filename=\"{}.toml\"", file_stem(&invoice));
    Ok((
        [
            (
                header::CONTENT_TYPE,
                "application/toml; charset=utf-8".to_string(),
            ),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        record,
    )
        .into_response())
}
