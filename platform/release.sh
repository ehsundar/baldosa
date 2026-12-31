#!/usr/bin/env bash
# Builds a release of `main` on this machine and deploys it to the VM over SSH (platform/docs/runbooks/deploy.md).
# Releases normally run on GitHub, from a tag (.github/workflows/deploy.yml, ADR-0052); this is for when that does
# not work. The checks run here (`just ci`), the binary is cross-compiled for the VM (x86_64 Linux, glibc 2.39 or
# newer) with cargo-zigbuild, the web apps build with pnpm, mosaic's firmware is built if it has changed
# (platform/firmware.sh), new versions of its apps are built (platform/apps.sh), and platform/ship.sh deploys it all.
#
#   platform/release.sh [host]          host: an SSH host that logs in as root on the VM (default hetzner)
#
# Environment:
#   SKIP_LOCAL_CI=1          skip `just ci` (only when it has just passed on this very commit)
#   FIRMWARE_NOTES=text      what is new in the device's firmware, if this release has a new one
#   SKIP_FIRMWARE=1          leave a new firmware and new apps in C out (this machine has no ESP-IDF or signing key)
#   PLATFORM_URL             the public origin to check afterwards (default https://baldosa.app)
#   RELEASE_ONLY=build       build the bundle and stop (it is left in target/release-bundle)
#   RELEASE_ONLY=deploy      deploy the bundle a RELEASE_ONLY=build run left, for this same commit, without
#                            checking or building again (a short downtime: build first, then deploy)
#
# Which apps run is not a switch here: baldosa.service runs `[serve] apps` of
# platform/config/production.toml (ADR-0040), and `deploy.sh smoke` checks each of them.
set -euo pipefail

host="${1:-hetzner}"
platform_url="${PLATFORM_URL:-https://baldosa.app}"
cdn_url=https://cdn.baldosa.app
target=x86_64-unknown-linux-gnu
glibc=2.39

export COPYFILE_DISABLE=1 # macOS tar: no AppleDouble files or xattrs in the tarballs

log() { printf 'release: %s\n' "$*" >&2; }
die() { log "error: $*"; exit 1; }

cd "$(git rev-parse --show-toplevel)"
[[ "$(git rev-parse --abbrev-ref HEAD)" == main ]] || die "release from main"
[[ -z "$(git status --porcelain --untracked-files=no)" ]] || die "commit or stash your changes first"
command -v cargo-zigbuild >/dev/null || die "needs cargo-zigbuild and zig (cargo install cargo-zigbuild; brew install zig)"
rustup target list --installed | grep -qx "$target" || die "rustup target add $target"
id="$(git rev-parse HEAD)"
log "release $id → $host"

out=target/release-bundle
if [[ "${RELEASE_ONLY:-}" == deploy ]]; then
    [[ "$(cat "$out/id" 2>/dev/null)" == "$id" ]] || die "no bundle of $id in $out (RELEASE_ONLY=build first)"
else
rm -rf "$out"
mkdir -p "$out/releases"
# First, because it fails soonest: it needs ESP-IDF and the signing key
platform/firmware.sh "$out/releases/mosaic.bin" "$cdn_url"
platform/apps.sh "$out/releases/mosaic-apps.tar.gz" "$platform_url"

if [[ "${SKIP_LOCAL_CI:-}" != 1 ]]; then just ci; fi

log "binary ($target, glibc $glibc)"
SQLX_OFFLINE=true CARGO_TARGET_DIR=target/release-linux \
    cargo zigbuild --release --locked -p baldosa --target "$target.$glibc"
tar --no-xattrs -czf "$out/releases/baldosa.tar.gz" -C "target/release-linux/$target/release" baldosa

web() { # <dir> <release name> [ENV=value…]
    local dir="$1" name="$2"
    shift 2
    log "$name"
    pnpm -C "$dir" install --frozen-lockfile
    env "$@" pnpm -C "$dir" build
    tar --no-xattrs -czf "$out/releases/$name.tar.gz" -C "$dir/dist" .
}
pnpm -C bui/web install --frozen-lockfile && pnpm -C bui/web build
web tiles/clients/web tiles-web VITE_API_BASE_URL=/tiles/api
web todos/web todos-web
web cms/web cms-web
web store/web store-web
web admin/web admin-web
web mosaic/web mosaic-web
web scribe/web scribe-web
ls -l "$out/releases"
printf '%s\n' "$id" >"$out/id"
fi

if [[ "${RELEASE_ONLY:-}" == build ]]; then log "built $out/releases; not deployed"; exit 0; fi

PLATFORM_URL="$platform_url" platform/ship.sh "$host" "$id" "$out/releases"
