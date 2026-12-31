# Board

Every pending task, and nothing else: [STATUS](STATUS.md) says what exists, [history](history.md) what was done. Ask Claude "what is left?", say
"do B-7", or edit this page. The rules are in the [board skill](../.claude/skills/board/SKILL.md): finished tasks are taken out, numbers are never used
again, and nothing secret goes here, because the repository is public.

**Next number: B-58**

## Doing

_Nothing._

## Waiting on the owner

- **B-52** · scribe, mosaic · Scribe listens to production for the first time, then for a whole day; its app is published in the store (admin site, mosaic, Apps) if others should get it
- **B-56** · scribe, mosaic · the new version of Scribe's app is published (admin site, mosaic, Apps), the device updated; then two minutes with each button, and a real meeting on the battery, once as text only and once recorded: the two buttons, the wide red dot, stopping, the session on the web and its sound
- **B-32** · all · friends who joined before v0.1.23 get 30 coins by hand (admin site, Accounts)
- **B-38** · tiles · once on the live site, in the installed app: sign-in with Google, a picture, pay, wall (the same way works locally in the installed app with the development sign-in, 2026-12-29)
- **B-48** · all · the words of the rules and privacy page are read (CMS, Pages, `help/rules`): what we keep, 30 days, backups for a year; and Help
- **B-49** · identity · once on the live site: sign-in with a link by email, on a phone; whether the email arrives and where
- **B-50** · all · once on the live site, signed in: "Today" in the admin, a coin request answered, a code made, "How it's going", taking a tile down
  (all of it was tried locally, 2026-12-30)
- **B-1** · mosaic · the wall of tiles is tried by hand on the device (dragging, zooming), then published on the admin site
- **B-2** · mosaic · the store shows Pomodoro's new version; publish it on the admin site if it still has the old icon
- **B-3** · cms · the new editor is tried once in production: edit a page, paste a picture
- **B-5** · bus · dead `tiles.messaging.request` messages from before v0.1.20 are replayed or skipped (admin site, Bus, Dead letters)
- **B-6** · platform · the move to `baldosa.app` is tidied up: the old CDN address, Google's old redirect, the old domain in Resend ([step 5](../platform/docs/runbooks/baldosa-app.md))
- **B-7** · platform · a production backup is restored once as a rehearsal, then the dumps in `/var/backups/adr-0034` are deleted ([runbook](../platform/docs/runbooks/backup-restore.md))
- **B-8** · platform · the server hardening list of 2026-12-05 is gone through; some of it may be done ([history](history.md#production--native-layout-since-2026-12-05))
- **B-31** · platform · the VM's old development database `baldosa_dev` is dropped, if it is still there
- **B-55** · mosaic · without the cable: after 10 minutes it beeps and asks "Stay on?", switches off a minute later, and the middle button starts it; with Always on it does neither
- **B-9** · mosaic · tried by hand: turning and shaking, the real buttons, typing with a finger, sounds, a voice memo, an SD card
- **B-10** · store · Stripe: account, currency, tax, a run in test mode ([open questions](../store/docs/store.md#16-open-questions))
- **B-11** · cms · the résumé is written as a page and printed

## Next

- **B-13** · tiles, identity · the missing rate limits are enforced, before sign-up is advertised
- **B-14** · web · Tasks, CMS, store, admin and mosaic's website have tests for what they decide themselves, starting with the CMS
- **B-15** · todos · task descriptions use the new editor ([ADR-0062](adr/0062-one-editor-in-bui.md))
- **B-16** · platform · the device's tests also run in the release on GitHub, not only in `just ci`
- **B-41** · tiles · the screen of a taken tile offers a free one nearby (on the wall it now looks taken)

## Later

- **B-57** · scribe, messaging · a report by email when a session ends, from `scribe.session.ended`
- **B-54** · scribe · cleaner sound before the recognition, if the desk is noisy; who spoke; names it should know
- **B-35** · store, tiles · after the demo: passes and prices are shown again (`store/catalogue.json`, `store.offer_passes`)
- **B-36** · cms · someone without a name shows as "A member" under their ad; Baldosa shows the email's first part
- **B-37** · tiles · the test `concurrent_publishers_never_rewrite_or_regress` failed once under load, and passed every time since
- **B-17** · todos, mosaic · notifications for tasks that are due
- **B-18** · mosaic · an admin section for firmware and devices
- **B-19** · mosaic · review and signatures for apps by other people
- **B-20** · mosaic · more free memory while two secure connections are open
- **B-21** · mosaic · files that sync between the device and the server
- **B-22** · messaging · an audience estimate, editing drafts, quiet hours; then other channels ([§15](../messaging/docs/messaging.md#15-build-order))
- **B-23** · tiles · an admin cancels a rental, with a refund
- **B-24** · tiles · a hidden ad also disappears from Cloudflare's cache at once
- **B-25** · tiles · an account that held coins can be made anonymous
- **B-26** · tiles · pictures of whole chunks for zoomed-out views; live updates
- **B-27** · tiles · the iOS app ([roadmap](../tiles/docs/roadmap.md), M5); needs an Apple Developer account
- **B-28** · tiles · 60 fps confirmed on the owner's phone and laptop; ten friends have filled tiles ([roadmap](../tiles/docs/roadmap.md), M1 and M4)
- **B-29** · platform · an alert when the backup fails, and an uptime check from outside
- **B-30** · platform · the blog on `ehsandar.dev`, as a project of its own
