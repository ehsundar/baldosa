#!/usr/bin/env bash
# The firmware's part of a release (platform/release.sh, mosaic/docs/firmware.md): if mosaic/device has changed since
# the version that devices are offered, builds and signs the new one on this machine. Publishes nothing.
#
#   platform/firmware.sh <file> [cdn url]    writes the image to <file>; no file if there is nothing new
#
#   SKIP_FIRMWARE=1    release without the firmware, from a machine without ESP-IDF or the signing key
set -euo pipefail

file="${1:?usage: firmware.sh <file> [cdn url]}"
cdn_url="${2:-https://baldosa-cdn.ehsandar.dev}"
device="$(cd "$(dirname "$0")/../mosaic/device" && pwd)"

log() { printf 'firmware: %s\n' "$*" >&2; }
die() { log "error: $*"; exit 1; }

rm -f "$file"
version="$("$device/dev" version)"

answer="$(mktemp)"; trap 'rm -f "$answer"' EXIT
status="$(curl -sS -o "$answer" -w '%{http_code}' "$cdn_url/mosaic/firmware/latest.json")" || die "$cdn_url cannot be reached"
case "$status" in
    200) published="$(sed -n 's/^{"version":\([0-9][0-9]*\),.*/\1/p' "$answer")"
         [[ -n "$published" ]] || die "latest.json has no version" ;;
    404) published=0 ;; # nothing is offered yet
    *) die "$cdn_url/mosaic/firmware/latest.json: $status" ;;
esac

if ((version <= published)); then log "version $published is out already"; exit 0; fi
if [[ "${SKIP_FIRMWARE:-}" == 1 ]]; then log "SKIPPED: devices stay on $published, $version is not built"; exit 0; fi

log "version $version (devices are offered $published)"
"$device/dev" build os release >&2 || die "not built. To release without it: SKIP_FIRMWARE=1"
cp "$device/os/build-release/mosaic.bin" "$file"
room=$((3 * 1024 * 1024)) # mosaic/device/board/partitions.csv
used=$(($(wc -c <"$file") * 100 / room))
log "version $version fills $used% of its place on the device"
if ((used >= 90)); then log "WARNING: hardly any room left"; fi
