//! Profile pages: list, create, edit, and the AFIP certificate tools.

use afip::{Environment, VoucherType};
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect};
use axum::routing::{get, post};
use axum::{Form, Router};
use invoicy::emisor::EmisorProfile;
use maud::{Html, html};
use schema::generic::Company;
use serde::Deserialize;

use super::icons::icon;
use super::layout::{self, Flash, with_error, with_notice};
use crate::activity::{self, Actor};
use crate::app::{AppError, AppState, PageResult};
use crate::auth::User;
use crate::profiles::{self, Certificate, Format, Profile};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/profiles", get(list))
        .route("/profiles/new", get(new_page))
        .route("/profiles/new/afip", post(create_afip))
        .route("/profiles/new/generic", post(create_generic))
        .route("/profiles/{slug}", get(show).post(update))
        .route("/profiles/{slug}/key", post(generate_key))
        .route("/profiles/{slug}/csr", get(download_csr))
        .route("/profiles/{slug}/certificate", post(save_certificate))
        .route("/profiles/{slug}/check", post(check_afip))
}

/// The profile named `slug`, or a 404.
pub fn find(state: &AppState, slug: &str) -> Result<Profile, AppError> {
    profiles::get(&state.db.conn(), slug)?.ok_or_else(|| AppError::not_found("Profile"))
}

async fn list(
    _: User,
    State(state): State<AppState>,
    Query(flash): Query<Flash>,
) -> PageResult<Html> {
    let data_dir = &state.config.data_dir;
    let profiles = profiles::list(&state.db.conn())?;
    Ok(layout::page(
        "Profiles",
        "/profiles",
        html! {
            h1 { "Profiles" }
            (flash.render())
            div.actions { a.button.primary href="/profiles/new" { (icon("plus")) "New profile" } }
            @if profiles.is_empty() {
                p.muted { "No profiles yet. Create one, or import a CLI home with "
                    code { "invoicy-server import" } "." }
            } @else {
                div.table-wrap { table {
                    thead { tr { th { "Profile" } th { "Format" } th { "Issuer" } th { "Details" } } }
                    tbody {
                        @for p in &profiles {
                            tr {
                                td { a href={ "/profiles/" (p.slug) } { (p.slug) } }
                                td { code { (p.format.as_str()) } }
                                td { (p.display_name(data_dir)) }
                                td { (details(&state, p)) }
                            }
                        }
                    }
                } }
            }
        },
    ))
}

fn details(state: &AppState, profile: &Profile) -> Html {
    let data_dir = &state.config.data_dir;
    match profile.format {
        Format::AfipC => match profile.emisor(data_dir) {
            Ok(emisor) => html! {
                "CUIT " (emisor.cuit) " · PV " (emisor.punto_venta) " · "
                (certificate_badge(&profiles::certificate(&profile.home(data_dir))))
            },
            Err(e) => html! { span.error { (e) } },
        },
        Format::Generic => match profile.company() {
            Ok(company) => html! { (company.city_state_zip) ", " (company.country) },
            Err(e) => html! { span.error { (e) } },
        },
    }
}

fn certificate_badge(certificate: &Certificate) -> Html {
    match certificate {
        Certificate::NoKey => html! { span.badge.warn { "no key" } },
        Certificate::Awaiting => html! { span.badge.warn { "awaiting certificate" } },
        Certificate::Mismatch => html! { span.badge.error { "certificate doesn't match key" } },
        Certificate::Ready(info) => {
            html! { span.badge.ok { "certificate until " (info.not_after) } }
        }
    }
}

async fn new_page(_: User, Query(flash): Query<Flash>) -> Html {
    layout::page(
        "New profile",
        "/profiles",
        html! {
            h1 { "New profile" }
            (flash.render())
            p.muted { "The name identifies the profile in the dashboard, the API and the data directory: lowercase letters, digits, - and _." }
            h2 { "AFIP Factura C" }
            form.stack method="post" action="/profiles/new/afip" {
                label { "Name" input name="slug" required placeholder="tomi"; }
                label { "Environment"
                    select name="environment" {
                        option value="homologacion" { "Homologación (testing)" }
                        option value="produccion" { "Producción (real invoices)" }
                    }
                }
                label { "CUIT" input name="cuit" required inputmode="numeric" placeholder="20111111112"; }
                label { "Punto de venta (Web Services)" input name="punto_venta" required inputmode="numeric"; }
                (emisor_fields(None))
                div { button.primary { "Create AFIP profile" } }
            }
            h2 { "Generic" }
            form.stack method="post" action="/profiles/new/generic" {
                label { "Name" input name="slug" required placeholder="acme"; }
                (company_fields(None))
                div { button.primary { "Create generic profile" } }
            }
        },
    )
}

