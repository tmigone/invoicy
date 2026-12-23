//! The dashboard's page frame and styles: a sidebar, a breadcrumb bar, and
//! the content.

use maud::{DOCTYPE, Html, html};
use serde::Deserialize;

use super::icons::icon;

/// A navigation entry: `(path, label, icon)`.
type NavItem = (&'static str, &'static str, &'static str);

/// Navigation: `(section, entries)`, in order. The first section has no
/// heading.
const NAV: &[(&str, &[NavItem])] = &[
    (
        "",
        &[
            ("/", "Overview", "overview"),
            ("/invoices", "Invoices", "invoices"),
            ("/drafts", "Drafts", "drafts"),
        ],
    ),
    (
        "Setup",
        &[
            ("/profiles", "Profiles", "profiles"),
            ("/tokens", "API tokens", "tokens"),
        ],
    ),
    ("Monitor", &[("/activity", "Activity", "activity")]),
];

const CSS: &str = r#"
@font-face {
  font-family: "Jost"; font-style: normal; font-weight: 300 700; font-display: swap;
  src: url("/assets/jost.woff2") format("woff2");
}
:root {
  --bg: #fbfbfa; --sidebar: #f5f5f3; --surface: #ffffff; --hover: #efefec;
  --text: #18181b; --text-2: #52514e; --muted: #85847f;
  --border: #e6e5e1; --border-strong: #d6d5d0;
  --accent: #4f46e5; --accent-soft: #eef0ff; --accent-text: #ffffff;
  --ok: #15803d; --ok-soft: #ecfdf3; --error: #b42318; --error-soft: #fef3f2;
  --warn: #a15c07; --warn-soft: #fffaeb; --code: #f3f3f0;
  --series-1: #2a78d6; --series-2: #eb6834; --series-3: #1baf7a; --grid: #ecebe7;
  --shadow: 0 1px 2px rgba(16, 24, 40, 0.05);
  color-scheme: light;
}
@media (prefers-color-scheme: dark) {
  :root {
    --bg: #131312; --sidebar: #181817; --surface: #1c1c1b; --hover: #262624;
    --text: #f4f4f2; --text-2: #c3c2b7; --muted: #8f8e88;
    --border: #2b2b29; --border-strong: #3a3a37;
    --accent: #8b8cf8; --accent-soft: #23233a; --accent-text: #111122;
    --ok: #4ade80; --ok-soft: #14271c; --error: #f97066; --error-soft: #2d1715;
    --warn: #fbbf24; --warn-soft: #2b2312; --code: #222220;
    --series-1: #3987e5; --series-2: #d95926; --series-3: #199e70; --grid: #2a2a28;
    --shadow: none;
    color-scheme: dark;
  }
}
* { box-sizing: border-box; }
html, body { margin: 0; }
body {
  background: var(--bg); color: var(--text);
  font: 15px/1.5 "Jost", system-ui, -apple-system, "Segoe UI", sans-serif;
  -webkit-font-smoothing: antialiased;
}
.icon { width: 18px; height: 18px; flex: none; }
a { color: var(--accent); text-decoration: none; }
a:hover { text-decoration: underline; }

/* Frame */
.app { display: grid; grid-template-columns: 248px minmax(0, 1fr); min-height: 100vh; }
.app > div { min-width: 0; }
.sidebar {
  position: sticky; top: 0; height: 100vh; display: flex; flex-direction: column;
  background: var(--sidebar); border-right: 1px solid var(--border); padding: 16px 12px;
}
.brand { display: flex; align-items: center; gap: 10px; padding: 4px 8px 18px;
  font-weight: 600; font-size: 1.2rem; color: var(--text); letter-spacing: -0.01em; }
.brand .mark { display: grid; place-items: center; width: 30px; height: 30px; border-radius: 8px;
  background: var(--accent); color: var(--accent-text); }
.brand .mark .icon { width: 17px; height: 17px; }
.sidebar nav { display: grid; gap: 2px; }
.sidebar .section { margin: 18px 10px 6px; font-size: 0.75rem; font-weight: 500;
  color: var(--muted); text-transform: uppercase; letter-spacing: 0.06em; }
.sidebar nav a {
  display: flex; align-items: center; gap: 10px; padding: 7px 10px; border-radius: 8px;
  color: var(--text-2); border: 1px solid transparent; font-weight: 450;
}
.sidebar nav a:hover { background: var(--hover); color: var(--text); text-decoration: none; }
.sidebar nav a.active { background: var(--accent-soft); color: var(--text);
  border-color: color-mix(in srgb, var(--accent) 45%, transparent); }
.sidebar nav a.active .icon { color: var(--accent); }
.sidebar .foot { margin-top: auto; display: flex; align-items: center; gap: 8px;
  padding: 12px 8px 0; border-top: 1px solid var(--border); color: var(--text-2); font-size: 0.9rem; }
.sidebar .foot form { margin-left: auto; }
.icon-button { display: inline-grid; place-items: center; width: 32px; height: 32px; padding: 0;
  border-radius: 8px; border: 1px solid transparent; background: transparent; color: var(--text-2); cursor: pointer; }
.icon-button:hover { background: var(--hover); color: var(--text); }
.topbar { display: flex; align-items: center; gap: 8px; height: 56px; padding: 0 32px;
  border-bottom: 1px solid var(--border); color: var(--muted); font-size: 0.95rem; }
.topbar a { color: var(--muted); display: inline-flex; }
.topbar a:hover { color: var(--text); text-decoration: none; }
.topbar .sep { color: var(--border-strong); }
.topbar .here { color: var(--text); font-weight: 500; }
main { padding: 28px 32px 48px; max-width: 1240px; }

/* Type */
h1 { font-size: 1.6rem; font-weight: 600; letter-spacing: -0.015em; margin: 0 0 20px;
  display: flex; align-items: center; flex-wrap: wrap; gap: 10px; }
h1 .sub { color: var(--muted); font-weight: 400; }
h2 { font-size: 1.05rem; font-weight: 600; margin: 32px 0 12px; }
.muted { color: var(--muted); }
.ok { color: var(--ok); } .error { color: var(--error); } .warn { color: var(--warn); }
pre, code { font-family: ui-monospace, "SF Mono", Menlo, monospace; font-size: 0.82rem; }
code { background: var(--code); padding: 1px 5px; border-radius: 4px; }
pre { background: var(--code); padding: 14px 16px; border-radius: 10px; overflow-x: auto; }
pre code { background: none; padding: 0; }

/* Messages */
.callout { display: flex; gap: 10px; align-items: flex-start; padding: 12px 14px; border-radius: 10px;
  border: 1px solid; margin: 0 0 16px; white-space: pre-wrap; }
.callout .icon { margin-top: 2px; }
.callout.notice { color: var(--ok); background: var(--ok-soft); border-color: color-mix(in srgb, var(--ok) 30%, transparent); }
.callout.error { color: var(--error); background: var(--error-soft); border-color: color-mix(in srgb, var(--error) 30%, transparent); }
.callout.warn { color: var(--warn); background: var(--warn-soft); border-color: color-mix(in srgb, var(--warn) 30%, transparent); }
.callout > div { color: var(--text); }

/* Badges */
.badge { display: inline-flex; align-items: center; gap: 6px; padding: 1px 9px; border-radius: 999px;
  font-size: 0.8rem; font-weight: 500; white-space: nowrap; border: 1px solid var(--border);
  background: var(--surface); color: var(--text-2); }
.badge::before { content: ""; width: 6px; height: 6px; border-radius: 50%; background: currentColor; }
.badge.plain::before { display: none; }
.badge.ok { color: var(--ok); background: var(--ok-soft); border-color: transparent; }
.badge.error { color: var(--error); background: var(--error-soft); border-color: transparent; }
.badge.warn { color: var(--warn); background: var(--warn-soft); border-color: transparent; }

/* Cards and tables */
.card { background: var(--surface); border: 1px solid var(--border); border-radius: 12px; box-shadow: var(--shadow); }
.card.pad { padding: 18px 20px; }
.table-wrap { overflow-x: auto; background: var(--surface); border: 1px solid var(--border);
  border-radius: 12px; box-shadow: var(--shadow); }
table { width: 100%; border-collapse: collapse; }
th, td { text-align: left; padding: 11px 16px; border-bottom: 1px solid var(--border); vertical-align: middle; }
th { font-size: 0.78rem; font-weight: 500; color: var(--muted); background: var(--surface); }
tr:last-child td { border-bottom: none; }
tbody tr:hover td { background: color-mix(in srgb, var(--hover) 55%, transparent); }
td.num, th.num { text-align: right; font-variant-numeric: tabular-nums; white-space: nowrap; }
td.nowrap { white-space: nowrap; }
td a { font-weight: 500; }

/* Forms */
form.stack { display: grid; gap: 14px; max-width: 680px; }
form.inline { display: inline; }
label { display: grid; gap: 6px; font-weight: 500; font-size: 0.92rem; }
label.check { display: flex; align-items: center; gap: 8px; font-weight: 400; }
input, select, textarea {
  font: inherit; font-weight: 400; padding: 8px 12px; border-radius: 8px; border: 1px solid var(--border-strong);
  background: var(--surface); color: var(--text); width: 100%; box-shadow: var(--shadow);
}
input:focus, select:focus, textarea:focus { outline: 2px solid color-mix(in srgb, var(--accent) 35%, transparent);
  outline-offset: 0; border-color: var(--accent); }
input[type=checkbox] { width: auto; box-shadow: none; }
textarea { min-height: 420px; line-height: 1.5;
  font-family: ui-monospace, "SF Mono", Menlo, monospace; font-size: 0.84rem; }
button, .button {
  font: inherit; font-weight: 500; display: inline-flex; align-items: center; gap: 8px;
  padding: 8px 14px; border-radius: 8px; cursor: pointer; text-decoration: none;
  border: 1px solid var(--border-strong); background: var(--surface); color: var(--text); box-shadow: var(--shadow);
}
button:hover, .button:hover { background: var(--hover); text-decoration: none; }
button.primary, .button.primary { background: var(--accent); border-color: var(--accent); color: var(--accent-text); }
button.primary:hover, .button.primary:hover { background: color-mix(in srgb, var(--accent) 88%, black); }
button.danger { color: var(--error); }
button .icon, .button .icon { width: 16px; height: 16px; }
.actions { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; margin: 14px 0; }
.toolbar { display: flex; flex-wrap: wrap; gap: 10px; align-items: end; margin-bottom: 18px; }
.toolbar label { flex: 1 1 150px; max-width: 220px; }
.toolbar .spacer { flex: 1; }
.editor { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 440px); gap: 20px; align-items: start; }
.editor form.stack { max-width: none; }
.fields-panel { background: var(--surface); border: 1px solid var(--border); border-radius: 12px;
  box-shadow: var(--shadow); overflow: hidden; position: sticky; top: 16px; }
