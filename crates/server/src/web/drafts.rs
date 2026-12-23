//! Draft pages: list, create, edit, and dry-run / preview / issue.

use afip::Environment;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Redirect};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use maud::{Html, html};
use serde::Deserialize;

use super::icons::icon;
use super::layout::{self, Flash, callout, with_error, with_notice};
use super::profiles::find as find_profile;
use crate::activity::{self, Actor};
use crate::app::{AppError, AppState, PageResult};
use crate::auth::User;
use crate::drafts::{self, Draft};
use crate::issue::{self, Request};
use crate::profiles::{self, Format, Profile};
use crate::{db, invoices};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/drafts", get(list))
        .route("/drafts/new", get(new_page).post(create))
        .route("/drafts/{profile}/{name}", get(edit).post(save))
        .route("/drafts/{profile}/{name}/delete", post(delete))
        .route("/drafts/{profile}/{name}/run", post(run))
}

fn draft_path(draft: &Draft) -> String {
    format!("/drafts/{}/{}", draft.profile, draft.name)
}

async fn list(
    _: User,
    State(state): State<AppState>,
    Query(flash): Query<Flash>,
) -> PageResult<Html> {
    let drafts = drafts::list(&state.db.conn(), None)?;
    Ok(layout::page(
        "Drafts",
        "/drafts",
        html! {
            h1 { "Drafts" }
            (flash.render())
            div.actions { a.button.primary href="/drafts/new" { (icon("plus")) "New draft" } }
            @if drafts.is_empty() {
                p.muted { "No drafts yet." }
            } @else {
                div.table-wrap { table {
                    thead { tr { th { "Draft" } th { "Profile" } th { "Updated" } } }
                    tbody {
                        @for d in &drafts {
                            tr {
                                td { a href=(draft_path(d)) { (d.name) } }
                                td { (d.profile) }
                                td.num.muted { (db::display_time(&d.updated_at)) }
                            }
                        }
                    }
                } }
            }
        },
    ))
}

#[derive(Deserialize)]
struct NewQuery {
    profile: Option<String>,
    #[serde(flatten)]
    flash: Flash,
}

async fn new_page(
    _: User,
    State(state): State<AppState>,
    Query(query): Query<NewQuery>,
) -> PageResult<Html> {
    let profiles = profiles::list(&state.db.conn())?;
    if profiles.is_empty() {
        return Err(AppError::bad_request("Create a profile first."));
    }
    let chosen = query
        .profile
        .as_deref()
        .and_then(|slug| profiles.iter().find(|p| p.slug == slug))
        .unwrap_or(&profiles[0]);
    Ok(layout::page(
        "New draft",
        "/drafts",
        html! {
            h1 { "New draft" }
            (query.flash.render())
            form.toolbar method="get" action="/drafts/new" {
                label { "Profile"
                    select name="profile" onchange="this.form.submit()" {
                        @for p in &profiles {
                            option value=(p.slug) selected[p.slug == chosen.slug] { (p.slug) " (" (p.format.as_str()) ")" }
                        }
                    }
                }
                noscript { button { "Change profile" } }
            }
            div.editor {
                form.stack method="post" action="/drafts/new" {
                    input type="hidden" name="profile" value=(chosen.slug);
                    label { "Name" input name="name" required placeholder="acme-monthly"; }
                    label { "Draft (TOML)"
                        textarea name="toml" spellcheck="false" { (drafts::template(chosen.format)) }
                    }
                    div { button.primary { "Create draft" } }
                }
                (fields_panel(chosen.format))
            }
        },
    ))
}

