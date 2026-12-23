//! The steps of `invoicy generate` that don't touch the output directory, so
//! the CLI and the server build and check invoices the same way.

use std::path::Path;

use afip::Environment;
use schema::InvoiceConfig;
use toml::Value;

use crate::afip_invoice;
use crate::emisor::EmisorProfile;
use crate::overrides;

type BoxError = Box<dyn std::error::Error>;

/// Apply the `KEY=VALUE` overrides (as in `--set`) to a draft and parse it
/// into an invoice. `value` must no longer hold the draft's `home` and
/// `output` keys: they say where the invoice goes, not what it contains.
pub fn build(mut value: Value, override_args: &[String]) -> Result<InvoiceConfig, BoxError> {
    // Extract format for schema-aware overrides
    let format = value
        .get("format")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    for override_str in override_args {
        overrides::apply(&mut value, override_str, format.as_deref())?;
    }

    parse(value)
}

/// Parse a draft into the invoice its `format` names. Errors name the full
/// path of the field (`invoice.number`, `items[0].rate`), which parsing
/// `InvoiceConfig` directly can't: serde loses the path inside its tagged
/// enum.
fn parse(mut value: Value) -> Result<InvoiceConfig, BoxError> {
    let format = value.as_table_mut().and_then(|root| root.remove("format"));
    match format.as_ref().map(|f| f.as_str()) {
        Some(Some("generic")) => Ok(InvoiceConfig::Generic(typed(value)?)),
        Some(Some("afip_c")) => Ok(InvoiceConfig::AfipC(typed(value)?)),
        Some(Some(other)) => {
            Err(format!("unknown format `{other}`, expected `generic` or `afip_c`").into())
        }
        Some(None) => Err("`format` must be a string".into()),
        None => Err("missing field `format`".into()),
    }
}

fn typed<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, BoxError> {
    serde_path_to_error::deserialize(value).map_err(|e| {
        let path = e.path().to_string();
        let message = e.inner().to_string();
        // The first line: toml adds its own, partial location after it.
        let message = message.lines().next().unwrap_or_default().trim();
        if path == "." {
            return message.to_string().into();
        }
        // serde names a missing field without its parents.
        match message
            .strip_prefix("missing field `")
            .and_then(|rest| rest.strip_suffix('`'))
        {
            Some(field) => format!("missing field `{path}.{field}`").into(),
            None => format!("{path}: {message}").into(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(src: &str) -> Value {
        toml::from_str(src).unwrap()
    }

    const GENERIC: &str = r#"
        format = "generic"
        [company]
        name = "A"
        address = ""
        address2 = ""
        city_state_zip = ""
        country = ""
        [client]
        name = "B"
        address = ""
        address2 = ""
        city_state_zip = ""
        country = ""
        [invoice]
        date = "Dec 1 2026"
        due_date = "Dec 15 2026"
        currency = "USD"
        [[items]]
        description = "x"
        rate = 1.0
    "#;

    #[test]
    fn errors_name_the_full_path() {
        let err = build(draft(GENERIC), &[]).unwrap_err().to_string();
        assert_eq!(err, "missing field `invoice.number`");

        let set = [
            "invoice.number=1".to_string(),
            "items[0].rate=abc".to_string(),
        ];
        let err = build(draft(GENERIC), &set).unwrap_err().to_string();
        assert!(err.starts_with("items[0].rate: invalid type"), "{err}");

        let ok = build(draft(GENERIC), &set[..1]).unwrap();
        assert_eq!(ok.invoice_number(), "1");
    }

    #[test]
    fn the_format_picks_the_invoice() {
        let err = build(draft("format = \"nope\""), &[])
            .unwrap_err()
            .to_string();
        assert!(err.contains("unknown format `nope`"), "{err}");
        let err = build(draft("x = 1"), &[]).unwrap_err().to_string();
        assert_eq!(err, "missing field `format`");

        // afip_c rejects unknown keys, now with their path.
        let afip = r#"
            format = "afip_c"
            [receptor]
            condicion_venta = "Contado"
            typo = 1
        "#;
        let err = build(draft(afip), &[]).unwrap_err().to_string();
        assert!(
            err.starts_with("receptor.typo") || err.contains("`typo`"),
            "{err}"
        );
    }
}

/// Every check issuing would run, without issuing: for `afip_c`, load the
/// issuer profile from `home`, fill in and validate the invoice, log in to
/// AFIP and read the next voucher number (all read-only). Returns the lines
/// that describe what would be issued (none for `generic`).
pub fn check(config: &mut InvoiceConfig, home: &Path) -> Result<Vec<String>, BoxError> {
    let mut summary = Vec::new();
    if let InvoiceConfig::AfipC(inv) = config {
        let profile = EmisorProfile::load(home)?;
        afip_invoice::check(&profile, home, inv)?;
        let environment = match profile.environment {
            Environment::Homologacion => "homologación (testing)",
            Environment::Produccion => "PRODUCCIÓN (would be a real invoice)",
        };
        summary.push(format!(
            "Issuer:      {} (CUIT {}), {environment}",
            profile.razon_social, profile.cuit
        ));
        summary.push(format!(
            "Number:      {}-{} (next free one; AFIP assigns it when issuing)",
            inv.comprobante.punto_de_venta, inv.comprobante.numero
        ));
        summary.push(format!(
            "Dates:       issued {}, payment due {}",
            inv.comprobante.fecha_emision, inv.comprobante.fecha_vencimiento
        ));
        summary.push(format!("Total:       ${:.2}", inv.totales.total));
    }
    Ok(summary)
}

/// The invoice's record: every field, including the ones filled in
/// automatically.
pub fn record(config: &InvoiceConfig) -> Result<String, BoxError> {
    Ok(toml::to_string_pretty(config)?)
}

/// `invoice-<number>`: the file name, without extension, of the invoice's
/// record and PDF.
pub fn file_stem(config: &InvoiceConfig) -> String {
    format!("invoice-{}", config.invoice_number())
}
