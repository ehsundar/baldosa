# Scribe

**Summary.** A paired mosaic listens at the desk and shows what is said as live text, in English and Persian. The server keeps the text, by day and
conversation, to read and search on the web. The sound is never stored anywhere. Decision: [ADR-0073](../../docs/adr/0073-scribe-keeps-text-never-sound.md).

## 1. The parts

```mermaid
flowchart LR
    D[mosaic<br/>listening service] -->|a second of sound| L[scribe<br/>listening]
    L --> R[a thread with TinyASR<br/>memory only]
    R -->|words| L
    L -->|sentences| P[(Postgres)]
    L -->|words, and what can be forgotten| D
    P --> W[Web: days, conversations, search]
```

| Part | Where |
|---|---|
| Device | The [listening service](../../mosaic/docs/system.md#listening) of mosaic's system and the app [`mosaic/apps/scribe`](../../mosaic/apps/scribe) |
| Server | [`scribe/server`](../server), schema `scribe`, port 8094, `/scribe/api` |
| Recognition | [`scribe/tinyasr`](../tinyasr), a copy of [TinyASR](https://github.com/dkaraush/tinyasr) (§4) |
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
| `day` | The device's calendar day, for the day the conversation is listed under |
| `fresh` | Nothing the server has in memory goes before this piece |
| `end` | Silence follows. Silence is not sent |

```json
{ "lines": [{ "at": "2026-12-31T13:22:12.657Z", "text": "We should have it fixed by Thursday.", "lang": "en" }],
  "open": "and then I would", "lang": "en", "kept": 17 }
```

- `lines` are new and final, and in the database already. `open` are words after them that may still change.
- The device forgets the pieces up to `kept`. The others are still needed if the server loses its memory.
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

**Conversations.** After `listening.conversation_gap_secs` (5 minutes) without a word, a new one begins.

**Speed.** On a MacBook with an A18 Pro, one processor does 8 to 12 seconds of speech a second, and an answer takes 60 to 280 ms. Silence costs nothing.
Tried on a board on 2026-12-31: English from a loudspeaker in the same room, live on the screen and right but for one first word. On the production server it has **not been measured yet**.

## 4. TinyASR and its models

`scribe/tinyasr` is `src/`, `include/`, `Cargo.toml`, `LICENSE` and `README.md` of commit `c2e03f26442ab2e4b9e14c3919a85eede2f86d84` (2026-12-29, Apache-2.0),
copied without a change, plus a `rustfmt.toml` that switches formatting off. To update: copy those again, change the commit here, and run the test below.

The models are too large for the repository. This fetches them (41 MB) from a fixed version on Hugging Face and checks their SHA-256, which are in
[`models.rs`](../server/src/models.rs):

```bash
just run scribe models
```

They go into `[scribe.models] dir`. Without them the app runs, and devices hear that it cannot listen.

## 5. On the web

| Route | What |
|---|---|
| `/scribe` | The last 14 days that have anything (at most 300 conversations), each with its conversations; delete a day |
| `/scribe/conversations/{id}` | What was said, with times, at most 200 lines a page; delete it |
| `/scribe/search?q=` | Sentences with all of these words. Arabic and Persian forms of ی and ک are the same, and a half-space makes no difference |

Actions: `search`, `conversation.delete`, `day.delete`. Deleted text stays in the database's backups until those are deleted. When identity erases a person,
everything of theirs goes (`identity.user.erased`).

## 6. Working on it

`just serve identity mosaic scribe bus` and `pnpm -C scribe/web dev`, or both from the desktop app's preview. `just dev-user me@example.test scribe` gives
the role. Without a device, a recording can speak instead:

```bash
scribe/tools/send.py meeting.wav <user id>
```

Tests: `just test`. One needs the models and recordings and is run by hand: see `two_languages_one_after_the_other` in `recogniser.rs`.

## 7. Switching it on in production

It is not in `[serve] apps` yet: an older binary would refuse its section ([app template §7](../../kit/docs/app-template.md#7-a-new-app)). In this order:

1. Release the binary, then on the VM `platform/postgres/add-app.sh scribe` (role and schema; the peer map comes with step 2).
2. A folder for the models that the user `baldosa` can write, `/var/lib/baldosa/scribe`, and in `platform/config/production.toml`:

   ```toml
   [scribe.server]
   bind = "127.0.0.1:8094"

   [scribe.database]
   url = "postgres://scribe@localhost/baldosa?host=/var/run/postgresql"

   [scribe.models]
   dir = "/var/lib/baldosa/scribe"
   ```

   with `"scribe"` in `[serve] apps`, and `just deploy-config`.
3. `platform run scribe models` fetches the models. Give yourself the role `scribe` on the admin site, unless you are `admin`.
4. Measure: speak for a few minutes and watch the processor. The server has two for everything. If it is too slow, `listening.beam = 1` first.
5. Publish the app Scribe on the admin site. It needs system 6, which devices are offered with the release in step 1.

Once `[scribe]` is in `production.toml`, an older binary does not start with it: before a rollback, take the section and the name out again.

## 8. Open questions

- Who spoke. TinyASR does not tell.
- Cleaning the sound before the recognition, if a room is noisy.
- Names and words of the owner's own that it should know (TinyASR can take hints).
