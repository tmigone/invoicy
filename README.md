# invoicy

A CLI tool for generating PDF invoices from TOML configuration files using Typst templates, and for issuing Argentine electronic invoices (Factura C) directly against ARCA/AFIP's web services.

## Features

- Generate PDF invoices from simple TOML configs
- Multiple invoice formats:
  - `generic` - Simple international invoice
  - `afip_c` - Argentina Factura C (Monotributo), authorized against ARCA/AFIP
- Argentine electronic invoicing without third-party services: talks to AFIP's WSAA/WSFE web services directly to get the CAE, and prints the QR code ARCA requires
- Each invoice is written as a PDF plus a TOML record with every field, including the ones filled in automatically
- Override config values via CLI (`--set key=value`)
- Customizable templates via Typst
- Single binary: templates, assets and a Helvetica-compatible fallback font are built in (see [Fonts](#fonts))
- Optional server, [`invoicy-server`](docs/server.md): keeps profiles, drafts and issued invoices in one place, with a web dashboard and an HTTP API for AI agents

## Installation

```bash
curl -fsSL https://raw.githubusercontent.com/tmigone/invoicy/main/install.sh | sh
```

Or download binaries directly from [GitHub Releases](https://github.com/tmigone/invoicy/releases).

### Build from source

Requires Rust 1.85+ (edition 2024) and a C compiler: the first build compiles OpenSSL from source (used to sign AFIP login tickets), which takes a while.

```bash
cargo build --release
# binary at target/release/invoicy
```

## Usage

```bash
# Generate invoice using built-in template
# (writes output/<home>/invoice-<number>.pdf and .toml; see below)
invoicy generate -c invoice.toml

# Write into another directory
invoicy generate -c invoice.toml -o invoices/2026-09

# Check an invoice without issuing or writing anything
invoicy generate -c invoice.toml --dry-run

# Use a custom template
invoicy generate -c invoice.toml -t my-template.typ

# Override config values (useful for automation)
invoicy generate -c base.toml --set comprobante.periodo_desde=01/10/2026

# List available formats
invoicy schema list

# Show schema for a format (useful for discovering --set keys)
invoicy schema generic
invoicy schema afip_c
```

`examples/` has ready-to-edit invoices: `generic.toml`, and for `afip_c` `consumidor_final.toml` and `responsable_inscripto.toml`.

## Configuration

Create a TOML file with your invoice data. The `format` field determines which template to use.

`generate` writes two files into the output directory: the PDF, and a TOML with every field of the invoice, including the ones filled in automatically. That TOML is the invoice's record; `invoicy schema <format>` lists all fields and tags the automatic ones with where they come from.

The output directory defaults to `output/<name of the home directory>` under the current directory, so each issuer's invoices land in their own folder: with the default home `~/invoicy` that's `output/invoicy`, with `--home ~/invoicy/ana` it's `output/ana`. `--output <dir>` overrides it.

A draft can also say which home and output directory it uses, so you don't have to pass them every time:

```toml
format = "afip_c"
home = "~/invoicy/ana"   # the issuer (see docs/afip-setup.md)
output = "facturas/ana"  # where the PDF and TOML go
```

Relative paths are relative to the draft's own folder, and `~` is your home folder. These two keys aren't part of the invoice: they don't appear in `invoicy schema` or in the output TOML. If you also pass `--home` or `--output` and it points somewhere else, `generate` stops with an error instead of guessing which one you meant. Otherwise the draft's values win over `$AFIP_HOME` and the defaults.

`--dry-run` runs every check `generate` would, without issuing anything: it validates the draft, renders the PDF in memory (catching template errors) and, for `afip_c`, loads the issuer profile, logs in to AFIP with your certificate and reads the next voucher number. Those AFIP calls are read-only; no CAE is requested and no files are written. It prints the issuer, environment, number, total and where the files would go. Some rules are only checked by AFIP when it authorizes an invoice (e.g. which document types a receptor's IVA condition allows); homologación is the place to test those.

### Generic Invoice

```toml
format = "generic"

[company]
name = "Acme Corp"
address = "123 Business Ave"
address2 = ""
city_state_zip = "New York, NY, 10001"
country = "United States"

[client]
name = "Client Inc"
address = "456 Commerce St"
address2 = ""
city_state_zip = "Los Angeles, CA, 90001"
country = "United States"
tax_id = "12-3456789"

[invoice]
number = "INV-2025.001"
date = "Mar 30 2025"
due_date = "Apr 14 2025"
currency = "USD"

[[items]]
description = "Consulting Services"
rate = 5000.00
```

### AFIP Factura C (Argentina)

Requires the one-time [AFIP setup](docs/afip-setup.md).

You write the receptor, the comprobante's concepto and dates, and the items; invoicy fills in the rest when AFIP authorizes the invoice. Every `generate` issues a new comprobante.

```toml
format = "afip_c"

[receptor]
nombre = "Cliente SA"
domicilio = "Calle Falsa 123"
condicion_iva = "responsable_inscripto"
doc_tipo = "cuit"
doc_nro = 30123456789
condicion_venta = "Cuenta Corriente"

[comprobante]
concepto = "servicios"
periodo_desde = "01/01/2025"
periodo_hasta = "31/01/2025"
fecha_vencimiento = "15/02/2025"

[[items]]
codigo = "1"
descripcion = "Servicios profesionales"
cantidad = 1.0
unidad = "unidades"
precio_unitario = 50000.00
```

Filled in automatically (writing any of them is an error):

| Field | From |
|---|---|
| `[emisor]`, `comprobante.punto_de_venta` | AFIP: your profile, `emisor.toml` (`invoicy afip configure`) |
| `comprobante.numero`, `[cae]` | AFIP, when it authorizes the invoice |
| `comprobante.tipo` / `codigo` (`C` / `011`), `items[].subtotal`, `[totales]`, `qr` | computed |

The PDF footer carries the QR code ARCA requires on electronic invoices (RG 4892/2020): it encodes ARCA's verification URL for the voucher (`https://www.arca.gob.ar/fe/qr/?p=…`), which is also recorded as `qr` in the output TOML.

The receptor's `condicion_iva`, `doc_tipo` and `doc_nro` are the codes sent to AFIP when authorizing, and the PDF prints their labels ("IVA Responsable Inscripto", "CUIT: 30123456789"), so the two always match. Omit all three for an anonymous consumidor final. `condicion_iva` takes `responsable_inscripto`, `exento`, `consumidor_final`, `monotributo`, `no_categorizado`, `proveedor_del_exterior`, `cliente_del_exterior`, `liberado`, `monotributista_social`, `no_alcanzado` or `monotributo_trabajador_independiente_promovido`; `doc_tipo` takes `cuit`, `cuil`, `dni` or `consumidor_final`.

`comprobante.concepto` is required: `productos`, `servicios` or `productos_y_servicios`. For `servicios` (and mixed), `periodo_desde` and `periodo_hasta` are required too, and are sent to AFIP as the billing period along with `fecha_vencimiento` as the payment due date.

Dates are `DD/MM/YYYY`; an invalid one is an error. `comprobante.fecha_emision` (the issue date sent to AFIP) defaults to today in Argentina; if you set it, AFIP only accepts dates close to the day it authorizes the invoice. `comprobante.fecha_vencimiento` (the payment due date) defaults to 15 days after `fecha_emision`. Either way, the output TOML and the PDF show the dates actually used.

Each item's subtotal is `cantidad × precio_unitario`, rounded to cents, and the total sent to AFIP is their sum. Discounts (bonificaciones) are not supported; the PDF prints them as 0.

## AFIP setup

Issuing `afip_c` invoices needs a one-time setup: a Web Services punto de venta in ARCA, your issuer profile, and a certificate authorized for AFIP's `wsfe` service. The full walkthrough is in [docs/afip-setup.md](docs/afip-setup.md).

In short, all AFIP commands (and `generate` for `afip_c`) use a home directory (`--home`, else `$AFIP_HOME`, else `~/invoicy`) that holds `emisor.toml`, the certificate and the login cache. **The home decides the environment** (homologación or producción): keep one per environment.

## Server

`invoicy-server` is an optional companion to the CLI. It keeps your profiles (issuers), their AFIP certificates, reusable drafts and every issued invoice in one place, issues invoices with the same code as the CLI, and offers:

- a web dashboard: overview, invoice history with PDFs, a draft editor with dry run / preview / issue, profile and certificate setup, API tokens and an activity log;
- an HTTP API, so an AI agent (or a script) can issue invoices without holding certificates, configuration or output files.

The CLI keeps working on its own; it knows nothing about the server. The full reference (concepts, API, statuses) is in [docs/server.md](docs/server.md).

### Run it with Docker

Build the image (or use `ghcr.io/tmigone/invoicy-server`, published on every `v*` tag):

```bash
docker build -t invoicy-server .
```

Run it with a volume for its data (database, AFIP homes) and the dashboard login:

```bash
docker run -d --name invoicy --restart unless-stopped -p 8080:8080 \
  -v invoicy-data:/data \
  -e INVOICY_USER=admin -e INVOICY_PASSWORD=change-me \
  invoicy-server
```

Open http://localhost:8080 and log in. With Compose:

```yaml
services:
  invoicy:
    image: invoicy-server  # or ghcr.io/tmigone/invoicy-server:latest, or build: .
    restart: unless-stopped
    ports: ["8080:8080"]
    volumes: ["invoicy-data:/data"]
    environment:
      INVOICY_USER: admin
      INVOICY_PASSWORD: ${INVOICY_PASSWORD}
      # INVOICY_SECURE_COOKIE: "true"  # when served over HTTPS
volumes:
  invoicy-data:
```

| Variable | Default | |
|---|---|---|
| `INVOICY_USER`, `INVOICY_PASSWORD` | (required) | Dashboard login |
| `INVOICY_DATA` | `/data` in the image | Database and AFIP homes; back it up, it is the whole state |
| `INVOICY_LISTEN` | `0.0.0.0:8080` | Address to listen on |
| `INVOICY_SECURE_COOKIE` | `false` | Set to `true` when the dashboard is served over HTTPS |

The server holds your AFIP private keys: keep it on a private network (e.g. behind Tailscale) rather than exposed to the internet.

### Move from the CLI

`invoicy-server import` copies what the CLI uses into the server: an AFIP home (`emisor.toml`, key, certificate, login cache), the invoices in an output directory (each `invoice-*.toml` with its PDF), and drafts. Run it from the folder that holds your `home/`, `output/` and drafts, with that folder mounted read-only into the container. It can run before starting the server or while it runs, and running it again only adds what's missing.

```bash
# A helper: the server image with the current folder at /import
invoicy_import() { docker run --rm -v invoicy-data:/data -v "$PWD:/import:ro" invoicy-server import "$@"; }
```

1. **AFIP issuers**: one profile per home, with its invoice history. A profile is one CUIT in one environment, so homologación gets its own.

   ```bash
   invoicy_import --profile ana          --home /import/home/ana          --history /import/output/ana
   invoicy_import --profile homologacion --home /import/home/homologacion --history /import/output/homologacion
   ```

2. **Generic issuers**: without `--home`, the profile's company is taken from its most recent invoice.

   ```bash
   invoicy_import --profile acme-llc --history /import/output/acme-llc
   ```

3. **Drafts**: each file becomes a draft of the profile, named after the file (`acme-monthly.toml` → `acme-monthly`). `home`, `output` and, for generic profiles, `[company]` are dropped: the profile provides them.

   ```bash
   invoicy_import --profile ana      --draft /import/drafts/acme-monthly.toml --draft /import/drafts/other.toml
   invoicy_import --profile acme-llc --draft /import/drafts/globex.toml
   ```

The container runs as uid 1000, so the mounted files (the private keys in particular) must be readable by it.

Then, in the dashboard:

1. **Profiles**: open each AFIP profile and click **Check AFIP connection**; it should report the last voucher number.
2. **Drafts**: open a draft, add the month's overrides (e.g. `comprobante.periodo_desde=01/12/2026`) and use **Dry run** or **Preview PDF** before **Issue**. Homologación profiles are the place to try it: their invoices aren't fiscally valid.
3. **API tokens**: create a token for your AI agent.

Once the server issues with a certificate, avoid issuing with the same certificate from the CLI: AFIP allows one valid login ticket per certificate, so the two would lock each other out for up to 12 hours.

### Use it from an AI agent

Give the agent the server's URL and its token, and point it at the API section of [docs/server.md](docs/server.md#for-an-ai-agent): list profiles and drafts, dry-run, show the summary, issue with an `Idempotency-Key`, fetch the PDF. [`skills/invoicy-server`](skills/invoicy-server/SKILL.md) is a ready-made Claude skill for that flow.

## Custom templates

`-t my-template.typ` replaces the format's built-in template (see `crates/renderer/templates/`). The invoice reaches the template as the `invoice-data` variable, loaded from JSON before your template runs:

- The fields have the same names as in the TOML record (`invoicy schema <format>`).
- `generic` adds `total`.
- `afip_c` adds `subtotal`, `otros_tributos` and `total` at the top level, and zero `bonificacion_porcentaje` / `bonificacion_importe` on each item. The receptor's codes arrive as their printed labels: `condicion_iva` (e.g. "Consumidor Final"), `doc_tipo` (e.g. "CUIT") and `doc_nro` (`none` for an anonymous consumidor final).

Files available to `image()`: `arca.jpeg` (the ARCA logo) and, for an authorized `afip_c` invoice, `qr.svg` (the QR code; `invoice-data.qr` is empty when there is none).

## Fonts

invoicy loads the fonts installed on the system. The built-in templates use `Helvetica Neue` (`afip_c`) and `Helvetica` (`generic`), which ship with macOS. Where they aren't installed (Linux, Windows, containers), invoicy uses its built-in TeX Gyre Heros, a metric-compatible Helvetica clone, so the PDF looks the same. Custom templates can use any installed font, or `TeX Gyre Heros` anywhere.
