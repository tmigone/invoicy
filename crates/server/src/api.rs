//! The HTTP API, for agents and scripts: JSON over `/api`, authenticated with
//! an API token (`Authorization: Bearer <token>`). See docs/server.md.

use afip::Environment;
use axum::extract::{FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::activity::{self, Actor};
use crate::app::AppState;
use crate::drafts::{self, Draft};
use crate::invoices::{self, Filter, Invoice};
use crate::issue::{self, Request};
use crate::profiles::{self, Certificate, Format, Profile};
use crate::tokens;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/profiles", get(list_profiles))
        .route("/api/drafts", get(list_drafts))
        .route(
            "/api/drafts/{profile}/{name}",
            get(get_draft).put(put_draft).delete(delete_draft),
        )
        .route("/api/invoices", get(list_invoices).post(create_invoice))
        .route("/api/invoices/{id}", get(get_invoice))
        .route("/api/invoices/{id}/pdf", get(invoice_pdf))
        .route("/api/schema/{format}", get(schema))
}

/// An API error: a status and `{"error": message}`.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
    /// Extra fields for the body (e.g. the failed invoice).
    extra: Option<Value>,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            extra: None,
        }
    }

    fn not_found(what: &str) -> Self {
        Self::new(StatusCode::NOT_FOUND, format!("{what} not found"))
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(error: E) -> Self {
        let error = error.into();
        eprintln!("api error: {error:#}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, format!("{error:#}"))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = json!({ "error": self.message });
        if let (Some(Value::Object(extra)), Value::Object(body)) = (self.extra, &mut body) {
            body.extend(extra);
        }
        (self.status, Json(body)).into_response()
    }
}

type ApiResult<T = Response> = Result<T, ApiError>;

/// A request authenticated with an API token.
pub struct Client {
    /// The token's name.
    pub token: String,
}

impl Client {
    fn actor(&self) -> Actor {
        Actor::Token(self.token.clone())
    }
}

impl FromRequestParts<AppState> for Client {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let unauthorized = || {
            ApiError::new(
                StatusCode::UNAUTHORIZED,
                "missing or invalid API token (Authorization: Bearer <token>)",
            )
        };
        let secret = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or_else(unauthorized)?;
        let name =
            tokens::authenticate(&state.db.conn(), secret.trim())?.ok_or_else(unauthorized)?;
        Ok(Client { token: name })
    }
}

fn find_profile(state: &AppState, slug: &str) -> Result<Profile, ApiError> {
    profiles::get(&state.db.conn(), slug)?.ok_or_else(|| ApiError::not_found("profile"))
}

fn profile_json(state: &AppState, profile: &Profile) -> Value {
    let data_dir = &state.config.data_dir;
    let mut value = json!({
        "slug": profile.slug,
        "format": profile.format.as_str(),
        "name": profile.display_name(data_dir),
    });
    match profile.format {
        Format::AfipC => {
            if let Ok(emisor) = profile.emisor(data_dir) {
                value["cuit"] = json!(emisor.cuit);
                value["punto_venta"] = json!(emisor.punto_venta);
                value["environment"] = json!(match emisor.environment {
                    Environment::Homologacion => "homologacion",
                    Environment::Produccion => "produccion",
                });
            }
            let ready = matches!(
                profiles::certificate(&profile.home(data_dir)),
                Certificate::Ready(_)
            );
            value["ready"] = json!(ready);
        }
        Format::Generic => value["ready"] = json!(true),
    }
    value
}

async fn list_profiles(_: Client, State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let profiles = profiles::list(&state.db.conn())?;
    let list: Vec<Value> = profiles.iter().map(|p| profile_json(&state, p)).collect();
    Ok(Json(json!({ "profiles": list })))
}

fn draft_json(profile: &Profile, draft: &Draft, with_toml: bool) -> Value {
    let mut value = json!({
        "profile": draft.profile,
        "name": draft.name,
        "updated_at": draft.updated_at,
        "incomplete": drafts::completeness(profile, &draft.toml),
    });
    if with_toml {
        value["toml"] = json!(draft.toml);
    }
    value
}

#[derive(Deserialize)]
struct DraftsQuery {
    profile: Option<String>,
}

async fn list_drafts(
    _: Client,
    State(state): State<AppState>,
    Query(query): Query<DraftsQuery>,
) -> ApiResult<Json<Value>> {
    let conn = state.db.conn();
    let profiles = profiles::list(&conn)?;
    let drafts = drafts::list(&conn, query.profile.as_deref())?;
    let list: Vec<Value> = drafts
        .iter()
        .filter_map(|d| {
            let profile = profiles.iter().find(|p| p.slug == d.profile)?;
            Some(draft_json(profile, d, false))
        })
        .collect();
    Ok(Json(json!({ "drafts": list })))
}

async fn get_draft(
    _: Client,
    State(state): State<AppState>,
    Path((profile, name)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let profile = find_profile(&state, &profile)?;
    let draft = drafts::get(&state.db.conn(), &profile.slug, &name)?
        .ok_or_else(|| ApiError::not_found("draft"))?;
    Ok(Json(draft_json(&profile, &draft, true)))
}

#[derive(Deserialize)]
struct DraftBody {
    toml: String,
}

async fn put_draft(
    client: Client,
    State(state): State<AppState>,
    Path((profile, name)): Path<(String, String)>,
    Json(body): Json<DraftBody>,
) -> ApiResult<Json<Value>> {
    let profile = find_profile(&state, &profile)?;
    let conn = state.db.conn();
    drafts::save(&conn, &profile, &name, &body.toml)
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    activity::log(
        &conn,
        &client.actor(),
        "save draft",
        Some(&profile.slug),
        true,
        &name,
    );
    let draft = drafts::get(&conn, &profile.slug, &name)?.expect("just saved");
    Ok(Json(draft_json(&profile, &draft, true)))
}

async fn delete_draft(
    client: Client,
    State(state): State<AppState>,
    Path((profile, name)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    let profile = find_profile(&state, &profile)?;
    let conn = state.db.conn();
    if !drafts::delete(&conn, &profile, &name)? {
        return Err(ApiError::not_found("draft"));
    }
    activity::log(
        &conn,
        &client.actor(),
        "delete draft",
        Some(&profile.slug),
        true,
        &name,
    );
    Ok(StatusCode::NO_CONTENT)
}

fn invoice_json(invoice: &Invoice) -> Value {
    json!({
        "id": invoice.id,
        "profile": invoice.profile,
        "status": invoice.status.as_str(),
        "number": invoice.number,
        "issue_date": invoice.issue_date,
        "client": invoice.client,
        "total": invoice.total,
        "currency": invoice.currency,
        "cae": invoice.cae,
        "draft": invoice.draft,
        "source": invoice.source,
        "error": invoice.error,
        "created_at": invoice.created_at,
        "pdf_url": invoice.has_pdf.then(|| format!("/api/invoices/{}/pdf", invoice.id)),
    })
}

#[derive(Deserialize)]
struct InvoicesQuery {
    profile: Option<String>,
    status: Option<String>,
    limit: Option<u32>,
}

async fn list_invoices(
    _: Client,
    State(state): State<AppState>,
    Query(query): Query<InvoicesQuery>,
) -> ApiResult<Json<Value>> {
    let filter = Filter {
        profile: query.profile,
        status: query.status,
        limit: Some(query.limit.unwrap_or(50).min(500)),
    };
    let list = invoices::list(&state.db.conn(), &filter)?;
    let list: Vec<Value> = list.iter().map(invoice_json).collect();
    Ok(Json(json!({ "invoices": list })))
}

fn find_invoice(state: &AppState, id: i64) -> Result<Invoice, ApiError> {
    invoices::get(&state.db.conn(), id)?.ok_or_else(|| ApiError::not_found("invoice"))
}

async fn get_invoice(
    _: Client,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let invoice = find_invoice(&state, id)?;
    let mut value = invoice_json(&invoice);
    value["record"] = json!(invoices::record(&state.db.conn(), id)?);
    Ok(Json(value))
}

async fn invoice_pdf(_: Client, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let invoice = find_invoice(&state, id)?;
    let pdf = invoices::pdf(&state.db.conn(), id)?.ok_or_else(|| ApiError::not_found("PDF"))?;
    let name = format!(
        "invoice-{}.pdf",
        invoice.number.as_deref().unwrap_or("draft")
    );
    Ok((
        [
            (header::CONTENT_TYPE, "application/pdf".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
        ],
        pdf,
    )
        .into_response())
}

async fn schema(_: Client, Path(format): Path<String>) -> ApiResult {
    let doc = invoicy::schema_doc::format(&format)
        .ok_or_else(|| ApiError::not_found(&format!("format {format}")))?;
    Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], doc).into_response())
}

#[derive(Deserialize)]
struct InvoiceBody {
    profile: String,
    /// A stored draft of the profile…
    draft: Option<String>,
    /// …or the draft's TOML.
    toml: Option<String>,
    /// Overrides: `{"key": value}` or `["key=value"]`.
    #[serde(default)]
    set: Value,
    #[serde(default)]
    dry_run: bool,
}

/// The overrides as `KEY=VALUE` strings, as `invoicy generate --set` takes them.
fn overrides(set: &Value) -> Result<Vec<String>, ApiError> {
    let scalar = |key: &str, value: &Value| match value {
        Value::String(s) => Ok(format!("{key}={s}")),
        Value::Number(n) => Ok(format!("{key}={n}")),
        Value::Bool(b) => Ok(format!("{key}={b}")),
        _ => Err(ApiError::bad_request(format!(
            "set.{key} must be a string, number or boolean"
        ))),
    };
    match set {
        Value::Null => Ok(Vec::new()),
        Value::Object(map) => map.iter().map(|(k, v)| scalar(k, v)).collect(),
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(s) if s.contains('=') => Ok(s.clone()),
                _ => Err(ApiError::bad_request(
                    "set items must be \"key=value\" strings",
                )),
            })
            .collect(),
        _ => Err(ApiError::bad_request(
            "set must be an object or a list of \"key=value\"",
        )),
    }
}

