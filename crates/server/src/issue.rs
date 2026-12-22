//! Issuing an invoice from a draft: the server's `invoicy generate`.
//!
//! Each profile issues one invoice at a time (the profile's AFIP lock). An
//! invoice is saved as `pending` before AFIP is asked for its CAE, then
//! `issued` with its record as soon as AFIP answers, and only then rendered,
//! so neither a crash nor a failed render loses an issued CAE.

use std::path::Path;

use invoicy::afip_invoice;
use invoicy::invoice;
use rusqlite::params;
use schema::InvoiceConfig;

use crate::activity::{self, Actor};
use crate::app::AppState;
use crate::db::{self, Db};
use crate::drafts;
use crate::invoices::{self, Facts};
use crate::profiles::{self, Certificate, Profile};

/// What to issue.
pub struct Request {
    pub profile: Profile,
    /// The stored draft it comes from, if any (recorded with the invoice).
    pub draft: Option<String>,
    /// The draft's TOML.
    pub toml: String,
    /// `KEY=VALUE` overrides, as in `invoicy generate --set`.
    pub set: Vec<String>,
    /// The client's key for this request: a request with a key that was
    /// already used issues nothing ([`Error::Replayed`]).
    pub idempotency_key: Option<String>,
}

#[derive(Debug)]
pub enum Error {
    /// The draft (with its overrides) isn't a valid invoice. Nothing was issued.
    Invalid(String),
    /// The invoice's number is already taken in the profile. Nothing was issued.
    Duplicate(String),
    /// AFIP refused the invoice (or couldn't be reached); it is recorded as
    /// failed. Nothing was issued.
    Rejected {
        invoice_id: i64,
        message: String,
    },
    /// The request's idempotency key was already used, for this invoice.
    /// Nothing new was issued.
    Replayed {
        invoice_id: i64,
    },
    Internal(anyhow::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Invalid(message) | Error::Duplicate(message) => f.write_str(message),
            Error::Rejected { message, .. } => write!(f, "AFIP rejected the invoice: {message}"),
            Error::Replayed { invoice_id } => {
                write!(
                    f,
                    "already requested with this idempotency key: invoice {invoice_id}"
                )
            }
            Error::Internal(error) => write!(f, "{error:#}"),
        }
    }
}

impl<E: Into<anyhow::Error>> From<E> for Error {
    fn from(error: E) -> Self {
        Error::Internal(error.into())
    }
}

/// A dry run's result.
#[derive(Debug)]
pub struct Checked {
    /// What would be issued, line by line.
    pub summary: Vec<String>,
    /// The PDF the invoice would have (afip_c: without number or CAE).
    pub pdf: Vec<u8>,
}

/// An issued invoice.
#[derive(Debug)]
pub struct Issued {
    pub invoice_id: i64,
    pub facts: Facts,
    /// Something that went wrong after AFIP issued it (e.g. rendering).
    pub warning: Option<String>,
}

/// An [`Error::Invalid`] from any error (TOML errors end in a newline).
fn invalid(error: impl std::fmt::Display) -> Error {
    Error::Invalid(error.to_string().trim().to_string())
}

/// Build the invoice the request describes.
fn build(request: &Request) -> Result<InvoiceConfig, Error> {
    let value = drafts::prepare(&request.profile, &request.toml).map_err(invalid)?;
    invoice::build(value, &request.set).map_err(invalid)
}

fn duplicate_check(db: &Db, profile: &Profile, config: &InvoiceConfig) -> Result<(), Error> {
    // afip_c numbers come from AFIP, which never repeats one.
    if let InvoiceConfig::Generic(_) = config {
        let number = config.invoice_number();
        if invoices::number_taken(&db.conn(), profile.id, &number)? {
            return Err(Error::Duplicate(format!(
                "{} already has invoice {number}",
                profile.slug
            )));
        }
    }
    Ok(())
}

/// Check the invoice without issuing it, like `invoicy generate --dry-run`.
pub async fn dry_run(state: &AppState, actor: &Actor, request: Request) -> Result<Checked, Error> {
    let slug = request.profile.slug.clone();
    let result = async {
        let mut config = build(&request)?;
        duplicate_check(&state.db, &request.profile, &config)?;
        let home = request.profile.home(&state.config.data_dir);
        let lock = state.afip_locks.get(&slug);
        let _guard = lock.lock().await;
        tokio::task::spawn_blocking(move || {
            let mut summary = invoice::check(&mut config, &home).map_err(invalid)?;
            if let InvoiceConfig::Generic(_) = &config {
                let facts = Facts::from_record(
                    &invoice::record(&config).map_err(|e| anyhow::anyhow!("{e}"))?,
                )?;
                summary.push(format!("Number:      {}", facts.number));
                summary.push(format!("Client:      {}", facts.client));
                summary.push(format!(
                    "Total:       {}",
                    invoices::money(facts.total, &facts.currency)
                ));
            }
            let pdf = renderer::render(&config, None)
                .map_err(|e| Error::Invalid(format!("rendering: {e}")))?;
            Ok::<_, Error>(Checked { summary, pdf })
        })
        .await?
    }
    .await;
    let (ok, detail) = match &result {
        Ok(checked) => {
            let lines: Vec<String> = checked
                .summary
                .iter()
                .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
                .collect();
            (true, lines.join("; "))
        }
        Err(e) => (false, e.to_string()),
    };
    activity::log(&state.db.conn(), actor, "dry run", Some(&slug), ok, &detail);
    result
}