/// The issuer fields printed on the invoice (editable after creation).
fn emisor_fields(emisor: Option<&EmisorProfile>) -> Html {
    let value = |f: fn(&EmisorProfile) -> &str| emisor.map(f).unwrap_or("");
    html! {
        label { "Razón social" input name="razon_social" required value=(value(|e| &e.razon_social)); }
        label { "Condición frente al IVA"
            input name="condicion_iva" required
                value=(emisor.map(|e| e.condicion_iva.as_str()).unwrap_or("Responsable Monotributo"));
        }
        label { "Domicilio comercial" input name="domicilio_comercial" value=(value(|e| &e.domicilio_comercial)); }
        label { "Ingresos brutos" input name="ingresos_brutos" value=(value(|e| &e.ingresos_brutos)); }
        label { "Inicio de actividades (DD/MM/YYYY)" input name="inicio_actividades" value=(value(|e| &e.inicio_actividades)); }
    }
}

fn company_fields(company: Option<&Company>) -> Html {
    let value = |f: fn(&Company) -> &str| company.map(f).unwrap_or("");
    html! {
        label { "Company name" input name="name" required value=(value(|c| &c.name)); }
        label { "Address" input name="address" value=(value(|c| &c.address)); }
        label { "Address (line 2)" input name="address2" value=(value(|c| &c.address2)); }
        label { "City, state, ZIP" input name="city_state_zip" value=(value(|c| &c.city_state_zip)); }
        label { "Country" input name="country" value=(value(|c| &c.country)); }
    }
}

#[derive(Deserialize)]
struct EmisorForm {
    razon_social: String,
    condicion_iva: String,
    #[serde(default)]
    domicilio_comercial: String,
    #[serde(default)]
    ingresos_brutos: String,
    #[serde(default)]
    inicio_actividades: String,
}

impl EmisorForm {
    fn apply(self, emisor: &mut EmisorProfile) {
        emisor.razon_social = self.razon_social.trim().to_string();
        emisor.condicion_iva = self.condicion_iva.trim().to_string();
        emisor.domicilio_comercial = self.domicilio_comercial.trim().to_string();
        emisor.ingresos_brutos = self.ingresos_brutos.trim().to_string();
        emisor.inicio_actividades = self.inicio_actividades.trim().to_string();
    }
}

#[derive(Deserialize)]
struct NewAfipForm {
    slug: String,
    environment: String,
    cuit: String,
    punto_venta: String,
    #[serde(flatten)]
    emisor: EmisorForm,
}

fn parse_number<T: std::str::FromStr>(field: &str, value: &str) -> Result<T, String> {
    value
        .trim()
        .replace('-', "")
        .parse()
        .map_err(|_| format!("{field} must be a number"))
}

async fn create_afip(
    _: User,
    State(state): State<AppState>,
    Form(form): Form<NewAfipForm>,
) -> PageResult {
    let back = "/profiles/new";
    let cuit: u64 = match parse_number("CUIT", &form.cuit) {
        Ok(cuit) => cuit,
        Err(e) => return Ok(Redirect::to(&with_error(back, &e)).into_response()),
    };
    let punto_venta: u32 = match parse_number("Punto de venta", &form.punto_venta) {
        Ok(pv) => pv,
        Err(e) => return Ok(Redirect::to(&with_error(back, &e)).into_response()),
    };
    let environment = match form.environment.as_str() {
        "produccion" => Environment::Produccion,
        _ => Environment::Homologacion,
    };
    let mut emisor = EmisorProfile {
        cuit,
        razon_social: String::new(),
        domicilio_comercial: String::new(),
        condicion_iva: String::new(),
        ingresos_brutos: String::new(),
        inicio_actividades: String::new(),
        punto_venta,
        environment,
        cert_path: Default::default(),
        key_path: Default::default(),
    };
    form.emisor.apply(&mut emisor);

    let slug = form.slug.trim();
    let conn = state.db.conn();
    match profiles::create_afip(&conn, &state.config.data_dir, slug, emisor) {
        Ok(_) => {
            activity::log(
                &conn,
                &Actor::Dashboard,
                "create profile",
                Some(slug),
                true,
                "afip_c",
            );
            let next = format!("/profiles/{slug}");
            Ok(Redirect::to(&with_notice(
                &next,
                "Profile created. Next: generate its key and CSR.",
            ))
            .into_response())
        }
        Err(e) => Ok(Redirect::to(&with_error(back, &e.to_string())).into_response()),
    }
}