/// The format's fields, beside the draft editor.
fn fields_panel(format: Format) -> Html {
    let doc = invoicy::schema_doc::format(format.as_str()).unwrap_or_default();
    // Skip the "Format: <name>" heading: the panel has its own.
    let fields = doc
        .split_once("\n\n")
        .map_or(doc.as_str(), |(_, rest)| rest);
    // A generic profile provides [company]: it isn't written in drafts.
    let fields: String = fields
        .lines()
        .filter(|line| !(format == Format::Generic && line.trim_start().starts_with("company.")))
        .map(|line| format!("{line}\n"))
        .collect();
    html! {
        aside.fields-panel {
            div.fields-title { "Fields of " code { (format.as_str()) } }
            pre { (fields) }
        }
    }
}

#[derive(Deserialize)]
struct CreateForm {
    profile: String,
    name: String,
    toml: String,
}

async fn create(
    _: User,
    State(state): State<AppState>,
    Form(form): Form<CreateForm>,
) -> PageResult {
    let profile = find_profile(&state, &form.profile)?;
    let name = form.name.trim();
    let back = format!("/drafts/new?profile={}", profile.slug);
    let conn = state.db.conn();
    if drafts::get(&conn, &profile.slug, name)?.is_some() {
        return Ok(Redirect::to(&with_error(
            &back,
            &format!("{} already has a draft named {name}", profile.slug),
        ))
        .into_response());
    }
    match drafts::save(&conn, &profile, name, &form.toml) {
        Ok(()) => {
            activity::log(
                &conn,
                &Actor::Dashboard,
                "create draft",
                Some(&profile.slug),
                true,
                name,
            );
            let path = format!("/drafts/{}/{name}", profile.slug);
            Ok(Redirect::to(&with_notice(&path, "Draft created.")).into_response())
        }
        Err(e) => Ok(Redirect::to(&with_error(&back, &e.to_string())).into_response()),
    }
}

fn find(state: &AppState, profile: &str, name: &str) -> Result<(Profile, Draft), AppError> {
    let profile = find_profile(state, profile)?;
    let draft = drafts::get(&state.db.conn(), &profile.slug, name)?
        .ok_or_else(|| AppError::not_found("Draft"))?;
    Ok((profile, draft))
}

/// Preview PDF: fetch the preview and open it in a new tab, or show the
/// error on this page like a dry run's (instead of an error page in the new
/// tab). Without JavaScript the button posts to a new tab, which shows the
/// draft page with the error.
const PREVIEW_SCRIPT: &str = r#"
document.getElementById("preview").addEventListener("click", async (event) => {
  event.preventDefault();
  const form = document.getElementById("run-form");
  const body = new URLSearchParams(new FormData(form));
  body.set("action", "preview");
  // Opened now, while handling the click, so popup blockers allow it.
  const tab = window.open("", "_blank");
  const result = document.getElementById("run-result");
  try {
    // getAttribute: the form's "action" buttons shadow form.action.
    const response = await fetch(form.getAttribute("action"), {
      method: "POST", body, headers: { "X-Invoicy-Preview": "1" },
    });
    if (response.ok && response.headers.get("content-type") === "application/pdf") {
      const url = URL.createObjectURL(await response.blob());
      if (tab) { tab.location = url; } else { window.location = url; }
      result.replaceChildren();
      return;
    }
    const error = response.headers.get("content-type")?.includes("json")
      ? (await response.json()).error : `Preview failed (${response.status}).`;
    if (tab) tab.close();
    const banner = document.getElementById("preview-error").content.cloneNode(true);
    banner.querySelector(".message").textContent = error;
    result.replaceChildren(banner);
    result.scrollIntoView({ block: "nearest" });
  } catch (e) {
    if (tab) tab.close();
    form.submit();
  }
});
"#;

/// The result of a dry run, shown on the draft's page.
struct DryRun {
    ok: bool,
    lines: Vec<String>,
}

#[derive(Deserialize, Default)]
struct EditQuery {
    #[serde(flatten)]
    flash: Flash,
}

async fn edit(
    _: User,
    State(state): State<AppState>,
    Path((profile, name)): Path<(String, String)>,
    Query(query): Query<EditQuery>,
) -> PageResult<Html> {
    let (profile, draft) = find(&state, &profile, &name)?;
    Ok(edit_page(&state, &profile, &draft, &query.flash, "", None))
}