.fields-title { padding: 10px 14px; border-bottom: 1px solid var(--border); font-weight: 500; color: var(--text-2); }
.fields-panel pre { margin: 0; border-radius: 0; background: none; max-height: 70vh; overflow: auto; font-size: 0.78rem; }
dl.fields { display: grid; grid-template-columns: max-content 1fr; gap: 8px 20px; margin: 0; }
dl.fields dt { color: var(--muted); }
dl.fields dd { margin: 0; overflow-wrap: anywhere; }
details { margin: 10px 0; }
details > summary { cursor: pointer; color: var(--text-2); font-weight: 500; padding: 4px 0; }
details[open] > summary { margin-bottom: 10px; }
iframe.pdf { width: 100%; height: 80vh; border: 1px solid var(--border); border-radius: 12px; background: #fff; }

/* Login */
.login-wrap { min-height: 100vh; display: grid; place-items: center; padding: 24px; }
form.login { width: 100%; max-width: 360px; display: grid; gap: 16px; padding: 28px; }
form.login .brand { padding: 0 0 6px; }

/* Overview */
.stats { display: grid; grid-template-columns: repeat(auto-fit, minmax(200px, 1fr)); gap: 12px; margin-bottom: 24px; }
.stat { padding: 16px 18px; }
.stat .label { color: var(--text-2); font-size: 0.9rem; }
.stat .value { font-size: 1.9rem; font-weight: 600; letter-spacing: -0.02em; margin-top: 2px; }
.stat .value small { font-size: 0.95rem; font-weight: 500; color: var(--muted); margin-right: 4px; }
.stat .hint { color: var(--muted); font-size: 0.85rem; }
.charts { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 480px), 1fr)); gap: 16px; }
.chart-card { padding: 16px 18px 10px; }
.chart-head { display: flex; flex-wrap: wrap; align-items: baseline; gap: 6px 16px; margin-bottom: 6px; }
.chart-head strong { font-weight: 600; }
.legend { display: flex; flex-wrap: wrap; gap: 4px 14px; color: var(--text-2); font-size: 0.85rem; }
.legend span { display: inline-flex; align-items: center; gap: 6px; }
.legend i { width: 10px; height: 10px; border-radius: 3px; display: inline-block; }
svg.chart { width: 100%; height: auto; display: block; overflow: visible; }
svg.chart text { fill: var(--muted); font-size: 12px; font-family: inherit; }
svg.chart .gridline { stroke: var(--grid); stroke-width: 1; }
svg.chart .bar { transition: opacity 0.1s; }
svg.chart g.month:hover .bar { opacity: 0.8; }
svg.chart .hit { fill: transparent; }

