#!/usr/bin/env bash
# The part of a release for mosaic's apps (platform/release.sh, mosaic/docs/apps.md §8): packs every app of BUI screens,
# and builds and signs the apps in C whose version the server does not have yet. Publishes nothing: an admin does.
#
#   platform/apps.sh <file.tar.gz> [platform url]
#
#   SKIP_FIRMWARE=1    without the apps in C, from a machine without ESP-IDF or the signing key
set -euo pipefail

file="${1:?usage: apps.sh <file.tar.gz> [platform url]}"
mkdir -p "$(dirname "$file")"
file="$(cd "$(dirname "$file")" && pwd)/$(basename "$file")"
platform_url="${2:-https://baldosa.app}"
cd "$(dirname "$0")/../mosaic"

export COPYFILE_DISABLE=1 # macOS tar: no AppleDouble files
log() { printf 'apps: %s\n' "$*" >&2; }
die() { log "error: $*"; exit 1; }

work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
mkdir "$work/mosaic-apps"
for app in apps/*/; do
    id="$(basename "$app")"
    mkdir "$work/mosaic-apps/$id"
    cp "$app/app.json" "$app/icon.png" "$work/mosaic-apps/$id/"
done

# Without an answer everything is built, and the server leaves out what it has
if ! { curl -fsS --retry 2 -o "$work/known.json" "$platform_url/mosaic/api/v1/apps" && python3 -m json.tool "$work/known.json" >/dev/null 2>&1; }; then
    log "the server does not say what it has"
    echo '{}' >"$work/known.json"
fi
new="$(python3 - "$work/known.json" device/apps/*/app.json <<'PY'
import json, pathlib, sys

known = json.load(open(sys.argv[1])).get("apps", {})
for path in map(pathlib.Path, sys.argv[2:]):
    if json.loads(path.read_text())["version"] not in known.get(path.parent.name, []):
        print(path.parent.name)
PY
)"

if [[ -z "$new" ]]; then
    log "no new versions in C"
elif [[ "${SKIP_FIRMWARE:-}" == 1 ]]; then
    log "SKIPPED, a later release has them:" $new
else
    # Apps are compiled with the settings and headers of the system. platform/firmware.sh may have just built it, and a
    # build can change the lock of its libraries, after which the tree is not clean enough for another one
    version="$(device/dev version dev)"
    built="$(dd if=device/os/build-release/mosaic.bin bs=1 skip=48 count=32 2>/dev/null | tr -d '\0' || true)"
    if [[ "$built" == "${version%-dev}" ]]; then
        log "the system $built is built already"
    else
        device/dev build os release >&2 || die "the system is not built. To release without it: SKIP_FIRMWARE=1"
    fi
    for id in $new; do
        device/dev build "$id" release >&2 || die "$id is not built"
        cp "device/apps/$id/build/$id.app" "$work/mosaic-apps/"
        cp "device/apps/$id/icon.png" "$work/mosaic-apps/$id.png"
    done
fi
tar -czf "$file" -C "$work" mosaic-apps
log "packed" $(ls "$work/mosaic-apps" | grep -v '\.png$')
