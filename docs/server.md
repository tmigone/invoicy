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
- **Draft**: a named, reusable invoice draft of a profile, written in the same TOML as a CLI draft, minus what the profile provides: `[emisor]`/`punto_de_venta` for `afip_c` (as in the CLI) and `[company]` for `generic`. `home` and `output` are not allowed: the profile decides both.
- **Invoice**: one issued invoice: its record TOML (every field, as the CLI writes it) and its PDF, plus the number, total, date, CAE and who issued it. Generic invoice numbers are unique per profile; issuing a number twice is an error instead of a second file.
- **API token**: a named bearer token for the API. Only its hash is stored; it is shown once when created and can be revoked.
- **Activity**: every action, successful or not: logins, dry runs, issued invoices, AFIP rejections, edits, tokens.

## Issuing

`POST /api/invoices` (or the **Issue** button on a draft):

1. Builds the draft: the stored draft (or inline TOML), the profile's fill-ins, then the `set` overrides (same syntax as `--set`).
2. Takes the profile's lock, so one profile issues one invoice at a time.
3. Saves a `pending` invoice, then authorizes it with AFIP (`afip_c`) and saves the record TOML with status `issued` before rendering, so a failed render never loses a CAE. A failed AFIP call marks it `failed` with the error.
4. Renders and stores the PDF.

With `dry_run`, it runs every check `invoicy generate --dry-run` runs and returns the summary; nothing is saved but the activity entry.

Requests carry an `Idempotency-Key` header: a retry with the same key returns the invoice of the first request instead of issuing another one.

A `pending` invoice that stays pending means the server stopped between asking AFIP and saving the answer. Check the profile's last voucher on the dashboard against the invoice list before issuing again.

## API

Every request needs `Authorization: Bearer <token>` (create tokens in the dashboard). Bodies and responses are JSON unless noted.

| Method and path | Does |
|---|---|
| `GET /api/profiles` | List profiles |
| `GET /api/drafts?profile=` | List drafts |
| `GET /api/drafts/{profile}/{name}` | A draft, with its TOML |
| `PUT /api/drafts/{profile}/{name}` | Create or replace a draft: `{"toml": "..."}` |
| `DELETE /api/drafts/{profile}/{name}` | Delete a draft |
| `POST /api/invoices` | Issue (or dry-run) an invoice, see below |
| `GET /api/invoices?profile=&status=&limit=` | List invoices, newest first |
| `GET /api/invoices/{id}` | An invoice, with its record TOML |
| `GET /api/invoices/{id}/pdf` | The PDF |
| `GET /api/schema/{format}` | The fields of a format (plain text, as `invoicy schema`) |

`POST /api/invoices`:

```json
{
  "profile": "tomi",
  "draft": "acme-monthly",
  "set": { "comprobante.periodo_desde": "01/12/2026", "comprobante.periodo_hasta": "31/12/2026" },
  "dry_run": false
}
```

Use `"toml": "..."` instead of `"draft"` for a one-off invoice. The response has the invoice (`id`, `status`, `number`, `total`, `cae`, …) and a `summary`; for a dry run, only the `summary`.

```bash
curl -fsS https://invoicy.lan/api/invoices \
  -H "Authorization: Bearer $INVOICY_TOKEN" \
  -H "Idempotency-Key: $(uuidgen)" \
  -H 'Content-Type: application/json' \
  -d '{"profile": "tomi", "draft": "acme-monthly", "dry_run": true}'
```

## Dashboard

- **Invoices**: history by profile and status, each with its PDF and record.
- **Drafts**: edit the TOML (checked against the format on save), dry-run and issue.
- **Profiles**: create and edit profiles; for `afip_c`, generate a key and CSR, upload the certificate ARCA issues, and check the service and the last voucher.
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
| `INVOICY_SECURE_COOKIE` | `false` | Mark the session cookie `Secure` (set it when served over HTTPS) |

```bash
INVOICY_USER=tomi INVOICY_PASSWORD=… invoicy-server serve
```

The server holds production signing keys: keep it on a private network (e.g. behind Tailscale) rather than exposed to the internet. Back up the data directory; it is the whole state.

### Importing CLI homes and output

```bash
# afip_c: copies the home (emisor.toml, certs, cache) and loads the invoice history
invoicy-server import --profile tomi --home home/tomi --history output/tomi

# generic: the company block comes from the most recent invoice
invoicy-server import --profile acme --history output/invoicy
```

Every `invoice-*.toml` in `--history` becomes an issued invoice, with the PDF next to it when there is one.

### Docker

```bash
docker build -t invoicy-server .
docker run -d -p 8080:8080 -v invoicy-data:/data \
  -e INVOICY_USER=tomi -e INVOICY_PASSWORD=… invoicy-server
```

The image has no system fonts: invoicy bundles TeX Gyre Heros, a Helvetica clone, and uses it when Helvetica isn't installed, so PDFs look like the ones made on macOS.
