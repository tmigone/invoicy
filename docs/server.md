# invoicy server

`invoicy-server` keeps everything invoicy needs in one place: the issuers, their AFIP certificates, reusable drafts and every invoice issued. It has a web dashboard for a person and an HTTP API for an AI agent (or any script). It runs the same code as the CLI, on the server, so the agent never holds certificates, configuration or output files.

The `invoicy` CLI keeps working on its own and knows nothing about the server.

## Why the server issues the invoices

An agent could fetch configuration from the server and run the CLI locally, but for `afip_c` that would:

- put the AFIP private key on every machine the agent runs on;
- spread the WSAA login ticket across machines: AFIP refuses a new login for a certificate while a ticket from it is still valid (about 12 h);
- let two clients race for the same voucher number (it is "last authorized + 1");
- lose invoices: if the upload after a successful CAE fails, a fiscally valid invoice exists that the server doesn't know about.

So the server issues: it writes the invoice record in the same process that gets the CAE, and it serializes issuing per profile.

## Concepts

- **Profile**: one persona that issues invoices, of one format.
  - `afip_c` profiles hold an AFIP home on disk, laid out like the CLI's `--home` (`emisor.toml`, `certs/`, `cache/`). A profile is one CUIT in one environment with one punto de venta, so the same CUIT can have a production and a homologación profile.
  - `generic` profiles hold the `[company]` block.
- **Draft**: a named, reusable invoice draft of a profile, written in the same TOML as a CLI draft, minus what the profile provides: `[emisor]` (as in the CLI) or `[company]`. `home` and `output` are not allowed: the profile decides both. `format` may be left out. A draft may be incomplete (e.g. no `invoice.number`) as long as the overrides fill in the rest when issuing; the dashboard and the API say what's missing.
- **Invoice**: one invoice: its record TOML (every field, as the CLI writes it) and its PDF, plus the number, total, date, CAE, the draft it came from and who issued it. Its status is `issued`, `failed` (AFIP rejected it, with AFIP's message) or `pending` (see below). Generic invoice numbers are unique per profile; issuing a number twice is an error instead of a second file.
- **API token**: a named bearer token for the API. Only its hash is stored; it is shown once when created and can be revoked.
- **Activity**: every action, successful or not: logins, dry runs, issued invoices, AFIP rejections, edits, tokens, and which token or person did it.

## Issuing

`POST /api/invoices` (or the **Issue** button on a draft):

1. Builds the invoice: the draft (stored or inline), the profile's issuer, then the overrides (same syntax as `invoicy generate --set`).
2. Takes the profile's lock, so one profile talks to AFIP and issues one invoice at a time.
3. `afip_c`: checks the certificate and validates the invoice locally, saves it as `pending`, asks AFIP for the CAE, and saves the record as `issued` before rendering, so a failed render never loses a CAE. If AFIP rejects it, it's saved as `failed` with the reason; nothing was issued. `generic`: refuses a number the profile already has, then records it.
4. Renders and stores the PDF.

A dry run (`"dry_run": true`, or **Dry run** / **Preview PDF** on a draft) runs every check `invoicy generate --dry-run` runs, including the AFIP login and the next voucher number, and renders the PDF; it saves nothing but the activity entry.

An `Idempotency-Key` header makes retries safe: a request with a key that was already used issues nothing and returns the invoice the first request created.

An invoice that stays `pending` means the server stopped between asking AFIP and saving the answer. Before issuing again, compare **Check AFIP connection** on the profile (the last voucher number) with the profile's invoices.

## API

Every request needs `Authorization: Bearer <token>` (create tokens in the dashboard, under **Tokens**). Bodies and responses are JSON unless noted; errors are `{"error": "..."}`.

| Method and path | Does |
|---|---|
| `GET /api/profiles` | List profiles: `slug`, `format`, `name`, `ready`, and for `afip_c` `cuit`, `punto_venta`, `environment` |
| `GET /api/drafts?profile=` | List drafts (without their TOML) |
| `GET /api/drafts/{profile}/{name}` | A draft, with its `toml` and what it's missing (`incomplete`, or `null`) |
| `PUT /api/drafts/{profile}/{name}` | Create or replace a draft: `{"toml": "..."}` |
| `DELETE /api/drafts/{profile}/{name}` | Delete a draft |
| `POST /api/invoices` | Issue (or dry-run) an invoice, see below |
| `GET /api/invoices?profile=&status=&limit=` | List invoices, newest first (`limit` defaults to 50) |
| `GET /api/invoices/{id}` | An invoice, with its `record` TOML |
| `GET /api/invoices/{id}/pdf` | The PDF |
| `GET /api/schema/{format}` | The fields of a format (plain text, as `invoicy schema`) |

`GET /healthz` needs no token: it answers `ok` while the server and its database are up.

### Issuing an invoice

```json
{
  "profile": "tomi",
  "draft": "acme-monthly",
  "set": { "comprobante.periodo_desde": "01/12/2026", "comprobante.periodo_hasta": "31/12/2026" },
  "dry_run": false
}
```

- `draft` names a stored draft of the profile; or pass the draft itself as `"toml": "..."`.
- `set` is an object (`{"key": value}`) or a list (`["key=value"]`).

| Status | Body | Means |
|---|---|---|
| 200 | `{"dry_run": true, "summary": [...]}` | Dry run passed |
| 201 | `{"invoice": {...}, "warning": null}` | Issued. `warning` is set if something failed after issuing (e.g. the PDF) |
| 200 | `{"invoice": {...}, "replayed": true}` | The `Idempotency-Key` was used before: this is that request's invoice, nothing new was issued (409 while it's still `pending`) |
| 422 | `{"error": ...}` | The draft or overrides aren't a valid invoice (or the profile isn't set up). Nothing was issued |
| 409 | `{"error": ...}` | The invoice number is taken. Nothing was issued |
| 502 | `{"error": ..., "invoice_id": n}` | AFIP rejected it; the invoice is saved as `failed`. Nothing was issued |