/// Issue the invoice. For `afip_c`, this asks AFIP for a CAE: a real
/// comprobante in producción.
pub async fn issue(state: &AppState, actor: &Actor, request: Request) -> Result<Issued, Error> {
    let slug = request.profile.slug.clone();
    let result = async {
        let config = build(&request)?;
        let lock = state.afip_locks.get(&slug);
        let _guard = lock.lock().await;
        // Under the lock: no other request can take this key or number meanwhile.
        if let Some(key) = &request.idempotency_key
            && let Some(invoice_id) = invoices::by_idempotency_key(&state.db.conn(), key)?
        {
            return Err(Error::Replayed { invoice_id });
        }
        duplicate_check(&state.db, &request.profile, &config)?;
        let db = state.db.clone();
        let data_dir = state.config.data_dir.clone();
        let actor = actor.clone();
        tokio::task::spawn_blocking(move || {
            issue_blocking(&db, &data_dir, &actor, &request, config)
        })
        .await?
    }
    .await;
    let conn = state.db.conn();
    match &result {
        Ok(issued) => {
            let detail = format!(
                "{} · {} · {}",
                issued.facts.number,
                issued.facts.client,
                invoices::money(issued.facts.total, &issued.facts.currency)
            );
            activity::log(&conn, actor, "issue", Some(&slug), true, &detail);
            if let Some(warning) = &issued.warning {
                activity::log(&conn, actor, "render", Some(&slug), false, warning);
            }
        }
        Err(Error::Replayed { invoice_id }) => {
            let detail = format!("idempotency key already used: invoice {invoice_id}");
            activity::log(&conn, actor, "replay", Some(&slug), true, &detail);
        }
        Err(e) => activity::log(&conn, actor, "issue", Some(&slug), false, &e.to_string()),
    }
    result
}

