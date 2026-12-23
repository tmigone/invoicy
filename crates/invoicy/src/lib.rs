//! invoicy as a library: building, checking and issuing invoices, without the
//! command line or the output directory around them. The `invoicy` CLI and
//! `invoicy-server` both use it.

pub mod afip_invoice;
pub mod emisor;
pub mod invoice;
pub mod overrides;
pub mod schema_doc;
