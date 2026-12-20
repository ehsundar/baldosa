# ADR-0039 · The R2 buckets are the platform's, with a folder per app

- **Status:** Accepted (the owner, 2026-12-20: "use the same bucket but … some kind of folders in these
  buckets", keeping the few we have)
- **Date:** 2026-12-20
- **Builds on:** [ADR-0011](0011-bucket-first-public-reads.md) (public reads from the bucket),
  [ADR-0012](0012-direct-private-uploads-and-async-processing.md) (private uploads),
  [ADR-0038](0038-code-names-apart-from-product-labels.md) (code names; `baldosa` is the platform).

## Context

There are three R2 buckets, `baldosa-public` (behind `baldosa-cdn.ehsandar.dev`), `baldosa-private` and
`baldosa-backups`. They were made for the tile wall, which wrote at the root of the public bucket. The CMS
later shared them under `cms/`. With `baldosa` now naming only the platform (ADR-0038), the question was
whether each app gets its own buckets.

## Decision

1. **The three buckets are the platform's** and keep their names: `baldosa-public` for every app's public
   objects (the CDN host `baldosa-cdn.ehsandar.dev`), `baldosa-private` for uploads and originals,
   `baldosa-backups` for the database dumps. A new app gets no bucket of its own.
2. **Each app keeps its objects in a folder named after its code name**, in both buckets: `tiles/`,
   `cms/`, … (`storage.key_prefix`). An app reads and writes only its folder; the clients it serves get
   the public URL of that folder. The backups live under `pg/`.
3. **Lifecycle rules are per folder** (`<app>/incoming/` expires after a day), all in
   [`platform/r2/buckets.json`](../../platform/r2/buckets.json), which moves from `tiles/infra/r2/`.
4. Baldosa moves from the bucket's root into `tiles/`: its storage layer adds the prefix to every key, so
   stored keys and published documents stay relative, and `/v1/config` gives clients
   `{cdn_base_url}/tiles`.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Buckets per app (`tiles-public`, `cms-public`, …) | Isolation by bucket and token | More buckets, domains, CORS and tokens per app; slows adding and dropping apps |
| Keep Baldosa at the root | No move | The root belongs to nobody; another app's keys could clash |
| Rename the buckets to a neutral name | No `baldosa` in names | A copy of every object and a new CDN host for no gain: `baldosa` is the platform |

## Consequences

- Adding an app needs no new bucket, domain or CORS rule: a `key_prefix` and, if it takes uploads, a
  lifecycle rule for its `incoming/`.
- One R2 token can reach every app's folder; least privilege is by bucket only. Acceptable while the apps
  run in one binary under one owner.
- Production must move Baldosa's objects into `tiles/` once ([runbook](../../platform/docs/runbooks/code-names.md)).