/// The blocking part of [`issue`]. The AFIP client (a blocking HTTP client)
/// must be created and dropped outside the async runtime, so all of it runs
/// here.
fn issue_blocking(
    db: &Db,
    data_dir: &Path,
    actor: &Actor,
    request: &Request,
    mut config: InvoiceConfig,
) -> Result<Issued, Error> {
    let profile = &request.profile;
    // Everything that can fail locally, before AFIP is involved.
    let afip_request = match &mut config {
        InvoiceConfig::AfipC(inv) => {
            let home = profile.home(data_dir);
            if !matches!(profiles::certificate(&home), Certificate::Ready(_)) {
                return Err(Error::Invalid(format!(
                    "{}'s AFIP certificate isn't set up (see its profile page)",
                    profile.slug
                )));
            }
            let emisor = profile.emisor(data_dir).map_err(invalid)?;
            let request = afip_invoice::Request::new(&emisor, &home, inv).map_err(invalid)?;
            Some(request)
        }
        InvoiceConfig::Generic(_) => None,
    };

    let invoice_id = {
        let conn = db.conn();
        let now = db::now();
        conn.execute(
            "INSERT INTO invoices (profile_id, status, draft, source, idempotency_key,
                 created_at, updated_at)
             VALUES (?1, 'pending', ?2, ?3, ?4, ?5, ?5)",
            params![
                profile.id,
                request.draft,
                actor.label(),
                request.idempotency_key,
                now
            ],
        )?;
        conn.last_insert_rowid()
    };

    if let (Some(afip_request), InvoiceConfig::AfipC(inv)) = (afip_request, &mut config)
        && let Err(e) = afip_request.send(inv)
    {
        let message = e.to_string();
        db.conn().execute(
            "UPDATE invoices SET status = 'failed', error = ?1, updated_at = ?2 WHERE id = ?3",
            params![message, db::now(), invoice_id],
        )?;
        return Err(Error::Rejected {
            invoice_id,
            message,
        });
    }

    // Issued: record it before anything else can fail.
    let record = invoice::record(&config).map_err(|e| anyhow::anyhow!("{e}"))?;
    let facts = Facts::from_record(&record)?;
    db.conn().execute(
        "UPDATE invoices SET status = 'issued', number = ?1, issue_date = ?2, client = ?3,
             total = ?4, currency = ?5, cae = ?6, record = ?7, updated_at = ?8, issued_on = ?9
         WHERE id = ?10",
        params![
            facts.number,
            facts.issue_date,
            facts.client,
            facts.total,
            facts.currency,
            facts.cae,
            record,
            db::now(),
            facts.issued_on_or(&db::now()),
            invoice_id
        ],
    )?;

    let mut warning = None;
    if let InvoiceConfig::AfipC(inv) = &config
        && inv.qr.is_empty()
    {
        warning = Some("couldn't build the QR code from AFIP's answer".to_string());
    }
    match renderer::render(&config, None) {
        Ok(pdf) => {
            db.conn().execute(
                "UPDATE invoices SET pdf = ?1, updated_at = ?2 WHERE id = ?3",
                params![pdf, db::now(), invoice_id],
            )?;
        }
        Err(e) => warning = Some(format!("issued, but the PDF failed to render: {e}")),
    }
    Ok(Issued {
        invoice_id,
        facts,
        warning,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::AppState;
    use crate::config::Config;
    use schema::generic::Company;

    fn state() -> AppState {
        let data_dir = std::env::temp_dir().join(format!("invoicy-issue-{}", std::process::id()));
        let config = Config {
            user: "u".into(),
            password: "p".into(),
            data_dir,
            listen: "127.0.0.1:0".parse().unwrap(),
            secure_cookie: false,
        };
        AppState::new(Db::memory(), config)
    }

    fn generic_profile(state: &AppState) -> Profile {
        let company = Company {
            name: "Acme".into(),
            address: "1 Main St".into(),
            address2: String::new(),
            city_state_zip: "NY".into(),
            country: "US".into(),
        };
        profiles::create_generic(&state.db.conn(), "acme", &company).unwrap()
    }

    fn request(profile: &Profile, set: &[&str]) -> Request {
        Request {
            profile: profile.clone(),
            draft: Some("monthly".into()),
            toml: drafts::template(profiles::Format::Generic).into(),
            set: set.iter().map(|s| s.to_string()).collect(),
            idempotency_key: None,
        }
    }

    #[tokio::test]
    async fn generic_invoices_issue_once_per_number() {
        let state = state();
        let profile = generic_profile(&state);

        let checked = dry_run(
            &state,
            &Actor::Dashboard,
            request(&profile, &["invoice.number=7"]),
        )
        .await
        .unwrap();
        assert!(checked.pdf.starts_with(b"%PDF-"));
        assert!(checked.summary.iter().any(|l| l.contains("7")));
        assert!(
            invoices::list(&state.db.conn(), &Default::default())
                .unwrap()
                .is_empty()
        );

        let issued = issue(
            &state,
            &Actor::Dashboard,
            request(&profile, &["invoice.number=7"]),
        )
        .await
        .unwrap();
        assert_eq!(issued.facts.number, "7");
        assert!(issued.warning.is_none());
        let invoice = invoices::get(&state.db.conn(), issued.invoice_id)
            .unwrap()
            .unwrap();
        assert_eq!(invoice.status, invoices::Status::Issued);
        assert_eq!(invoice.draft.as_deref(), Some("monthly"));
        assert!(invoice.has_pdf);
        let record = invoices::record(&state.db.conn(), issued.invoice_id)
            .unwrap()
            .unwrap();
        assert!(record.contains("[company]") && record.contains("Acme"));

        let again = issue(
            &state,
            &Actor::Dashboard,
            request(&profile, &["invoice.number=7"]),
        )
        .await;
        assert!(matches!(again, Err(Error::Duplicate(_))), "{again:?}");
        let dry = dry_run(
            &state,
            &Actor::Dashboard,
            request(&profile, &["invoice.number=7"]),
        )
        .await;
        assert!(matches!(dry, Err(Error::Duplicate(_))));
    }

    #[tokio::test]
    async fn an_idempotency_key_issues_once() {
        let state = state();
        let profile = generic_profile(&state);
        let keyed = |number: &str| Request {
            idempotency_key: Some("key-1".into()),
            ..request(&profile, &[&format!("invoice.number={number}")])
        };
        let first = issue(&state, &Actor::Dashboard, keyed("1")).await.unwrap();
        // A retry, even with a different number, returns the first invoice.
        match issue(&state, &Actor::Dashboard, keyed("2")).await {
            Err(Error::Replayed { invoice_id }) => assert_eq!(invoice_id, first.invoice_id),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            invoices::list(&state.db.conn(), &Default::default())
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn invalid_drafts_issue_nothing() {
        let state = state();
        let profile = generic_profile(&state);
        let result = issue(
            &state,
            &Actor::Dashboard,
            request(&profile, &["items[0].rate=abc"]),
        )
        .await;
        assert!(matches!(result, Err(Error::Invalid(_))), "{result:?}");
        assert!(
            invoices::list(&state.db.conn(), &Default::default())
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn afip_profiles_without_a_certificate_issue_nothing() {
        let state = state();
        let mut emisor = profiles::tests::emisor();
        emisor.cuit = 20111111112;
        let profile =
            profiles::create_afip(&state.db.conn(), &state.config.data_dir, "afip", emisor)
                .unwrap();
        let request = Request {
            profile,
            draft: None,
            toml: drafts::template(profiles::Format::AfipC).into(),
            set: vec![],
            idempotency_key: None,
        };
        // The AFIP client can't be built without the certificate: nothing is
        // recorded, nothing reaches AFIP.
        let result = issue(&state, &Actor::Dashboard, request).await;
        assert!(matches!(result, Err(Error::Invalid(_))), "{result:?}");
        assert!(
            invoices::list(&state.db.conn(), &Default::default())
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(&state.config.data_dir).unwrap();
    }
}
