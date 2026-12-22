//! Dashboard login: one user and password from the environment, and
//! sessions kept in the database.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Router};
use axum_extra::extract::CookieJar;
use axum_extra::extract::cookie::{Cookie, SameSite};
use maud::{Html, html};
use rand::RngCore;
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::activity::{self, Actor};
use crate::app::{AppState, PageResult};
use crate::db;
use crate::web::layout;

const SESSION_COOKIE: &str = "invoicy_session";
const SESSION_DAYS: i64 = 30;

/// Failed logins allowed within [`LOGIN_WINDOW`] before logins are refused.
const MAX_FAILED_LOGINS: usize = 5;
const LOGIN_WINDOW: Duration = Duration::from_secs(15 * 60);

/// A new random secret: 32 bytes, hex-encoded.
pub fn random_secret() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// What the database stores instead of a secret.
pub fn hash_secret(secret: &str) -> String {
    hex::encode(Sha256::digest(secret.as_bytes()))
}

/// Compare two secrets in constant time (hashing first evens out lengths).
fn secrets_match(a: &str, b: &str) -> bool {
    Sha256::digest(a.as_bytes())
        .ct_eq(&Sha256::digest(b.as_bytes()))
        .into()
}

/// Recent failed logins, to refuse logins after too many failures.
#[derive(Default)]
pub struct LoginLimiter(Mutex<VecDeque<Instant>>);

impl LoginLimiter {
    fn prune(failures: &mut VecDeque<Instant>) {
        while failures.front().is_some_and(|t| t.elapsed() > LOGIN_WINDOW) {
            failures.pop_front();
        }
    }

    fn locked(&self) -> bool {
        let mut failures = self.0.lock().unwrap_or_else(|e| e.into_inner());
        Self::prune(&mut failures);
        failures.len() >= MAX_FAILED_LOGINS
    }

    fn fail(&self) {
        let mut failures = self.0.lock().unwrap_or_else(|e| e.into_inner());
        Self::prune(&mut failures);
        failures.push_back(Instant::now());
    }
}

/// A logged-in dashboard user. Handlers that take it are behind the login:
/// without a valid session, the request is redirected to the login page.
pub struct User;

impl FromRequestParts<AppState> for User {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        let jar = CookieJar::from_headers(&parts.headers);
        let valid = match jar.get(SESSION_COOKIE) {
            Some(cookie) => session_valid(state, cookie.value()),
            None => false,
        };
        if valid {
            Ok(User)
        } else {
            Err(Redirect::to("/login").into_response())
        }
    }
}

fn session_valid(state: &AppState, token: &str) -> bool {
    let conn = state.db.conn();
    let found: Option<String> = conn
        .query_row(
            "SELECT expires_at FROM sessions WHERE token_hash = ?1",
            [hash_secret(token)],
            |row| row.get(0),
        )
        .optional()
        .unwrap_or(None);
    found.is_some_and(|expires_at| expires_at > db::now())
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/login", get(login_page).post(login))
        .route("/logout", post(logout))
}

async fn login_page() -> Html {
    login_form(None)
}

fn login_form(error: Option<&str>) -> Html {
    layout::bare(
        "Log in",
        html! {
            form.login.card method="post" action="/login" {
                (layout::login_card(html! { p.muted style="margin: 0" { "Sign in to manage your invoices." } }))
                @if let Some(error) = error {
                    (layout::callout("error", html! { (error) }))
                }
                label { "User" input name="user" autocomplete="username" required autofocus; }
                label { "Password" input type="password" name="password" autocomplete="current-password" required; }
                button.primary style="justify-content: center" { "Log in" }
            }
        },
    )
}

#[derive(Deserialize)]
struct LoginForm {
    user: String,
    password: String,
}

async fn login(
    State(state): State<AppState>,
    jar: CookieJar,
    Form(form): Form<LoginForm>,
) -> PageResult {
    if state.login_limiter.locked() {
        return Ok(
            login_form(Some("Too many failed logins. Try again in a few minutes.")).into_response(),
        );
    }
    let config = &state.config;
    // Check both, so a wrong user takes as long as a wrong password.
    let user_ok = secrets_match(&form.user, &config.user);
    let password_ok = secrets_match(&form.password, &config.password);
    if !(user_ok && password_ok) {
        state.login_limiter.fail();
        activity::log(
            &state.db.conn(),
            &Actor::Dashboard,
            "login",
            None,
            false,
            "wrong user or password",
        );
        return Ok(login_form(Some("Wrong user or password.")).into_response());
    }

    let token = random_secret();
    let expires = chrono::Utc::now() + chrono::Duration::days(SESSION_DAYS);
    {
        let conn = state.db.conn();
        conn.execute("DELETE FROM sessions WHERE expires_at <= ?1", [db::now()])?;
        conn.execute(
            "INSERT INTO sessions (token_hash, created_at, expires_at) VALUES (?1, ?2, ?3)",
            params![
                hash_secret(&token),
                db::now(),
                expires.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
            ],
        )?;
        activity::log(&conn, &Actor::Dashboard, "login", None, true, "");
    }

    let cookie = Cookie::build((SESSION_COOKIE, token))
        .path("/")
        .http_only(true)
        // Strict: the browser never sends the session on cross-site
        // requests, which is what protects the dashboard's forms from CSRF.
        .same_site(SameSite::Strict)
        .secure(config.secure_cookie)
        .max_age(time_days(SESSION_DAYS))
        .build();
    Ok((jar.add(cookie), Redirect::to("/")).into_response())
}

async fn logout(State(state): State<AppState>, jar: CookieJar) -> PageResult {
    if let Some(cookie) = jar.get(SESSION_COOKIE) {
        state.db.conn().execute(
            "DELETE FROM sessions WHERE token_hash = ?1",
            [hash_secret(cookie.value())],
        )?;
    }
    let jar = jar.remove(Cookie::build(SESSION_COOKIE).path("/"));
    Ok((jar, Redirect::to("/login")).into_response())
}

fn time_days(days: i64) -> time::Duration {
    time::Duration::days(days)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_compare_by_value() {
        assert!(secrets_match("hunter2", "hunter2"));
        assert!(!secrets_match("hunter2", "hunter3"));
        assert!(!secrets_match("", "x"));
    }

    #[test]
    fn logins_lock_after_repeated_failures() {
        let limiter = LoginLimiter::default();
        for _ in 0..MAX_FAILED_LOGINS - 1 {
            limiter.fail();
        }
        assert!(!limiter.locked());
        limiter.fail();
        assert!(limiter.locked());
    }

    #[test]
    fn secrets_are_random_and_stored_hashed() {
        let (a, b) = (random_secret(), random_secret());
        assert_ne!(a, b);
        assert_eq!(a.len(), 64);
        assert_ne!(hash_secret(&a), a);
        assert_eq!(hash_secret(&a), hash_secret(&a));
    }
}
