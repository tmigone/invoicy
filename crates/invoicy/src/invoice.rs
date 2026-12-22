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

    Ok(value.try_into()?)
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
