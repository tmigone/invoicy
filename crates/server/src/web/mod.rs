//! The dashboard pages.

mod drafts;
mod icons;
mod invoices;
pub mod layout;
mod overview;
mod profiles;
mod tokens;

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use maud::{Html, html};

use crate::activity;
use crate::app::{AppState, PageResult};
use crate::auth::User;
use crate::db;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(overview::page))
        .route("/activity", get(activity_page))
        .merge(drafts::routes())
        .merge(invoices::routes())
        .merge(profiles::routes())
        .merge(tokens::routes())
}

async fn activity_page(_: User, State(state): State<AppState>) -> PageResult<Html> {
    let entries = activity::recent(&state.db.conn(), 500)?;
    Ok(layout::page(
        "Activity",
        "/activity",
        html! {
            h1 { "Activity" }
            @if entries.is_empty() {
                p.muted { "Nothing yet." }
            } @else {
                div.table-wrap { table {
                    thead { tr { th { "When" } th { "Who" } th { "Action" } th { "Profile" } th { "Result" } } }
                    tbody {
                        @for e in &entries {
                            tr {
                                td.num { (db::display_time(&e.at)) }
                                td { (e.actor) }
                                td { (e.action) }
                                td { (e.profile.as_deref().unwrap_or("")) }
                                td {
                                    @if e.ok { span.ok { "ok" } } @else { span.error { "failed" } }
                                    @if !e.detail.is_empty() { " " span.muted { (e.detail) } }
                                }
                            }
                        }
                    }
                } }
            }
        },
    ))
}