@media (max-width: 1100px) {
  .editor { grid-template-columns: minmax(0, 1fr); }
  .fields-panel { position: static; }
}
@media (max-width: 760px) {
  .app { grid-template-columns: minmax(0, 1fr); grid-template-rows: auto 1fr; }
  .sidebar { position: static; height: auto; flex-direction: row; flex-wrap: wrap; align-items: center;
    gap: 4px 8px; padding: 10px 12px; border-right: none; border-bottom: 1px solid var(--border); }
  .brand { padding: 0 8px 0 0; }
  .sidebar nav { display: flex; flex-wrap: nowrap; overflow-x: auto; flex: 1 1 100%; order: 3; }
  .sidebar nav a { white-space: nowrap; }
  .sidebar .section { display: none; }
  .sidebar .foot { margin: 0 0 0 auto; padding: 0; border: none; }
  .sidebar .foot .who { display: none; }
  .topbar, main { padding-left: 16px; padding-right: 16px; }
  dl.fields { grid-template-columns: 1fr; }
}
"#;

fn head(title: &str) -> Html {
    html! {
        (DOCTYPE)
        meta charset="utf-8";
        meta name="viewport" content="width=device-width, initial-scale=1";
        title { (title) " · invoicy" }
        link rel="preload" href="/assets/jost.woff2" as="font" type="font/woff2" crossorigin;
        style { (Html::from_already_escaped(CSS.to_string())) }
    }
}

