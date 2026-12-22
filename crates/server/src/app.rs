//! Shared state, the router and error responses.

use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;

use crate::auth::LoginLimiter;
use crate::config::Config;
use crate::db::Db;
use crate::profiles::AfipLocks;
use crate::web;

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub config: Arc<Config>,
    pub login_limiter: Arc<LoginLimiter>,
    pub afip_locks: Arc<AfipLocks>,
}

impl AppState {
    pub fn new(db: Db, config: Config) -> Self {
        Self {
            db,
            config: Arc::new(config),
            login_limiter: Arc::new(LoginLimiter::default()),
            afip_locks: Arc::new(AfipLocks::default()),
        }
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(|| async { Redirect::to("/invoices") }))
        .route("/assets/jost.woff2", get(font))
        // For uptime monitors: up, and the database answers.
        .route("/healthz", get(healthz))
        .merge(crate::auth::routes())
        .merge(crate::api::routes())
        .merge(web::routes())
        .with_state(state)
}

/// Jost (SIL Open Font License, see `assets/jost-OFL.txt`), the dashboard's
/// typeface, served by the server itself so pages need nothing external.
async fn font() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "font/woff2"),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        &include_bytes!("../assets/jost.woff2")[..],
    )
}

async fn healthz(State(state): State<AppState>) -> (StatusCode, &'static str) {
    match state.db.conn().query_row("SELECT 1", [], |_| Ok(())) {
        Ok(()) => (StatusCode::OK, "ok"),
        Err(_) => (StatusCode::SERVICE_UNAVAILABLE, "database unavailable"),
    }
}

/// An error page: a status and a message for the user.
#[derive(Debug)]
pub struct AppError {
    pub status: StatusCode,
    pub message: String,
}

impl AppError {
    pub fn not_found(what: &str) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: format!("{what} not found"),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
        }
    }
}

impl<E: Into<anyhow::Error>> From<E> for AppError {
    fn from(error: E) -> Self {
        let error = error.into();
        eprintln!("error: {error:#}");
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("{error:#}"),
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let page = web::layout::bare(
            "Error",
            maud::html! {
                div.card.pad style="max-width: 520px" {
                    h1 { (self.status) }
                    (web::layout::callout("error", maud::html! { (self.message) }))
                    a.button href="/" { "Back to the dashboard" }
                }
            },
        );
        (self.status, page).into_response()
    }
}

pub type PageResult<T = Response> = Result<T, AppError>;