An invoice is `{"id", "profile", "status", "number", "issue_date", "client", "total", "currency", "cae", "draft", "source", "error", "created_at", "pdf_url"}`.

```bash
curl -fsS https://invoicy.lan/api/invoices \
  -H "Authorization: Bearer $INVOICY_TOKEN" \
  -H "Idempotency-Key: $(uuidgen)" \
  -H 'Content-Type: application/json' \
  -d '{"profile": "tomi", "draft": "acme-monthly", "dry_run": true}'
```

### For an AI agent

Give the agent the server's URL and a token of its own (e.g. `INVOICY_URL`, `INVOICY_TOKEN`), and this flow:

1. `GET /api/profiles` and `GET /api/drafts` to find the profile and draft; `GET /api/drafts/{profile}/{name}` shows what the draft still needs (`incomplete`).
2. `POST /api/invoices` with `"dry_run": true` and the overrides; show the summary to the person.
3. Once they confirm, the same request without `dry_run`, with a fresh `Idempotency-Key`. On a network error, retry with the **same** key.
4. `GET /api/invoices/{id}/pdf` if the PDF is needed.

Profiles whose `environment` is `produccion` issue real, fiscally valid invoices.

[`skills/invoicy-server`](../skills/invoicy-server/SKILL.md) packages this flow as a Claude skill, with a small script for the calls (`scripts/invoicy.sh`). Install it by copying the folder into your agent's skills directory (e.g. `~/.claude/skills/`).

## Dashboard

- **Overview**: invoices issued, billed this year per currency, billing per month (last 12 months, per profile) and the latest invoices. Homologación invoices are left out of the numbers.
- **Invoices**: history by profile and status, each with its PDF, record and AFIP's answer.
- **Drafts**: edit the TOML (with the format's fields at hand), overrides, **Dry run**, **Preview PDF** and **Issue** (which asks for confirmation, more strongly in producción).
- **Profiles**: create and edit profiles; for `afip_c`, generate a key and CSR, upload the certificate ARCA issues (checked against the key), and check the AFIP connection and last voucher.
- **Tokens**: create and revoke API tokens.
- **Activity**: the log.

## Running it

Configuration is read from the environment:

| Variable | Default | |
|---|---|---|
| `INVOICY_USER` | (required) | Dashboard user |
| `INVOICY_PASSWORD` | (required) | Dashboard password |
| `INVOICY_DATA` | `./data` | Data directory: `invoicy.db` (SQLite) and `homes/<profile>/` |
| `INVOICY_LISTEN` | `0.0.0.0:8080` | Address to listen on |
| `INVOICY_SECURE_COOKIE` | `false` | Mark the session cookie `Secure`: set it to `true` when served over HTTPS |

```bash
cargo build --release -p invoicy-server
INVOICY_USER=tomi INVOICY_PASSWORD=… target/release/invoicy-server
```

After 5 failed logins in 15 minutes, logins are refused for a while.

The server holds production signing keys: keep it on a private network (e.g. behind Tailscale) rather than exposed to the internet. Back up the data directory; it is the whole state.

### Docker

```bash
docker build -t invoicy-server .
docker run -d --name invoicy -p 8080:8080 -v invoicy-data:/data \
  -e INVOICY_USER=tomi -e INVOICY_PASSWORD=… invoicy-server
```

Or with Compose:

```yaml
services:
  invoicy:
    image: ghcr.io/tmigone/invoicy-server:latest  # or build: .
    restart: unless-stopped
    ports: ["8080:8080"]
    volumes: ["./data:/data"]
    environment:
      INVOICY_USER: tomi
      INVOICY_PASSWORD: ${INVOICY_PASSWORD}
```

The image (`linux/amd64` and `linux/arm64`) is published on every `v*` tag. It runs as uid 1000, so a bind-mounted data directory must be writable by it. It has no system fonts: invoicy bundles TeX Gyre Heros, a Helvetica clone, and uses it when Helvetica isn't installed, so PDFs look like the ones made on macOS.

### Importing from the CLI

```bash
# afip_c: copies the home (emisor.toml, key, certificate, login cache) and loads the invoice history
invoicy-server import --profile tomi --home home/tomi --history output/tomi

# generic: the company comes from the most recent invoice
invoicy-server import --profile acme --history output/invoicy

# drafts, named after the file (home, output and [company] are dropped)
invoicy-server import --profile tomi --draft drafts/acme-monthly.toml --draft drafts/other.toml
```

Every `invoice-*.toml` in `--history` becomes an issued invoice, with the PDF next to it when there is one. Importing into an existing profile only adds the invoices it doesn't have. `import` uses `INVOICY_DATA` like the server; with Docker, run it in the container with the CLI folders mounted:

```bash
docker run --rm -v invoicy-data:/data -v "$PWD:/import:ro" invoicy-server \
  import --profile tomi --home /import/home/tomi --history /import/output/tomi
```

The container runs as uid 1000, so the mounted files (the private key in particular) must be readable by it.

Profiles' certificate paths are re-pointed into their home every time the server starts, so the data directory can be moved or mounted elsewhere.