fn brand() -> Html {
    html! {
        div.brand { span.mark { (icon("invoices")) } "invoicy" }
    }
}

/// The navigation entry `active` belongs to: `(label, path)`.
fn section_of(active: &str) -> Option<(&'static str, &'static str)> {
    NAV.iter()
        .flat_map(|(_, items)| items.iter())
        .find(|(path, _, _)| *path == active)
        .map(|(path, label, _)| (*label, *path))
}

/// A dashboard page: the sidebar (with `active` highlighted), a breadcrumb
/// (Home / section / `title`), and `body`.
pub fn page(title: &str, active: &str, body: Html) -> Html {
    let section = section_of(active);
    html! {
        (head(title))
        div.app {
            aside.sidebar {
                a href="/" style="text-decoration: none" { (brand()) }
                nav {
                    @for (heading, items) in NAV {
                        @if !heading.is_empty() { div.section { (heading) } }
                        @for (path, label, name) in *items {
                            a href=(path) class=[(*path == active).then_some("active")] {
                                (icon(name)) (label)
                            }
                        }
                    }
                }
                div.foot {
                    (icon("user"))
                    span.who { "Signed in" }
                    form method="post" action="/logout" {
                        button.icon-button title="Log out" aria-label="Log out" { (icon("logout")) }
                    }
                }
            }
            div {
                div.topbar {
                    a href="/" aria-label="Home" { (icon("home")) }
                    @if let Some((label, path)) = section {
                        span.sep { "/" }
                        @if label == title {
                            span.here { (label) }
                        } @else {
                            a href=(path) { (label) }
                            span.sep { "/" }
                            span.here { (title) }
                        }
                    }
                }
                main { (body) }
            }
        }
    }
}

/// A page without navigation (login, errors).
pub fn bare(title: &str, body: Html) -> Html {
    html! {
        (head(title))
        div.login-wrap { div { (body) } }
    }
}

/// The login form's frame.
pub fn login_card(body: Html) -> Html {
    html! {
        (brand())
        (body)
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
            @if let Some(notice) = &self.notice { (callout("notice", html! { (notice) })) }
            @if let Some(error) = &self.error { (callout("error", html! { (error) })) }
        }
    }
}

/// A highlighted message: `kind` is `notice`, `warn` or `error`.
pub fn callout(kind: &str, body: Html) -> Html {
    let name = if kind == "notice" { "check" } else { "alert" };
    html! {
        div class={ "callout " (kind) } { (icon(name)) div { (body) } }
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