#[derive(Deserialize)]
struct CompanyForm {
    name: String,
    #[serde(default)]
    address: String,
    #[serde(default)]
    address2: String,
    #[serde(default)]
    city_state_zip: String,
    #[serde(default)]
    country: String,
}

impl From<CompanyForm> for Company {
    fn from(form: CompanyForm) -> Self {
        Company {
            name: form.name.trim().to_string(),
            address: form.address.trim().to_string(),
            address2: form.address2.trim().to_string(),
            city_state_zip: form.city_state_zip.trim().to_string(),
            country: form.country.trim().to_string(),
        }
    }
}

#[derive(Deserialize)]
struct NewGenericForm {
    slug: String,
    #[serde(flatten)]
    company: CompanyForm,
}

async fn create_generic(
    _: User,
    State(state): State<AppState>,
    Form(form): Form<NewGenericForm>,
) -> PageResult {
    let slug = form.slug.trim().to_string();
    let conn = state.db.conn();
    match profiles::create_generic(&conn, &slug, &form.company.into()) {
        Ok(_) => {
            activity::log(
                &conn,
                &Actor::Dashboard,
                "create profile",
                Some(&slug),
                true,
                "generic",
            );
            let next = format!("/profiles/{slug}");
            Ok(Redirect::to(&with_notice(&next, "Profile created.")).into_response())
        }
        Err(e) => Ok(Redirect::to(&with_error("/profiles/new", &e.to_string())).into_response()),
    }
}

async fn show(
    _: User,
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(flash): Query<Flash>,
) -> PageResult<Html> {
    let profile = find(&state, &slug)?;
    let data_dir = &state.config.data_dir;
    let body = match profile.format {
        Format::AfipC => {
            let emisor = profile.emisor(data_dir)?;
            afip_profile(
                &profile,
                &emisor,
                &profiles::certificate(&profile.home(data_dir)),
            )
        }
        Format::Generic => html! {
            h2 { "Company" }
            form.stack method="post" action={ "/profiles/" (slug) } {
                (company_fields(Some(&profile.company()?)))
                div { button.primary { "Save" } }
            }
        },
    };
    Ok(layout::page(
        &slug,
        "/profiles",
        html! {
            h1 { (slug) " " span.sub { "· " (profile.format.as_str()) } }
            (flash.render())
            div.actions { a.button href={ "/invoices?profile=" (slug) } { (icon("invoices")) "Invoices" } }
            (body)
        },
    ))
}

fn afip_profile(profile: &Profile, emisor: &EmisorProfile, certificate: &Certificate) -> Html {
    let slug = &profile.slug;
    html! {
        dl.fields {
            dt { "CUIT" } dd { (emisor.cuit) }
            dt { "Punto de venta" } dd { (emisor.punto_venta) }
            dt { "Environment" } dd {
                @match emisor.environment {
                    Environment::Produccion => span.badge.error { "producción: real invoices" },
                    Environment::Homologacion => span.badge.warn { "homologación: testing" },
                }
            }
            dt { "Certificate" } dd { (certificate_badge(certificate)) }
        }
        div.actions {
            form.inline method="post" action={ "/profiles/" (slug) "/check" } {
                button { (icon("activity")) "Check AFIP connection" }
            }
        }

        h2 { "Certificate" }
        @match certificate {
            Certificate::NoKey => {
                p { "Generate a private key and a certificate request (CSR). The key stays on the server; you upload the CSR to ARCA, as in "
                    a href="https://github.com/tmigone/invoicy/blob/main/docs/afip-setup.md" { "the AFIP setup guide" } " (step 4)." }
                (key_form(slug, false))
            }
            Certificate::Awaiting => {
                p { "Upload this CSR in the ARCA portal, authorize the certificate for "
                    code { "wsfe" } ", then paste the certificate ARCA issues below." }
                (csr_block(slug))
                (certificate_form(slug))
                details { summary { "Generate a new key instead" } (key_form(slug, true)) }
            }
            Certificate::Mismatch => {
                (layout::callout("error", html! { "The certificate doesn't belong to this profile's private key. Paste the certificate ARCA issued for the current CSR." }))
                (csr_block(slug))
                (certificate_form(slug))
                details { summary { "Generate a new key instead" } (key_form(slug, true)) }
            }
            Certificate::Ready(info) => {
                dl.fields {
                    dt { "Alias" } dd { (info.alias) }
                    dt { "Valid until" } dd { (info.not_after) }
                }
                details { summary { "Replace the certificate" } (certificate_form(slug)) }
                details { summary { "Generate a new key (renewal)" } (key_form(slug, true)) }
            }
        }

        h2 { "Issuer details" }
        p.muted { "Printed on every invoice. The CUIT, punto de venta and environment are fixed: create another profile to change them." }
        form.stack method="post" action={ "/profiles/" (slug) } {
            (emisor_fields(Some(emisor)))
            div { button.primary { "Save" } }
        }
    }
}

