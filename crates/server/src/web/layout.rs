//! The dashboard's page frame and styles.

use maud::{DOCTYPE, Html, html};
use serde::Deserialize;

/// Dashboard sections: `(path, label)`, in navigation order.
const NAV: &[(&str, &str)] = &[
    ("/invoices", "Invoices"),
    ("/drafts", "Drafts"),
    ("/profiles", "Profiles"),
    ("/tokens", "Tokens"),
    ("/activity", "Activity"),
];

const CSS: &str = r#"
:root {
  --bg: #f7f7f5; --surface: #ffffff; --text: #1d1d1b; --muted: #6b6b66;
  --border: #e2e2dd; --accent: #2457c5; --accent-text: #ffffff;
  --ok: #1f7a3d; --error: #b42318; --warn: #9a6700; --code: #f0f0ec;
  color-scheme: light;
}
@media (prefers-color-scheme: dark) {
  :root {
    --bg: #161615; --surface: #1f1f1d; --text: #ececea; --muted: #9d9d97;
    --border: #33332f; --accent: #7aa2f7; --accent-text: #10131a;
    --ok: #5cc48a; --error: #f97066; --warn: #e3b341; --code: #262623;
    color-scheme: dark;
  }
}
* { box-sizing: border-box; }
body {
  margin: 0; background: var(--bg); color: var(--text);
  font: 15px/1.5 system-ui, -apple-system, "Segoe UI", sans-serif;
}
header {
  display: flex; flex-wrap: wrap; align-items: center; gap: 4px 20px;
  padding: 12px 24px; background: var(--surface); border-bottom: 1px solid var(--border);
}
header .brand { font-weight: 700; margin-right: 8px; }
header nav { display: flex; flex-wrap: wrap; gap: 4px 16px; flex: 1; }
header nav a { color: var(--muted); text-decoration: none; }
header nav a.active, header nav a:hover { color: var(--text); }
header form { margin: 0; }
main { max-width: 1100px; margin: 0 auto; padding: 24px; }
h1 { font-size: 1.5rem; margin: 0 0 16px; }
h2 { font-size: 1.15rem; margin: 28px 0 12px; }
a { color: var(--accent); }
table { width: 100%; border-collapse: collapse; background: var(--surface);
  border: 1px solid var(--border); border-radius: 8px; overflow: hidden; }
th, td { text-align: left; padding: 8px 12px; border-bottom: 1px solid var(--border); vertical-align: top; }
th { font-size: 0.8rem; text-transform: uppercase; letter-spacing: 0.04em; color: var(--muted); font-weight: 600; }
tr:last-child td { border-bottom: none; }
td.num { text-align: right; font-variant-numeric: tabular-nums; white-space: nowrap; }
.table-wrap { overflow-x: auto; }
.muted { color: var(--muted); }
.ok { color: var(--ok); }
.error { color: var(--error); }
.warn { color: var(--warn); }
p.error, p.notice, p.warn { padding: 10px 14px; border-radius: 6px; background: var(--surface);
  border: 1px solid currentColor; white-space: pre-wrap; }
p.notice { color: var(--ok); }
.badge { display: inline-block; padding: 1px 8px; border-radius: 999px; font-size: 0.8rem;
  border: 1px solid currentColor; white-space: nowrap; }
pre, code { font-family: ui-monospace, "SF Mono", Menlo, monospace; font-size: 0.85rem; }
pre { background: var(--code); padding: 12px; border-radius: 6px; overflow-x: auto; }
form.stack { display: grid; gap: 12px; max-width: 640px; }
form.inline { display: inline; }
label { display: grid; gap: 4px; font-weight: 500; }
label.check { display: flex; align-items: center; gap: 8px; font-weight: 400; }
input, select, textarea {
  font: inherit; padding: 7px 10px; border-radius: 6px; border: 1px solid var(--border);
  background: var(--surface); color: var(--text); width: 100%;
}
input[type=checkbox] { width: auto; }
textarea { min-height: 420px; line-height: 1.45;
  font-family: ui-monospace, "SF Mono", Menlo, monospace; font-size: 0.85rem; }
button, .button {
  font: inherit; padding: 7px 14px; border-radius: 6px; border: 1px solid var(--accent);
  background: var(--accent); color: var(--accent-text); cursor: pointer; text-decoration: none;
  display: inline-block;
}
button.secondary, .button.secondary { background: transparent; color: var(--accent); }
button.danger { background: transparent; color: var(--error); border-color: var(--error); }
.actions { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; margin: 12px 0; }
.filters { display: flex; flex-wrap: wrap; gap: 8px; align-items: end; margin-bottom: 16px; }
.filters label { flex: 1 1 140px; max-width: 220px; }
td.nowrap { white-space: nowrap; }
dl.fields { display: grid; grid-template-columns: max-content 1fr; gap: 6px 16px; margin: 0; }
dl.fields dt { color: var(--muted); }
dl.fields dd { margin: 0; overflow-wrap: anywhere; }
form.login { max-width: 340px; margin: 12vh auto 0; display: grid; gap: 14px; }
iframe.pdf { width: 100%; height: 80vh; border: 1px solid var(--border); border-radius: 6px; background: #fff; }
@media (max-width: 640px) {
  header, main { padding-left: 16px; padding-right: 16px; }
  dl.fields { grid-template-columns: 1fr; }
}
"#;

fn head(title: &str) -> Html {
    html! {
        (DOCTYPE)
        meta charset="utf-8";
        meta name="viewport" content="width=device-width, initial-scale=1";
        title { (title) " · invoicy" }
        style { (Html::from_already_escaped(CSS.to_string())) }
    }
}

/// A dashboard page: navigation (with `active` highlighted) around `body`.
pub fn page(title: &str, active: &str, body: Html) -> Html {
    html! {
        (head(title))
        header {
            span.brand { "invoicy" }
            nav {
                @for (path, label) in NAV {
                    a href=(path) class=[(*path == active).then_some("active")] { (label) }
                }
            }
            form method="post" action="/logout" {
                button.secondary { "Log out" }
            }
        }
        main { (body) }
    }
}

/// A page without navigation (login, errors).
pub fn bare(title: &str, body: Html) -> Html {
    html! {
        (head(title))
        main { (body) }
    }
}

/// The notice or error a redirect asked a page to show (`?notice=` /
/// `?error=`), so a form's result survives the redirect after it.
#[derive(Debug, Default, Deserialize)]
pub struct Flash {
    pub notice: Option<String>,
    pub error: Option<String>,
}

impl Flash {
    pub fn render(&self) -> Html {
        html! {
            @if let Some(notice) = &self.notice { p.notice { (notice) } }
            @if let Some(error) = &self.error { p.error { (error) } }
        }
    }
}

/// `path?notice=<message>`.
pub fn with_notice(path: &str, message: &str) -> String {
    with_param(path, "notice", message)
}

/// `path?error=<message>`.
pub fn with_error(path: &str, message: &str) -> String {
    with_param(path, "error", message)
}

fn with_param(path: &str, key: &str, value: &str) -> String {
    let sep = if path.contains('?') { '&' } else { '?' };
    format!("{path}{sep}{key}={}", encode(value))
}

/// Percent-encode a query value.
fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flash_params_are_encoded() {
        assert_eq!(
            with_notice("/x", "Saved & done"),
            "/x?notice=Saved%20%26%20done"
        );
        assert_eq!(with_error("/x?a=1", "ñ"), "/x?a=1&error=%C3%B1");
    }
}
