# ADR-0073 · Scribe: a device listens, the server writes it down, and the sound is never kept

- **Status:** Accepted (the owner's direction; the details are this ADR's); decision 2 amended by [ADR-0074](0074-sessions-and-the-sound-if-wanted.md)
- **Date:** 2026-12-31
- **Builds on:** [ADR-0033](0033-one-binary.md), [ADR-0041](0041-every-queue-is-the-bus.md), [ADR-0056](0056-apps-with-logic-are-written-in-c.md), [ADR-0059](0059-devices-in-other-apps.md)

## Context

The owner wants a history of what was said at their desk, in English and Persian, live on the device's screen and later on the web. Recordings of people
are far more sensitive than notes of what they said, and nobody needs them afterwards. The server has two processors and 4 GB, shared with everything else.

## Decision

1. **A new app, `scribe`,** shown as "Scribe".
2. **Sound is only in memory:** the device's until the server has written down its words, and the server's until it has understood them. It is never in the
   database, the bucket, the bus, a file or the log, and there is no setting for it. The words are not on the bus or in the log either.
3. **The recognition is TinyASR in our own process** (Apache-2.0, Rust, no dependencies), on a thread of its own with one processor. No other company hears
   anything. Its source is copied into `scribe/tinyasr`, unchanged, at a fixed commit; the models are fetched by `baldosa scribe models` and checked.
4. **Pieces of a second over HTTP, answered with words.** The device keeps a piece until an answer says that it can go. So a break in the network or a deploy
   loses nothing, and the server may forget everything it has in memory.
5. **This is not background work for the bus.** The bus keeps its messages for weeks, which decision 2 rules out, and the device waits for the answer.
6. **Listening is a service of mosaic's system, like the timer,** so that any app made of JSON can start, stop and show it, with the permission `listen`. It goes on
   behind other apps, a red dot says so on every screen, and it is off after a restart.
7. **Only people with the role `scribe`,** which is not part of `member`, and one at a time (`limits.listening.at_once`).

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| A speech service of a cloud company | Better in noise, says who spoke | The sound leaves for another company; costs per hour, all day |
| TinyASR as a Git dependency | Updates by one line | Its repository is 1.7 GB, because it holds every model |
| The version of TinyASR on crates.io (0.1.0) | Usual | From before its licence changed: GPL-3.0 |
| Recognition on the device | Nothing leaves it | An ESP32-S3 is far too slow |
| A process of its own for the recognition | A crash in it stops nothing else | Another unit, port and protocol; can still be done if it crashes |
| Store the sound for a day, transcribe at night | Best quality, cheap | Exactly what the owner does not want |

## Consequences

- Easier: other apps on the device can show live text, and BUI has a meter and a transcript.
- Watch out: a sound that was understood wrongly cannot be heard again.
- Watch out: what people said is their personal data also as text. The owner tells them that it listens; in some countries listening without consent is a crime.
- Watch out: deleted transcripts stay in the database's backups until those are gone.
- Watch out: TinyASR is seven weeks old, and its fast paths are `unsafe` code in the process that runs every app. A panic ends only its thread; a memory error would
  restart everything.
- Watch out: TinyASR changed from GPL-3.0 to Apache-2.0 on 2026-12-29, and an open question there asks whether three contributors agreed.