fn edit_page(
    state: &AppState,
    profile: &Profile,
    draft: &Draft,
    flash: &Flash,
    set: &str,
    dry_run: Option<DryRun>,
) -> Html {
    let path = draft_path(draft);
    let production = profile.format == Format::AfipC
        && profile
            .emisor(&state.config.data_dir)
            .is_ok_and(|e| e.environment == Environment::Produccion);
    let confirm = if production {
        "Issue a REAL invoice in AFIP producción? This cannot be undone."
    } else {
        "Issue this invoice?"
    };
    layout::page(
        &draft.name,
        "/drafts",
        html! {
            h1 { (draft.name) " " span.sub { "· " a href={ "/profiles/" (profile.slug) } { (profile.slug) } } }
            (flash.render())

            h2 { "Issue" }
            @if production {
                (callout("warn", html! { "This profile is in AFIP producción: issuing creates a real, fiscally valid invoice." }))
            }
            div #run-result {
                @if let Some(dry_run) = dry_run {
                    @if dry_run.ok {
                        (callout("notice", html! { strong { "Dry run passed. Nothing was issued." } "\n" (dry_run.lines.join("\n")) }))
                    } @else {
                        (callout("error", html! { (dry_run.lines.join("\n")) }))
                    }
                }
            }
            // Filled in by the preview script with an error.
            template #preview-error { (callout("error", html! { span.message {} })) }
            form.stack #run-form method="post" action={ (path) "/run" } {
                label { span { "Overrides, one " code { "KEY=VALUE" } " per line (as " code { "invoicy generate --set" } ")" }
                    textarea name="set" spellcheck="false" style="min-height: 90px"
                        placeholder="comprobante.periodo_desde=01/12/2026" { (set) }
                }
                div.actions {
                    button name="action" value="dry_run" { (icon("play")) "Dry run" }
                    button #preview name="action" value="preview" formtarget="_blank" { (icon("eye")) "Preview PDF" }
                    button.primary name="action" value="issue" onclick={ "return confirm('" (confirm) "')" } { (icon("send")) "Issue" }
                }
            }

            script { (Html::from_already_escaped(PREVIEW_SCRIPT.to_string())) }

            h2 { "Draft" }
            div.editor {
                form.stack method="post" action=(path) {
                    textarea name="toml" spellcheck="false" { (draft.toml) }
                    div.actions {
                        button.primary { "Save" }
                        span.muted { "Updated " (db::display_time(&draft.updated_at)) }
                    }
                }
                (fields_panel(profile.format))
            }
            form method="post" action={ (path) "/delete" } onsubmit="return confirm('Delete this draft?')" {
                button.danger { "Delete draft" }
            }
        },
    )
}

#[derive(Deserialize)]
struct SaveForm {
    toml: String,
}

async fn save(
    _: User,
    State(state): State<AppState>,
    Path((profile, name)): Path<(String, String)>,
    Form(form): Form<SaveForm>,
) -> PageResult {
    let (profile, draft) = find(&state, &profile, &name)?;
    let path = draft_path(&draft);
    let conn = state.db.conn();
    Ok(match drafts::save(&conn, &profile, &name, &form.toml) {
        Ok(()) => {
            activity::log(
                &conn,
                &Actor::Dashboard,
                "edit draft",
                Some(&profile.slug),
                true,
                &name,
            );
            Redirect::to(&with_notice(&path, "Saved."))
        }
        Err(e) => Redirect::to(&with_error(&path, &format!("Not saved: {e}"))),
    }
    .into_response())
}

