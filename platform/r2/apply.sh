#!/usr/bin/env bash
# Apply platform/r2/buckets.json to Cloudflare R2 with wrangler (needs `wrangler login`, or
# CLOUDFLARE_API_TOKEN + CLOUDFLARE_ACCOUNT_ID). Idempotent and declarative per bucket:
#   - creates missing buckets (with the location hint), never deletes any
#   - disables the r2.dev URL on every bucket
#   - replaces CORS, lifecycle and lock rules with exactly what the file says
#   - attaches the custom domain when one is named and not yet attached
#
#   platform/r2/apply.sh    (or: just r2-apply)
#   platform/r2/apply.sh --dry-run  print the wrangler commands instead of running them
#
# R2 API tokens (S3 access keys) cannot be created by wrangler; see platform/docs/runbooks/server-setup.md §1.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
spec="$here/buckets.json"
dry_run=false
[ "${1:-}" = "--dry-run" ] && dry_run=true

command -v jq >/dev/null || { echo "jq is required" >&2; exit 1; }
wrangler=${WRANGLER:-wrangler}

run() {
    if $dry_run; then printf '+ %s\n' "$*"; else "$@"; fi
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

zone_id=$(jq -r '.zone.id' "$spec")
[ -n "$zone_id" ] || { echo "zone.id is empty in $spec: Cloudflare dashboard → the zone → Overview → Zone ID" >&2; exit 1; }
location=$(jq -r '.location' "$spec")

for name in $(jq -r '.buckets[].name' "$spec"); do
    echo "== $name"
    bucket=$(jq --arg n "$name" '.buckets[] | select(.name == $n)' "$spec")

    if $wrangler r2 bucket info "$name" >/dev/null 2>&1; then
        echo "   exists"
    else
        run $wrangler r2 bucket create "$name" --location "$location"
    fi

    run $wrangler r2 bucket dev-url disable "$name" --force

    if [ "$(jq '.cors.rules | length' <<<"$bucket")" -gt 0 ]; then
        jq '.cors' <<<"$bucket" >"$tmp/$name-cors.json"
        run $wrangler r2 bucket cors set "$name" --file "$tmp/$name-cors.json" --force
    else
        # No CORS wanted: remove any policy left from earlier runs (fails harmlessly when none exists).
        run $wrangler r2 bucket cors delete "$name" --force >/dev/null 2>&1 || true
    fi

    jq '.lifecycle' <<<"$bucket" >"$tmp/$name-lifecycle.json"
    run $wrangler r2 bucket lifecycle set "$name" --file "$tmp/$name-lifecycle.json" --force

    jq '.lock' <<<"$bucket" >"$tmp/$name-lock.json"
    run $wrangler r2 bucket lock set "$name" --file "$tmp/$name-lock.json" --force

    domain=$(jq -r '.domain // empty' <<<"$bucket")
    if [ -n "$domain" ]; then
        if $wrangler r2 bucket domain list "$name" 2>/dev/null | grep -q -F "$domain"; then
            echo "   domain $domain attached"
        else
            run $wrangler r2 bucket domain add "$name" --domain "$domain" --zone-id "$zone_id" \
                --min-tls 1.2 --force
        fi
    fi
done