const IDEMPOTENCY_KEY: &str = "idempotency-key";

async fn create_invoice(
    client: Client,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<InvoiceBody>,
) -> ApiResult {
    let profile = find_profile(&state, &body.profile)?;
    let (draft, toml) = match (&body.draft, body.toml) {
        (Some(name), None) => {
            let draft = drafts::get(&state.db.conn(), &profile.slug, name)?
                .ok_or_else(|| ApiError::not_found("draft"))?;
            (Some(draft.name), draft.toml)
        }
        (None, Some(toml)) => (None, toml),
        _ => return Err(ApiError::bad_request("pass either draft or toml")),
    };
    let idempotency_key = headers
        .get(IDEMPOTENCY_KEY)
        .map(|v| v.to_str().map(|s| s.trim().to_string()))
        .transpose()
        .map_err(|_| ApiError::bad_request("invalid Idempotency-Key"))?
        .filter(|k| !k.is_empty());
    let request = Request {
        profile,
        draft,
        toml,
        set: overrides(&body.set)?,
        idempotency_key,
    };

    let actor = client.actor();
    if body.dry_run {
        let checked = issue::dry_run(&state, &actor, request)
            .await
            .map_err(issue_error)?;
        return Ok(Json(json!({ "dry_run": true, "summary": checked.summary })).into_response());
    }
    match issue::issue(&state, &actor, request).await {
        Ok(issued) => {
            let invoice = find_invoice(&state, issued.invoice_id)?;
            let body = json!({ "invoice": invoice_json(&invoice), "warning": issued.warning });
            Ok((StatusCode::CREATED, Json(body)).into_response())
        }
        Err(issue::Error::Replayed { invoice_id }) => {
            let invoice = find_invoice(&state, invoice_id)?;
            let status = match invoice.status {
                invoices::Status::Pending => StatusCode::CONFLICT,
                _ => StatusCode::OK,
            };
            let body = json!({ "invoice": invoice_json(&invoice), "replayed": true });
            Ok((status, Json(body)).into_response())
        }
        Err(e) => Err(issue_error(e)),
    }
}

