//! API token pages: list, create (the secret is shown once), revoke.

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect};
use axum::routing::{get, post};
use axum::{Form, Router};
use maud::{Html, html};
use serde::Deserialize;

use super::icons::icon;
use super::layout::{self, Flash, with_error, with_notice};
use crate::activity::{self, Actor};
use crate::app::{AppState, PageResult};
use crate::auth::User;
use crate::{db, tokens};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/tokens", get(list).post(create))
        .route("/tokens/{id}/revoke", post(revoke))
}

async fn list(
    _: User,
    State(state): State<AppState>,
    Query(flash): Query<Flash>,
) -> PageResult<Html> {
    page(&state, &flash, None)
}

/// The token list; `created` is a just-created token's `(name, secret)`.
fn page(state: &AppState, flash: &Flash, created: Option<(&str, &str)>) -> PageResult<Html> {
    let tokens = tokens::list(&state.db.conn())?;
    Ok(layout::page(
        "Tokens",
        "/tokens",
        html! {
            h1 { "API tokens" }
            (flash.render())
            @if let Some((name, secret)) = created {
                (layout::callout("notice", html! { "Token " strong { (name) } " created. Copy it now: it won't be shown again." }))
                pre { (secret) }
            }
            p.muted { "Tokens authenticate API requests: " code { "Authorization: Bearer <token>" } ". See docs/server.md for the API." }
            form.toolbar method="post" action="/tokens" {
                label { "Name" input name="name" required placeholder="claude-agent"; }
                button.primary { (icon("plus")) "Create token" }
            }
            @if !tokens.is_empty() {
                div.table-wrap { table {
                    thead { tr { th { "Name" } th { "Created" } th { "Last used" } th {} } }
                    tbody {
                        @for t in &tokens {
                            tr {
                                td { (t.name) }
                                td.num.muted { (db::display_time(&t.created_at)) }
                                td.num.muted { (t.last_used_at.as_deref().map(db::display_time).unwrap_or_else(|| "never".into())) }
                                td {
                                    @if let Some(revoked) = &t.revoked_at {
                                        span.muted { "revoked " (db::display_time(revoked)) }
                                    } @else {
                                        form.inline method="post" action={ "/tokens/" (t.id) "/revoke" }
                                            onsubmit="return confirm('Revoke this token? Requests using it will fail.')" {
                                            button.danger { "Revoke" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } }
            }
        },
    ))
}

#[derive(Deserialize)]
struct CreateForm {
    name: String,
}

async fn create(
    _: User,
    State(state): State<AppState>,
    Form(form): Form<CreateForm>,
) -> PageResult {
    let result = tokens::create(&state.db.conn(), &form.name);
    match result {
        Ok(secret) => {
            let name = form.name.trim();
            activity::log(
                &state.db.conn(),
                &Actor::Dashboard,
                "create token",
                None,
                true,
                name,
            );
            // Rendered, not redirected to: the secret must not end up in a URL.
            Ok(page(&state, &Flash::default(), Some((name, &secret)))?.into_response())
        }
        Err(e) => Ok(Redirect::to(&with_error("/tokens", &e.to_string())).into_response()),
    }
}

async fn revoke(_: User, State(state): State<AppState>, Path(id): Path<i64>) -> PageResult {
    let conn = state.db.conn();
    Ok(match tokens::revoke(&conn, id)? {
        Some(name) => {
            activity::log(&conn, &Actor::Dashboard, "revoke token", None, true, &name);
            Redirect::to(&with_notice("/tokens", &format!("Revoked {name}.")))
        }
        None => Redirect::to(&with_error("/tokens", "No such live token.")),
    }
    .into_response())
}