fn key_form(slug: &str, replacing: bool) -> Html {
    html! {
        form.stack method="post" action={ "/profiles/" (slug) "/key" } {
            label { "Alias (the certificate's name in the ARCA portal)"
                input name="alias" value="invoicy-server" required;
            }
            @if replacing {
                label.check {
                    input type="checkbox" name="replace" value="yes" required;
                    "Replace the current key: its certificate stops working here"
                }
            }
            div { button { "Generate key and CSR" } }
        }
    }
}

fn csr_block(slug: &str) -> Html {
    html! {
        div.actions { a.button href={ "/profiles/" (slug) "/csr" } { (icon("download")) "Download CSR" } }
    }
}

fn certificate_form(slug: &str) -> Html {
    html! {
        form.stack method="post" action={ "/profiles/" (slug) "/certificate" } {
            label { "Certificate (PEM)"
                textarea name="pem" rows="10" required placeholder="-----BEGIN CERTIFICATE-----" style="min-height: 180px" {}
            }
            div { button.primary { "Save certificate" } }
        }
    }
}

async fn update(
    _: User,
    State(state): State<AppState>,
    Path(slug): Path<String>,
    body: Bytes,
) -> PageResult {
    // The fields depend on the profile's format, so parse the form once it's known.
    let profile = find(&state, &slug)?;
    let back = format!("/profiles/{slug}");
    let parse_error = |e: serde_urlencoded::de::Error| AppError::bad_request(e.to_string());
    match profile.format {
        Format::AfipC => {
            let form: EmisorForm = serde_urlencoded::from_bytes(&body).map_err(parse_error)?;
            let home = profile.home(&state.config.data_dir);
            let mut emisor = profile.emisor(&state.config.data_dir)?;
            form.apply(&mut emisor);
            emisor.save(&home).map_err(|e| anyhow::anyhow!("{e}"))?;
        }
        Format::Generic => {
            let form: CompanyForm = serde_urlencoded::from_bytes(&body).map_err(parse_error)?;
            profiles::set_company(&state.db.conn(), &profile, &form.into())?;
        }
    }
    activity::log(
        &state.db.conn(),
        &Actor::Dashboard,
        "edit profile",
        Some(&slug),
        true,
        "",
    );
    Ok(Redirect::to(&with_notice(&back, "Saved.")).into_response())
}

#[derive(Deserialize)]
struct KeyForm {
    alias: String,
    replace: Option<String>,
}

async fn generate_key(
    _: User,
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Form(form): Form<KeyForm>,
) -> PageResult {
    let profile = find(&state, &slug)?;
    let back = format!("/profiles/{slug}");
    let home = profile.home(&state.config.data_dir);
    let key_path = profiles::key_path(&home);
    if key_path.exists() && form.replace.as_deref() != Some("yes") {
        return Ok(Redirect::to(&with_error(
            &back,
            "A key already exists: confirm replacing it.",
        ))
        .into_response());
    }
    let emisor = profile.emisor(&state.config.data_dir)?;
    let alias = form.alias.trim().to_string();
    let out = tokio::task::spawn_blocking(move || {
        afip::cert::generate_key_and_csr(emisor.cuit, &emisor.razon_social, &alias)
    })
    .await??;

    profiles::write_private_key(&key_path, &out.private_key_pem)?;
    std::fs::write(profiles::csr_path(&home), &out.csr_pem)?;
    // The old certificate belongs to the old key.
    let _ = std::fs::remove_file(profiles::cert_path(&home));
    let _ = std::fs::remove_dir_all(home.join("cache"));
    activity::log(
        &state.db.conn(),
        &Actor::Dashboard,
        "generate key",
        Some(&slug),
        true,
        &form.alias,
    );
    Ok(Redirect::to(&with_notice(
        &back,
        "Key and CSR generated. Upload the CSR to ARCA.",
    ))
    .into_response())
}