fn issue_error(error: issue::Error) -> ApiError {
    match error {
        issue::Error::Invalid(message) => ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, message),
        issue::Error::Duplicate(message) => ApiError::new(StatusCode::CONFLICT, message),
        issue::Error::Rejected {
            invoice_id,
            message,
        } => ApiError {
            status: StatusCode::BAD_GATEWAY,
            message: format!("AFIP rejected the invoice: {message}"),
            extra: Some(json!({ "invoice_id": invoice_id })),
        },
        issue::Error::Replayed { invoice_id } => ApiError::new(
            StatusCode::CONFLICT,
            format!("this Idempotency-Key was already used for invoice {invoice_id}"),
        ),
        issue::Error::Internal(error) => error.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_accept_a_map_or_a_list() {
        let set = json!({ "invoice.number": "7", "items[0].rate": 10.5, "flag": true });
        let mut list = overrides(&set).unwrap();
        list.sort();
        assert_eq!(
            list,
            ["flag=true", "invoice.number=7", "items[0].rate=10.5"]
        );
        assert_eq!(overrides(&json!(["a=1"])).unwrap(), ["a=1"]);
        assert!(overrides(&Value::Null).unwrap().is_empty());
        assert!(overrides(&json!(["no-equals"])).is_err());
        assert!(overrides(&json!({ "a": [1] })).is_err());
        assert!(overrides(&json!("a=1")).is_err());
    }
}
