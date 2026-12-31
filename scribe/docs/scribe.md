# Scribe

**Summary.** A paired mosaic listens, at a desk or in the middle of a meeting, and shows what is said as live text, in English and Persian. From start to
stop is a **session**: the server keeps its text, to read and search on the web, and its sound if the person chose that when they started. Decisions:
[ADR-0073](../../docs/adr/0073-scribe-keeps-text-never-sound.md), [ADR-0074](../../docs/adr/0074-sessions-and-the-sound-if-wanted.md).

## 1. The parts

```mermaid
flowchart LR
    D[mosaic<br/>listening service] -->|a second of sound| L[scribe<br/>listening]
    L --> R[a thread with TinyASR<br/>memory only]
    R -->|words| L
    L -->|sentences| P[(Postgres)]
    L -->|words, and what can be forgotten| D
    L -.->|sound, if wanted| P
    P -.->|the bus, in parts of 10 minutes| B[(private bucket)]
    P --> W[Web: days, sessions, search]
    B -.-> W
```

| Part | Where |
|---|---|
| Device | The [listening service](../../mosaic/docs/system.md#listening) of mosaic's system and the app [`mosaic/apps/scribe`](../../mosaic/apps/scribe) |
| Server | [`scribe/server`](../server), schema `scribe`, port 8094, `/scribe/api` |
| Recognition | [`scribe/tinyasr`](../tinyasr), a copy of [TinyASR](https://github.com/dkaraush/tinyasr) (§5) |
| Web | [`scribe/web`](../web), `/scribe/` |

**Who may.** The role `scribe` (`scribe.*`) or `admin`; it is not part of `member`. A device's token has `scribe.device.*` only, if its owner has it
([ADR-0059](../../docs/adr/0059-devices-in-other-apps.md)). Everybody sees only what their own device heard, and there is no admin screen.

## 2. What the device sends

`POST /v1/device/sound/{session}?seq=1&at=1798700000000&day=2026-12-31&fresh=true`, with a second of sound as the body: µ-law, one channel, 22,050 samples a
second (22 KB). The session is a UUID that the device makes when listening starts.

| Parameter | Meaning |
|---|---|
| `seq` | 1, 2, 3… |
| `at` | When the piece begins, milliseconds since 1970. How the device gets there stays the same for a whole session, because pieces belong together by it. If the first is more than an hour from the server's time, the device does not know the time, and the server counts from its own |
| `day` | The device's calendar day, for the day the session is listed under |
| `fresh` | Nothing the server has in memory goes before this piece |
| `end` | Silence follows. Silence is not sent |
| `record` | Keep the sound too. The same for every piece of a session |

`POST /v1/device/sound/{session}/end`, without a body, when somebody has stopped listening and the server has had every piece: the session is over (§4).
Answered with 204, also if it is over already or nothing was ever heard.

```json
{ "lines": [{ "at": "2026-12-31T13:22:12.657Z", "text": "We should have it fixed by Thursday.", "lang": "en" }],
  "open": "and then I would", "lang": "en", "kept": 17, "no_room": false }
```

- `lines` are new and final, and in the database already. `open` are words after them that may still change.
- The device forgets the pieces up to `kept`. The others are still needed if the server loses its memory.
- `no_room` is true if the sound of this piece was wanted and cannot be kept. The words are, and the device says so on its screen.
- The same piece again gets the same answer, in case the first was lost.

| Answer | What the device does |
|---|---|
| `412 start_again` | The server does not know what came before: after a restart, or a piece is missing. If it happens three times at the same piece, leave that one out. Send the oldest piece it has with `fresh`, and go on from there. Words that were written down already are left out |
| `422 not_understood` | The recognition failed at this piece, twice. Try again in 5 seconds, and leave it out after three times |
| `503 cannot_listen` | Somebody else or another device of the same person is listened to, the models are missing, or the server cannot keep up. Try again later |

## 3. From sound to words

One thread for each device that is listened to ([`recogniser.rs`](../server/src/recogniser.rs)). It loads the models (about 130 MB with them) and ends
`listening.idle_secs` after the last piece.

**Two languages.** TinyASR hears one language at a time and has to be told which. Scribe goes on in the last one, and compares with TinyASR's language model
after 2 and 4 seconds of every sentence, or at its end if it is shorter. If the other language is `switch_ratio` times as likely, the sentence is heard again
in it. So the first words of a sentence in the other language can look wrong for a moment. What this cannot do:

- Two languages in one sentence, or a change without any pause: the first words after it are written in the wrong language.
- Very short phrases ("yes", "خب") right after a change may stay in the wrong one.

**Speed.** On a MacBook with an A18 Pro, one processor does 8 to 12 seconds of speech a second, and an answer takes 60 to 280 ms. Silence costs nothing.
Tried on a board on 2026-12-31: English from a loudspeaker in the same room, live on the screen and right but for one first word. On the production server (Skylake,
AVX2) one processor does 2.3 seconds of speech a second, with a beam of 4 as with 1, and the slowest second took a second (2026-12-31): the text keeps up, and while people talk
a bit under half of one of its two processors is busy.

## 4. Sessions

A session begins with the first sound after somebody starts listening on the device, and has no name: its day and time say which one it is. It is over when

| `reason` | |
|---|---|
| `stopped` | they stop it there, and the device has sent everything |
| `quiet` | nothing was heard for `sessions.quiet_secs` (30 minutes): the battery is empty, the network is gone. If the device was only waiting in silence, the next word begins another session |
| `replaced` | the same person starts another one, for example after the device was switched off |

One in which nobody said a word and no sound was kept is not listed.

**The sound,** only with `record`, waits in `recording_pieces` as it came. Each `limits.recordings.part_bytes` (10 minutes, 13 MB) and at the end of the session, the
bus makes a WAV file of it, `scribe/recordings/<person>/<session>/<part>.wav` in the platform's **private** bucket, and deletes the pieces. `GET /v1/recordings/{part}`
plays it, for its owner only. The device leaves silence out, so a part is shorter than the clock says. One person may keep `limits.recordings.person_bytes` (5 GB, 63
hours of speech); after that only the text goes on. If a piece never came, or there was no room, the session says that some sound is missing.

**On the bus** ([bus.md §7](../../bus/docs/bus.md#7-users-and-topics)), so that something can follow from a session, such as a report by email (not built):

```json
scribe.session.ended   { "session_id": 7, "user_id": "…", "day": "2026-12-31", "started_at": "…", "ended_at": "…", "lines": 212, "with_sound": false, "reason": "stopped" }
scribe.session.started { "session_id": 7, "user_id": "…", "started_at": "…", "with_sound": false }
```

Every word is in the database before `ended` is published. The words are never in a message: whoever needs them reads them from scribe. `lines` can be 0; that session is deleted.
A session that its owner deletes on the web while it is still going never gets an `ended`.
The sound's last part may reach the bucket a moment later.

## 5. TinyASR and its models

`scribe/tinyasr` is `src/`, `include/`, `Cargo.toml`, `LICENSE` and `README.md` of commit `c2e03f26442ab2e4b9e14c3919a85eede2f86d84` (2026-12-29, Apache-2.0),
copied without a change, plus a `rustfmt.toml` that switches formatting off. To update: copy those again, change the commit here, and run the test below.

The models are too large for the repository. This fetches them (41 MB) from a fixed version on Hugging Face and checks their SHA-256, which are in
[`models.rs`](../server/src/models.rs):

```bash
just run scribe models
```

They go into `[scribe.models] dir`. Without them the app runs, and devices hear that it cannot listen.

## 6. On the web

| Route | What |
|---|---|
| `/scribe` | The last 14 days that have anything (at most 300 sessions), each with its sessions; delete a day |
| `/scribe/sessions/{id}` | When and how long, the sound to play if it was kept, and what was said, with times, at most 200 lines a page; delete it |
| `/scribe/search?q=` | Sentences with all of these words. Arabic and Persian forms of ی and ک are the same, and a half-space makes no difference |

Actions: `search`, `session.delete`, `day.delete`. Deleted text stays in the database's backups until those are deleted; sound goes
from the bucket at once, and only what had not reached it yet when a backup ran is in that backup. When identity erases a person,
everything of theirs goes (`identity.user.erased`).

## 7. Working on it

`just serve identity mosaic scribe bus` and `pnpm -C scribe/web dev`, or both from the desktop app's preview. `just dev-user me@example.test scribe` gives
the role. Without a device, a recording can speak instead:

```bash
scribe/tools/send.py meeting.wav <user id> [--record]
```

Tests: `just test`. One needs the models and recordings and is run by hand: see `two_languages_one_after_the_other` in `recogniser.rs`.

## 8. In production

On since 2026-12-31 (v0.1.35): `scribe` in `[serve] apps`, its section in `platform/config/production.toml`, and the models in `/var/lib/baldosa/scribe`, which belongs to the user
`baldosa`. After a change of the models' version, `platform run scribe models` on the VM fetches the new ones; a listening device gets them the next time it starts.

The bucket's keys (`scribe.storage.*` in the secrets file) are filled in from tiles' by `deploy.sh config`. Without them no sound is kept, and a session that wanted it says so.
**Going back to a binary from before sessions (v0.1.35)** stops every app at the start, because scribe there refuses those keys and the new migration, and all apps are one
process. Take `"scribe"` out of `[serve] apps` in `/etc/baldosa/production.toml` on the VM, then roll back: everything else runs, and scribe is off until the next release.

An older binary than v0.1.35 does not start with `[scribe]` in `production.toml`: before a rollback that far, take the section and the name out and run `just deploy-config`.

## 9. Open questions

- The report by email when a session ends.
- Who spoke. TinyASR does not tell.
- Cleaning the sound before the recognition, if a room is noisy.
- Names and words of the owner's own that it should know (TinyASR can take hints).
