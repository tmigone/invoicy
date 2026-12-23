---
name: invoicy-server
description: "Issue invoices (generic invoices and Argentine AFIP/ARCA facturas) through an invoicy-server instance, and look up past invoices and their PDFs. Use it whenever the user wants to invoice or bill a client, emitir/hacer una factura, charge someone for a month of work, re-send or download an invoice PDF, or asks what was invoiced or billed, even if they don't mention invoicy, the server, AFIP or a draft. Prefer it over running the invoicy CLI when INVOICY_URL is set."
---

# invoicy-server

invoicy-server keeps the user's issuers, their AFIP certificates, reusable invoice drafts and every issued invoice. You issue invoices by calling its HTTP API; the server builds, validates, authorizes (AFIP) and renders them. You never handle certificates, config files or output folders.

Invoices in AFIP **producción** are real, fiscally valid documents that can't be undone or deleted. That is why every invoice goes through a dry run and the user's explicit OK first.

## Setup

The API needs two environment variables:

- `INVOICY_URL`: the server, e.g. `https://invoicy.lan`
- `INVOICY_TOKEN`: an API token (dashboard → API tokens)

If either is missing, ask the user for it; don't guess. Call the API with the bundled script (it adds the auth header and prints `HTTP <status>` after the body):

```bash
S=<this skill's directory>/scripts/invoicy.sh
$S GET /api/profiles
```

For bodies with TOML in them (inline drafts, `PUT` of a draft), build the JSON with a tool that escapes it (`python3 -c 'import json; ...'` or `jq`) into a file and pass `@file.json`. Hand-written JSON in a shell string easily breaks on quotes and newlines.

## What's on the server

- **Profiles**: who issues. `GET /api/profiles` → `slug`, `format` (`afip_c` or `generic`), `name`, and for `afip_c`: `cuit`, `punto_venta`, `environment` (`produccion` = real invoices, `homologacion` = AFIP's test environment).
- **Drafts**: reusable invoices of a profile, usually one per client, named after it (e.g. `acme`, `globex-monthly`). `GET /api/drafts` lists them; `GET /api/drafts/{profile}/{name}` returns the TOML and `incomplete`: what the draft still needs (e.g. `missing field \`invoice.number\``), or `null`.
- **Invoices**: `GET /api/invoices?profile=&status=&limit=` (newest first), `GET /api/invoices/{id}` (with the full `record` TOML), `GET /api/invoices/{id}/pdf`.
- **Fields of a format**: `GET /api/schema/{format}` (plain text). Fields tagged `[..]` are filled in automatically and can't be set.

## Issuing an invoice

### 1. Find the profile and draft

List the drafts and match the client the user named against draft names, and against the client in the draft TOML when names don't make it obvious. If two drafts fit, or none does, ask. Read the draft you'll use, so you know its format and what it's missing.

If there's no draft for that client, you can issue from inline TOML (`"toml"` instead of `"draft"`), but say so to the user, and offer to save it as a draft (`PUT /api/drafts/{profile}/{name}`) for next time. Don't edit an existing draft unless asked: drafts are the user's templates.

### 2. Work out the overrides

Overrides fill in what changes each time, as `KEY=VALUE` fields (same paths as `invoicy schema`). Unless the user says otherwise, the invoice bills the **current month**.

**`generic` profiles**

| Field | Default |
|---|---|
| `invoice.number` | `YYYY.MM` of the month billed, e.g. `2027.01` |
| `invoice.date` | today |
| `invoice.due_date` | today + 15 days |

Dates in generic invoices are free text: write them the way the profile's earlier invoices do (look at the latest one's `record`, e.g. `GET /api/invoices?profile=<slug>&limit=1` then `GET /api/invoices/{id}`). A generic number can only be issued once per profile; if the user asks for a month that already has an invoice, point that out instead of picking another number.

**`afip_c` profiles**

| Field | Default |
|---|---|
| `comprobante.periodo_desde` | first day of the month billed, `DD/MM/YYYY` |
| `comprobante.periodo_hasta` | last day of the month billed, `DD/MM/YYYY` |

Leave the rest to the server: the número, CAE and QR come from AFIP, `fecha_emision` defaults to today and `fecha_vencimiento` to 15 days later. AFIP only accepts an issue date close to today, so don't backdate it. Amounts and items come from the draft; override them (`items[0].precio_unitario=...`) only when the user asks.

### 3. Dry run, then ask

```bash
$S POST /api/invoices '{"profile": "ana", "draft": "acme", "set": {"comprobante.periodo_desde": "01/12/2026", "comprobante.periodo_hasta": "31/12/2026"}, "dry_run": true}'
```

A dry run runs every check issuing would (for AFIP: login and next voucher number, read-only) and issues nothing. Check its dates before showing it: a draft can carry fixed dates from when it was written (e.g. a `fecha_vencimiento` or `invoice.due_date` that is now in the past). If the due date is before the issue date, override it with the default and mention it. Show the user its `summary`, plus the client and the overrides you chose, and ask whether to issue. Make the environment unmistakable, e.g. "This is a real invoice (AFIP producción) for ARS 1.250.000,00 to ACME S.A., period December 2026. Issue it?" Wait for a clear yes.

### 4. Issue

Send the same request without `dry_run`, with a new idempotency key:

```bash
$S POST /api/invoices '{"profile": "ana", "draft": "acme", "set": {...}}' "$(uuidgen)"
```

Keep that key. If the request fails without a response (timeout, connection error), retry with the **same** key: the server issues at most one invoice per key and answers a repeat with the first request's invoice (`"replayed": true`). A new key on a retry could issue a second, real invoice.

### 5. Report

Tell the user the number, client, total and, for AFIP, the CAE. If they want the PDF, save it where they ask (or `invoice-<number>.pdf` in the working directory):

```bash
$S PDF <id> invoice-00003-00000008.pdf
```

## Responses of `POST /api/invoices`

| Status | Means | What to do |
|---|---|---|
| 200 `dry_run: true` | Checks passed | Show the summary, ask |
| 201 | Issued: `invoice`, and `warning` if something failed afterwards (e.g. the PDF) | Report; mention the warning |
| 200 `replayed: true` | That key was used before; this is its invoice | Nothing new was issued |
| 409 while `replayed` | The first request with that key is still being issued | Wait, then check `GET /api/invoices` |
| 422 | The draft plus overrides isn't a valid invoice; the error names the field (`missing field \`invoice.number\``, `items[0].rate: invalid type`) | Fix the overrides or ask the user; nothing was issued |
| 409 | That invoice number already exists in the profile | Tell the user; nothing was issued |
| 502 | AFIP rejected it; saved as `failed` with AFIP's message (`invoice_id`) | Explain AFIP's reason. A retry needs a new idempotency key, since the old one is now tied to the failed invoice |
| 401 | Missing or revoked token | Ask the user for a valid `INVOICY_TOKEN` |

## Other questions

- "What did I invoice / how much did I bill?": list invoices (`limit` up to 500) and sum `total` per `currency`. Only count `status: issued`, and leave out `homologacion` profiles (test invoices) unless asked.
- "Send me invoice X": find it in the list, then fetch its PDF.
- Cancelling or correcting an issued AFIP invoice needs a nota de crédito, which the server doesn't issue. Say so rather than trying something else.
