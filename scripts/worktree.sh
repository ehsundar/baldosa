#!/usr/bin/env bash
# A second working folder for a session that writes code while another one does, and its way back into main.
#
#   just worktree <name>         make .claude/worktrees/<name> on the branch wt/<name>
#   just worktree-done <name>    bring it up to date, fast-forward main to it, remove folder and branch
#
# It costs almost no disk: on macOS the build files are APFS clones of the main folder's, which share their
# space until they change, and worktrees build without incremental files. Never point two folders at one
# target/ (it breaks both). The development database is shared: a change with a migration stays in the main folder.
set -euo pipefail

root="$(cd "$(git rev-parse --path-format=absolute --git-common-dir)/.." && pwd)"
base="$root/.claude/worktrees"
die() { echo "worktree: $*" >&2; exit 1; }

cmd="${1:-}"; name="${2:-}"
[[ "$name" =~ ^[a-z0-9][a-z0-9-]*$ ]] || die "a short name, please, such as cms-editor"
dir="$base/$name"; branch="wt/$name"

case "$cmd" in
new)
    [ ! -e "$dir" ] || die "$dir exists already"
    free=$(df -Pk "$root" | awk 'NR==2 {print int($4 / 1048576)}')
    [ "$free" -ge 10 ] || die "only $free GiB of disk left: run 'just tidy' first"
    mkdir -p "$base/.cargo"
    printf '# Written by scripts/worktree.sh: worktrees do not live long enough for incremental files.\n[build]\nincremental = false\n' > "$base/.cargo/config.toml"
    git -C "$root" worktree add -q -b "$branch" "$dir" main
    if [ "$(uname)" = Darwin ]; then
        if [ -d "$root/target/debug/build" ]; then
            mkdir -p "$dir/target/debug"
            cp -p "$root/target/CACHEDIR.TAG" "$root/target/.rustc_info.json" "$dir/target/" 2>/dev/null || true
            # A build may be writing at this moment: what is missing or half there is only built again.
            cp -Rcp "$root/target/debug/build" "$dir/target/debug/" 2>/dev/null || true
            find "$dir/target/debug/build" -mindepth 2 -maxdepth 2 -type d | while read -r unit; do
                [ -z "$(find "$unit" -mmin -3 -print -quit)" ] || rm -rf "$unit"
            done
        fi
        if [ -d "$root/mosaic/device/os/managed_components" ]; then
            cp -Rcp "$root/mosaic/device/os/managed_components" "$dir/mosaic/device/os/"
        fi
    fi
    (cd "$dir" && pnpm install --frozen-lockfile --prefer-offline --silent)
    echo "Ready: $dir (branch $branch). Work and commit there, then: just worktree-done $name"
    ;;
done)
    [ -d "$dir" ] || die "there is no $dir"
    [ -z "$(git -C "$dir" status --porcelain)" ] || die "commit first: $dir has uncommitted changes"
    [ "$(git -C "$dir" branch --show-current)" = "$branch" ] || die "$dir is not on $branch"
    [ "$(git -C "$root" branch --show-current)" = main ] || die "the main folder is not on main"
    if ! git -C "$dir" merge-base --is-ancestor main HEAD; then
        git -C "$dir" rebase main || die "main has moved and does not fit: solve it in $dir, then 'git rebase --continue'"
        die "main had moved, and $branch is now on top of it. Check again (just check-changed), then run this once more"
    fi
    # Refuses, and changes nothing, when it would touch a file that another session is editing.
    git -C "$root" merge --ff-only "$branch"
    cd "$root"
    git worktree remove "$dir"
    git branch -q -d "$branch"
    echo "Merged into main and removed. Nothing is pushed."
    ;;
*) die "new or done?" ;;
esac
