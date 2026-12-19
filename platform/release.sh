#!/usr/bin/env bash
# Builds a release of `main` on this machine and deploys it to the VM over SSH (platform/docs/runbooks/deploy.md).
# No GitHub Actions: the checks run here (`just ci`), the binary is cross-compiled for the VM
# (x86_64 Linux, glibc 2.39 or newer) with cargo-zigbuild, the web apps build with pnpm, and the bundle is
# installed with platform/deploy.sh on the VM, as the deploy workflow used to.
#
#   platform/release.sh [host]          host: an SSH host that logs in as root on the VM (default hetzner)
#
# Environment:
#   SKIP_LOCAL_CI=1          skip `just ci` (only when it has just passed on this very commit)
#   STORE_ENABLED=false      leave the store out (default true: it runs in production)
#   MESSAGING_ENABLED=true   start messaging too (default false)
#   PLATFORM_URL             the public origin to check afterwards (default https://ehsandar.dev)
#   RELEASE_ONLY=build       build the bundle and stop (it is left in target/release-bundle)
#   RELEASE_ONLY=deploy      deploy the bundle a RELEASE_ONLY=build run left, for this same commit, without
#                            checking or building again (a short downtime: build first, then deploy)
set -euo pipefail

host="${1:-hetzner}"
store="${STORE_ENABLED:-true}"
messaging="${MESSAGING_ENABLED:-false}"
platform_url="${PLATFORM_URL:-https://ehsandar.dev}"
cdn_url=https://baldosa-cdn.ehsandar.dev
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
if [[ "${SKIP_LOCAL_CI:-}" != 1 ]]; then just ci; fi

rm -rf "$out"
mkdir -p "$out/releases"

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
web tiles/clients/web tiles-web VITE_API_BASE_URL=/baldosa/api
web finexito/web finexito-web
web cms/web cms-web
web store/web store-web
web admin/web admin-web
tar --no-xattrs -czf "$out/releases/landing.tar.gz" -C landing --exclude README.md --exclude icons/generate.py .
tar --no-xattrs -czf "$out/bundle.tar.gz" platform landing -C "$out" releases
ls -l "$out/releases" "$out/bundle.tar.gz"
printf '%s\n' "$id" >"$out/id"
fi

if [[ "${RELEASE_ONLY:-}" == build ]]; then log "built $out/bundle.tar.gz; not deployed"; exit 0; fi

log "deploy"
scp -q "$out/bundle.tar.gz" "$host:/tmp/deploy-$id.tar.gz"
# shellcheck disable=SC2087 # expanded here on purpose: id and the switches
ssh "$host" bash -s <<EOF
set -euo pipefail
b=/tmp/deploy-$id.tar.gz; trap 'rm -f \$b' EXIT
rm -rf /opt/platform/src.next && mkdir -p /opt/platform/src.next
tar -xzf \$b -C /opt/platform/src.next --no-same-owner
rm -rf /opt/platform/src && mv /opt/platform/src.next /opt/platform/src
d=/opt/platform/src/platform/deploy.sh; r=/opt/platform/src/releases
\$d config /opt/platform/src --releases-follow
if [ '$messaging' = true ]; then \$d messaging-link; fi
apps='identity tiles finexito cms bus'
if [ '$store' = true ]; then apps="\$apps store"; fi
if [ '$messaging' = true ]; then apps="\$apps messaging"; fi
\$d release baldosa $id \$r/baldosa.tar.gz \$apps
\$d release tiles-web $id \$r/tiles-web.tar.gz
\$d release landing $id \$r/landing.tar.gz
\$d release finexito-web $id \$r/finexito-web.tar.gz
\$d release cms-web $id \$r/cms-web.tar.gz
if [ '$store' = true ]; then
  \$d release store-web $id \$r/store-web.tar.gz
  \$d run store catalogue apply
fi
\$d release admin-web $id \$r/admin-web.tar.gz
rm -rf \$r
\$d smoke
EOF

log "public check"
paths="/auth/readyz /baldosa/api/readyz /baldosa/ /finexito/api/healthz /finexito/ /c/api/healthz /c/ /admin/ /bus/api/healthz /"
if [[ "$store" == true ]]; then paths="$paths /store/api/healthz /store/"; fi
if [[ "$messaging" == true ]]; then paths="$paths /messaging/api/healthz"; fi
for p in $paths; do
    curl -fsS -o /dev/null "$platform_url$p" || die "$platform_url$p failed"
done
curl -fsSI -H "Origin: $platform_url" "$cdn_url/world.json?cors-check=$id" \
    | grep -qi "^access-control-allow-origin: $platform_url" \
    || die "$cdn_url does not allow the origin $platform_url (CORS): run just r2-apply"
log "released $id"
