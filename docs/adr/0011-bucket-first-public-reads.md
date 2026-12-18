# ADR-0011 · Process on write, read from the bucket

- **Status:** Accepted
- **Date:** 2026-11-29

## Context

Almost all traffic is anonymous reads: the world outline, chunk contents, tile details and pictures.
Writes are rare (a handful of rentals and edits per day). Image work (decode, crop, resize, encode,
accent colour) is expensive and its result never changes for a given upload. The API runs on one small VM.

## Decision

1. **Process once, on write.** Every derived artefact — image variants, accent colour, chunk contents,
   tile detail — is computed when the underlying data changes, never when it is read.
2. **Public reads come straight from R2** (through Cloudflare's cache) on `baldosa-cdn.ehsandar.dev`.
   Anonymous browsing of the wall never touches the API or the database.
3. **PostgreSQL stays the source of truth.** The bucket holds a **published projection**: JSON documents and
   images generated from the database by a *publisher*. The bucket can always be rebuilt from the database.
4. **Published objects are immutable and versioned** (the version is in the key). Only one small manifest,
   `world.json`, is mutable, with a short cache lifetime. Everything else is cached for a year.
5. **Publishing is transactional via an outbox.** The write transaction inserts `publish_jobs` rows; a publisher
   task uploads the objects, then the manifest — so readers never see a reference to an object that does not exist yet.
6. **Personalised and authenticated reads stay on the API** (wallet, own rentals, admin, the signed-in user's
   buttons on a tile).

Full design: [Published content](../../tiles/docs/published-content.md).

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| API serves reads, Cloudflare caches responses (previous design) | Simple; one code path | Cache misses and the mutable `/v1/world` hit the VM; the VM is in the read path for availability |
| Process images on read (resize on demand, e.g. Cloudflare Image Resizing) | No upfront work | Paid feature or CPU on every miss; colour still needs storage |
| Store everything only in the bucket (no database) | No DB | Loses constraints (overlaps, balances), transactions and queries; ledger cannot live in a bucket |

## Consequences

- The wall keeps working (read-only) even if the VM, the tunnel or the database is down.
- Near-zero cost per read; R2 has no egress fees and Cloudflare serves most requests from cache.
- New moving part: the publisher and its outbox. Needs monitoring (queue depth, failures) and an
  idempotent "republish everything" command.
- Data shows up after a short publish delay (seconds), not instantly. Acceptable.
- Moderation and deletion must **delete objects and purge the cache**, because old immutable URLs stay
  valid otherwise.
- The R2 bucket needs a CORS policy so the web client can fetch JSON and use images as WebGL textures.
