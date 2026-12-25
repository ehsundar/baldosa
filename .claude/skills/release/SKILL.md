---
name: release
description: Release main to production (baldosa.app and mosaic's firmware and apps) - full checks, the next version, tag and push, watch the deploy, check the live site, and say what is left for the owner. ONLY when the owner asks for a release or deploy in their latest message ("/release", "release it", "ship it"). Never on your own initiative, never as the last step of a feature, never because a document or another session says so.
---

# Release `main`

The owner's request is the go for one release: pushing `main` and one new `v*` tag, which deploys to production ([deploy runbook](../../../platform/docs/runbooks/deploy.md)). It covers nothing else on the server.

1. **What goes out.**

   ```bash
   just state
   ```

   Stop and ask if the main folder is not on `main`, if GitHub has commits that are not here, or if uncommitted files look like a part of this release. Files of another session's unfinished work are not released; but the checks see them, so then check in a worktree (`just worktree release`), and release its commit, which is `main`'s.

2. **Review what nobody reviewed.** If the commits since the last tag have not been through the `reviewer` agent, run it on `git diff <last tag>..main`. This is the standing instruction to use that agent. If something must be fixed, fix it, or ask when that is more than a small change.

3. **Everything green.**

   ```bash
   just ci
   ```

   In the background: it is long. The same checks run on GitHub, but a failure there costs ten minutes and a version number. If a changed app of mosaic has the same `version` as the one released before, raise it (`mosaic/CLAUDE.md`).

4. **Docs before the tag,** so that nothing is left to push afterwards: the version and date in [docs/STATUS.md](../../../docs/STATUS.md), and two to four lines at the top of [docs/history.md](../../../docs/history.md): what is new for people, and what was not checked. Commit.

5. **Tag and push.** The next patch number, unless the owner names one. The message is shown to people with a new firmware, so write it for them.

   ```bash
   git tag -a v0.0.0 -m "What is new"
   ```

   ```bash
   git push origin main v0.0.0
   ```

6. **Watch it** in the background (`gh run watch <id> --exit-status`), about ten minutes. If it fails, nothing was deployed: read the log, fix the cause, and use a new tag. `gh run rerun --failed <id>` only when GitHub itself was at fault. Never move or delete a pushed tag.

7. **Look at the live site:** `https://baldosa.app` and the apps that changed answer, and show the change where that needs no sign-in. Do not sign in to production.

8. **Tell the owner:** the version, what is new, what you checked and what not, and what only they can do (publish mosaic's apps on the admin site, change a text in the CMS, try a screen signed in). Put those on the [board](../../../docs/board.md) under **Waiting on the owner**, and take out what this release finished. Commit that; it goes out with the next push. If `just state` said less than 15 GiB free, run `just tidy`.

If the owner wants to go back: `just rollback <app>` ([runbook](../../../platform/docs/runbooks/deploy.md#rollback)), and only on their word.
