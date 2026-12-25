#!/usr/bin/env bash
# Give disk space back (`just tidy`): build files that cargo makes again when it needs them. Nothing else.
#   just tidy          incremental files, our own crates' builds older than a day, others' older than two weeks
#   just tidy --all    everything cargo built: the next build starts from nothing (target/release-bundle stays)
# Finished worktrees are only named: `just worktree-done <name>` removes one.
set -euo pipefail

root="$(cd "$(git rev-parse --path-format=absolute --git-common-dir)/.." && pwd)"
cd "$root"
free() { df -Pk . | awk 'NR==2 {printf "%.1f", $4 / 1048576}'; }

if pgrep -x cargo >/dev/null || pgrep -x rustc >/dev/null; then
    echo "tidy: a build is running; try again when it is done" >&2; exit 1
fi
before="$(free)"
if [ "${1:-}" = --all ]; then
    # Not the bundle of `RELEASE_ONLY=build` (platform/release.sh): cargo does not make that again.
    [ ! -d target ] || find target -mindepth 1 -maxdepth 1 ! -name release-bundle -exec rm -rf {} +
elif [ -d target/debug ]; then
    rm -rf target/debug/incremental
    [ ! -d target/debug/deps ] || echo "An older cargo's layout: only the incremental files went. 'just tidy --all' gives more."
    ours=" $(cargo metadata --no-deps --offline --format-version 1 | python3 -c 'import json,sys; print(*(p["name"] for p in json.load(sys.stdin)["packages"]))') "
    for package in target/debug/build/*/; do
        name="$(basename "$package")"
        case "$ours" in *" $name "*) days=1 ;; *) days=14 ;; esac
        # A unit is a folder of its own: without it cargo compiles that one again.
        for unit in "$package"*/; do
            [ -d "$unit/fingerprint" ] || continue  # only the layout where a unit has everything of its own
            [ -n "$(find "$unit" -type f -mtime "-$days" -print -quit)" ] || rm -rf "$unit"
        done
    done
fi
echo "Free: $before → $(free) GiB"
git worktree list | tail -n +2 | sed 's/^/Worktree: /'
