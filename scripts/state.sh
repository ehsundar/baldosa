#!/usr/bin/env bash
# Where the work stands, in one look (`just state`): the folders, what is not pushed, production, the disk.
set -uo pipefail
root="$(cd "$(git rev-parse --path-format=absolute --git-common-dir)/.." && pwd)"
cd "$root"
git fetch -q --tags origin 2>/dev/null || echo "(GitHub does not answer: this may be out of date)"

echo "== Uncommitted in the main folder"
git status --short | head -30
echo "== Commits on main that are not pushed"
git log --oneline origin/main..main
echo "== On GitHub, not here yet"
git log --oneline main..origin/main
tag="$(git describe --tags --abbrev=0 --match 'v*' main)"
echo "== Last version: $tag; commits since then that are not released"
git log --oneline "$tag..main"
echo "== Last deploys"
gh run list --workflow deploy.yml --limit 3 --json headBranch,status,conclusion,createdAt \
    --jq '.[] | "\(.headBranch) \(.status) \(.conclusion) \(.createdAt)"' 2>/dev/null || echo "(gh is not available)"
echo "== Worktrees"
git worktree list | tail -n +2 | while read -r dir _ branch; do
    echo "$(basename "$dir") $branch: $(git -C "$dir" status --porcelain | wc -l | tr -d ' ') uncommitted, $(git rev-list --count "main..$(git -C "$dir" rev-parse HEAD)") not in main"
done
echo "== Disk: $(df -Pk . | awk 'NR==2 {printf "%.0f", $4 / 1048576}') GiB free (below 15: just tidy)"