async fn download_csr(
    _: User,
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> PageResult {
    let profile = find(&state, &slug)?;
    let csr = std::fs::read(profiles::csr_path(&profile.home(&state.config.data_dir)))
        .map_err(|_| AppError::not_found("CSR"))?;
    let disposition = format!("attachment; filename=\"{slug}.csr\"");
    Ok((
        [
            (
                axum::http::header::CONTENT_TYPE,
                "application/pkcs10".to_string(),
            ),
            (axum::http::header::CONTENT_DISPOSITION, disposition),
        ],
        csr,
    )
        .into_response())
}

#[derive(Deserialize)]
struct CertificateForm {
    pem: String,
}

async fn save_certificate(
    _: User,
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Form(form): Form<CertificateForm>,
) -> PageResult {
    let profile = find(&state, &slug)?;
    let back = format!("/profiles/{slug}");
    let home = profile.home(&state.config.data_dir);
    let pem = format!("{}\n", form.pem.trim());
    let key = std::fs::read(profiles::key_path(&home))
        .map_err(|_| AppError::bad_request("Generate a key first."))?;
    let result = afip::cert::certificate_info(pem.as_bytes())
        .and_then(|_| afip::cert::certificate_matches_key(pem.as_bytes(), &key));
    let error = match result {
        Ok(true) => None,
        Ok(false) => {
            Some("That certificate was issued for a different key (another CSR).".to_string())
        }
        Err(e) => Some(e.to_string()),
    };
    let conn = state.db.conn();
    if let Some(error) = error {
        activity::log(
            &conn,
            &Actor::Dashboard,
            "save certificate",
            Some(&slug),
            false,
            &error,
        );
        return Ok(Redirect::to(&with_error(&back, &error)).into_response());
    }
    std::fs::write(profiles::cert_path(&home), pem)?;
    // A login ticket from an earlier certificate is of no use any more.
    let _ = std::fs::remove_dir_all(home.join("cache"));
    activity::log(
        &conn,
        &Actor::Dashboard,
        "save certificate",
        Some(&slug),
        true,
        "",
    );
    Ok(Redirect::to(&with_notice(
        &back,
        "Certificate saved. Check the AFIP connection to confirm it's authorized for wsfe.",
    ))
    .into_response())
}

async fn check_afip(
    _: User,
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> PageResult {
    let profile = find(&state, &slug)?;
    let back = format!("/profiles/{slug}");
    let home = profile.home(&state.config.data_dir);
    let emisor = profile.emisor(&state.config.data_dir)?;

    let lock = state.afip_locks.get(&slug);
    let _guard = lock.lock().await;
    let result = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let client = emisor.client(&home).map_err(|e| e.to_string())?;
        let (app, db, auth) = client.status().map_err(|e| e.to_string())?;
        let last = client
            .last_voucher(VoucherType::FacturaC)
            .map_err(|e| format!("WSFE is up ({app}/{db}/{auth}), but: {e}"))?;
        Ok(format!(
            "AFIP OK (servers {app}/{db}/{auth}). Last Factura C: {last}, next: {}.",
            last + 1
        ))
    })
    .await?;

    let conn = state.db.conn();
    Ok(match result {
        Ok(message) => {
            activity::log(
                &conn,
                &Actor::Dashboard,
                "check AFIP",
                Some(&slug),
                true,
                &message,
            );
            Redirect::to(&with_notice(&back, &message))
        }
        Err(error) => {
            activity::log(
                &conn,
                &Actor::Dashboard,
                "check AFIP",
                Some(&slug),
                false,
                &error,
            );
            Redirect::to(&with_error(&back, &error))
        }
    }
    .into_response())
}
