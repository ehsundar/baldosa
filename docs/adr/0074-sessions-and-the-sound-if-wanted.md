# ADR-0074 · Scribe keeps sessions, and the sound of those that somebody records

- **Status:** Accepted (the owner's direction; the details are this ADR's)
- **Date:** 2026-12-31
- **Amends:** [ADR-0073](0073-scribe-keeps-text-never-sound.md), decision 2 ("the sound is only ever in memory, and there is no setting for it")
- **Builds on:** [ADR-0012](0012-direct-private-uploads-and-async-processing.md), [ADR-0041](0041-every-queue-is-the-bus.md)

## Context

mosaic has a battery, so the owner puts it in the middle of a meeting. A meeting is one thing with a beginning and an end, but Scribe cut what it heard into
conversations wherever nobody spoke for five minutes. The owner wants sessions to look back at, without having to name them; to choose on the device whether the
sound is kept as well, with text only as the default; and an event when a meeting ends, for a report by email later.

## Decision

1. **A session is from start to stop on the device.** It is called by its day and time. The device says when it is over; if it cannot, the server decides so after 30 minutes
   without sound. Conversations are gone; those that exist became sessions.
2. **Text only is the default. The sound is kept if somebody presses the second button,** for that session alone. There is no setting that switches it on for the next one, and
   the button on the case starts text only. While it records, the red dot on every screen is wide.
3. **The sound is in the private bucket,** in parts of 10 minutes, as the device sent it (µ-law WAV, 79 MB for an hour of speech). It waits in Postgres until a part is finished,
   so that the device may forget a second as soon as it is answered. Only its owner can play it, through Scribe's API; there are no links to it.
4. **It stays until its owner deletes it,** with its session, its day or their account, up to 5 GB for each person.
5. **`scribe.session.started` and `scribe.session.ended` are on the bus,** without a word of what was said: the bus keeps messages for 30 days, and admins can read them.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Keep the sound of every session | Nothing to choose | What ADR-0073 was against, for everybody in the room |
| Files on the server's disk | No bucket, no waiting in Postgres | 40 GB for everything; the service may not write to the disk today |
| All of it in Postgres, as voice memos are | Simplest | An hour is 79 MB, in every nightly backup for up to a year |
| Straight to the bucket, a file for every second | No waiting in Postgres | 3,600 files an hour, and something still has to join them |
| Opus instead of µ-law | A tenth of the size | An encoder in C, or work for the device's processor; can be done later in the bus's step |
| The words in the event | A report by email needs nothing else | They would be in the bus's admin screens and history |

## Consequences

- Easier: what was understood wrongly can be heard again; a report by email is one more subscription.
- Watch out: a recording of people is far more sensitive than notes. Whoever records has to tell them; in many places it needs their consent.
- Watch out: a backup that runs during a recorded session has up to 10 minutes of it.
- Watch out: 5 GB is half of the free 10 GB of R2, which everything shares.
- Watch out: a session of which the end never arrives is over 30 minutes late, and so is what follows from it.
- Watch out: whoever stops and starts again in the same mode before the device has sent everything goes on in the same session.
- Watch out: going back to the release before this one means running without scribe
  ([deploy runbook](../../platform/docs/runbooks/deploy.md#rollback)).
- Follow-up: the email. Perhaps sound that is deleted by itself after some time.
