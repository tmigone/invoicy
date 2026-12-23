#!/usr/bin/env bash
# Talk to an invoicy-server API. Needs INVOICY_URL (e.g. https://invoicy.lan)
# and INVOICY_TOKEN (an API token from the dashboard).
#
#   invoicy.sh GET    /api/profiles
#   invoicy.sh GET    /api/drafts?profile=ana
#   invoicy.sh POST   /api/invoices '<json>' [idempotency-key]
#   invoicy.sh POST   /api/invoices @body.json [idempotency-key]   (JSON from a file)
#   invoicy.sh PUT    /api/drafts/<profile>/<name> '{"toml": "..."}'
#   invoicy.sh DELETE /api/drafts/<profile>/<name>
#   invoicy.sh PDF    <invoice-id> <file.pdf>
#
# Prints the response body, then "HTTP <status>" on its own line. A body
# starting with @ is read from that file (curl's --data-binary @file).
set -euo pipefail

: "${INVOICY_URL:?INVOICY_URL is not set (the invoicy-server address)}"
: "${INVOICY_TOKEN:?INVOICY_TOKEN is not set (create one under API tokens in the dashboard)}"
base="${INVOICY_URL%/}"
auth=(-H "Authorization: Bearer $INVOICY_TOKEN")

method="${1:?usage: invoicy.sh GET|POST|PUT|DELETE <path> [json] [idempotency-key] | PDF <id> <file>}"
shift

case "$method" in
  PDF)
    id="${1:?invoice id}"
    out="${2:?output file}"
    status=$(curl -sS "${auth[@]}" -o "$out" -w '%{http_code}' "$base/api/invoices/$id/pdf")
    if [ "$status" != 200 ]; then
      cat "$out"; rm -f "$out"; echo; echo "HTTP $status"; exit 1
    fi
    echo "saved $out"
    ;;
  GET | DELETE)
    curl -sS -X "$method" "${auth[@]}" -w '\nHTTP %{http_code}\n' "$base${1:?path}"
    ;;
  POST | PUT)
    path="${1:?path}"
    body="${2:?json body}"
    extra=()
    if [ -n "${3:-}" ]; then extra=(-H "Idempotency-Key: $3"); fi
    # ${extra[@]+...}: an empty array is "unbound" under set -u in macOS's bash 3.2.
    curl -sS -X "$method" "${auth[@]}" ${extra[@]+"${extra[@]}"} -H 'Content-Type: application/json' \
      --data-binary "$body" -w '\nHTTP %{http_code}\n' "$base$path"
    ;;
  *)
    echo "unknown method $method" >&2
    exit 2
    ;;
esac
