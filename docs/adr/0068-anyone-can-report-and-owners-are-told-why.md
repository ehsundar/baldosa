# ADR-0068 · Anyone can report a picture, and its owner is told why it was taken down

- **Status:** Accepted (decided while building the owner's design; the owner is told afterwards)
- **Date:** 2026-12-30
- **Builds on:** [ADR-0011](0011-bucket-first-public-reads.md), [ADR-0065](0065-any-number-of-days-and-taking-a-tile-down.md)

## Context

Only members could report, though most who see a picture are visitors. An owner whose picture was hidden read "Hidden by moderator", without a reason, and their
paid days ran on.

## Decision

1. **Anyone may report.** They choose what is wrong from a short list; words are optional. Five a day from one address. The admin sees whether the reporter was signed in.
2. The picture is **hidden for the person who reported it**, on their device only (localStorage), until they choose to see it. Nobody else sees a difference: a report alone
   never takes a picture down.
3. Taking a picture off the wall needs a **reason**, one of four sentences or the admin's own words. The owner reads it by email, in the inbox and on the tile.
4. Meanwhile the tile's **days wait**, for at most 60 days: the rental's end is moved on by the longest pause when it begins, and what was not used is taken off again when
   the picture is back. So everything that asks "is it up?" keeps comparing with one end.
5. The owner can choose another picture, change this one, or ask us to look again ("Write to us", with the tile named). Putting it back is on the tile, for admins.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Hide a picture after a few reports | Fast when nobody is awake | A few people could take down anybody's picture |
| Keep reports to members | Nothing to abuse | Most people who see something bad have no account |
| Give coins back for the days | Simple ledger entry | Coins for a picture that broke the rules; and the tile would be lost |
| A paused state that every query knows | No end that moves | Every place that compares the end would have to know about pauses |

## Consequences

- Easier: owners can put it right by themselves.
- Harder: while a rental is paused its end is not the true one. Screens do not show it (the owner reads that the days wait, others that the picture is not on the wall).
- Past 60 days off the wall, the days run again.