async fn delete(
    _: User,
    State(state): State<AppState>,
    Path((profile, name)): Path<(String, String)>,
) -> PageResult {
    let (profile, _) = find(&state, &profile, &name)?;
    let conn = state.db.conn();
    drafts::delete(&conn, &profile, &name)?;
    activity::log(
        &conn,
        &Actor::Dashboard,
        "delete draft",
        Some(&profile.slug),
        true,
        &name,
    );
    Ok(Redirect::to(&with_notice("/drafts", &format!("Deleted {name}."))).into_response())
}

#[derive(Deserialize)]
struct RunForm {
    action: String,
    #[serde(default)]
    set: String,
}

/// The overrides textarea: one `KEY=VALUE` per non-empty line.
fn overrides(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

async fn run(
    _: User,
    State(state): State<AppState>,
    Path((profile, name)): Path<(String, String)>,
    headers: HeaderMap,
    Form(form): Form<RunForm>,
) -> PageResult {
    let (profile, draft) = find(&state, &profile, &name)?;
    let request = Request {
        profile: profile.clone(),
        draft: Some(draft.name.clone()),
        toml: draft.toml.clone(),
        set: overrides(&form.set),
        idempotency_key: None,
    };
    let actor = Actor::Dashboard;
    match form.action.as_str() {
        "dry_run" => {
            let dry_run = match issue::dry_run(&state, &actor, request).await {
                Ok(checked) => DryRun {
                    ok: true,
                    lines: checked.summary,
                },
                Err(e) => DryRun {
                    ok: false,
                    lines: vec![e.to_string()],
                },
            };
            Ok(edit_page(
                &state,
                &profile,
                &draft,
                &Flash::default(),
                &form.set,
                Some(dry_run),
            )
            .into_response())
        }
        "preview" => match issue::dry_run(&state, &actor, request).await {
            Ok(checked) => Ok((
                [
                    (header::CONTENT_TYPE, "application/pdf".to_string()),
                    (
                        header::CONTENT_DISPOSITION,
                        format!("inline; filename=\"{name}-preview.pdf\""),
                    ),
                ],
                checked.pdf,
            )
                .into_response()),
            // The preview script shows this on the draft page.
            Err(e) if headers.contains_key("x-invoicy-preview") => Ok((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(serde_json::json!({ "error": e.to_string() })),
            )
                .into_response()),
            // Without JavaScript: the draft page, with the error.
            Err(e) => {
                let dry_run = DryRun {
                    ok: false,
                    lines: vec![e.to_string()],
                };
                Ok(edit_page(
                    &state,
                    &profile,
                    &draft,
                    &Flash::default(),
                    &form.set,
                    Some(dry_run),
                )
                .into_response())
            }
        },
        "issue" => match issue::issue(&state, &actor, request).await {
            Ok(issued) => {
                let path = format!("/invoices/{}", issued.invoice_id);
                let message = match &issued.warning {
                    Some(warning) => {
                        Redirect::to(&with_error(&path, &format!("Issued, but: {warning}")))
                    }
                    None => Redirect::to(&with_notice(
                        &path,
                        &format!(
                            "Issued {} for {}.",
                            issued.facts.number,
                            invoices::money(issued.facts.total, &issued.facts.currency)
                        ),
                    )),
                };
                Ok(message.into_response())
            }
            Err(issue::Error::Rejected { invoice_id, .. }) => {
                // The invoice page shows AFIP's answer.
                Ok(Redirect::to(&format!("/invoices/{invoice_id}")).into_response())
            }
            Err(e) => {
                let dry_run = DryRun {
                    ok: false,
                    lines: vec![format!("Nothing was issued: {e}")],
                };
                Ok(edit_page(
                    &state,
                    &profile,
                    &draft,
                    &Flash::default(),
                    &form.set,
                    Some(dry_run),
                )
                .into_response())
            }
        },
        other => Err(AppError::bad_request(format!("unknown action {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_are_one_per_line() {
        assert_eq!(
            overrides("a=1\n\n  b.c=2 \r\n"),
            vec!["a=1".to_string(), "b.c=2".to_string()]
        );
    }
}
