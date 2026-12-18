# ADR-0012 · Direct uploads to a private bucket, server-side processing, square images

- **Status:** Accepted
- **Date:** 2026-11-30

## Context

The first media design sent picture bytes through the API (multipart, 8 MB) and centre-cropped on the
server. The author wants instead:

- People **upload the original straight to a private bucket**, then **submit crop options** chosen in the
  client (crop UI is a client concern).
- **Every image is square.** The **first image of a listing is the tile**; the others are detail images
  shown in the tile sheet.
- The **server** does all processing (decode, crop, resize, encode, accent colour) and **uploads the variants
  to the public bucket**. Readers never trigger processing ([ADR-0011](0011-bucket-first-public-reads.md)).
- **Upper caps on everything**, but generous.

## Decision

1. **Two buckets for media.** `baldosa-private` (no public access) holds `incoming/` uploads and `originals/`;
   `baldosa-public` holds only processed variants and published documents.
2. **Upload flow:**
   1. Client asks the API for an upload slot (`POST /v1/media/uploads` with type and size). The API checks quotas,
      records the upload and returns a **presigned `PUT` URL** for `baldosa-private/incoming/{upload_id}`, valid 15 minutes.
   2. Client `PUT`s the original bytes directly to R2.
   3. Client **completes** the upload with a **square crop** `{x, y, size}` in the pixel space of the
      EXIF-oriented original (`POST /v1/media/uploads/{id}/complete`). This creates an `images` row in `processing`.
   4. A server **image worker** fetches the original, validates and processes it, writes variants to
      `baldosa-public/i/{image_id}/…`, moves the original to `baldosa-private/originals/{upload_id}`, and marks the image `ready`.
   5. The client polls the image status (typically ready in 1–3 s), then uses the `image_id` in the listing.
3. **All images are square**; the server rejects non-square crops and crops that fall outside the image. Missing crop → centre square.
4. **Ordering is meaning:** a listing's images are an ordered list; **position 0 is the tile image**, positions 1… are
   detail images. A listing cannot be published without position 0.
5. **Originals are kept privately** while any image derived from them is referenced, so the owner can **re-crop**
   without re-uploading (`re-crop` creates a new `image_id` from the same original; published keys stay immutable).
   Unreferenced originals are deleted after 30 days; abandoned `incoming/` objects after 1 day (R2 lifecycle rule).
6. **Every quantity has a configurable upper cap**, defined in one place ([Limits](../../tiles/docs/limits.md)), enforced
   server-side and published to clients via `/v1/config`.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Upload through the API (previous design) | One request; nothing unvalidated in a bucket | Large bodies through tunnel and VM; client must wait on a long request; harder to resume |
| Client does crop + resize + encode, uploads only final variants | No server image work | Untrusted output (malformed or wrong files land in public); colour/variants could differ per platform; no re-crop |
| Client crops and downsizes, uploads one square master; server makes variants | Smaller uploads | Loses the original → no re-crop; still needs server validation; two crops of truth |
| Cloudflare Images / Image Resizing | Managed variants | Paid; colour still computed elsewhere; less control |
| Process synchronously in the complete call | Simpler client | Long request under load; no concurrency control; worker queue is cheap since we already run a publisher |

## Consequences

- The VM never receives large uploads; the API only handles small JSON. Uploads are as fast as Cloudflare's edge.
- Unvalidated bytes exist briefly in `baldosa-private/incoming/` — acceptable because the bucket is private and expires them.
- The presigned URL cannot reliably enforce size on R2, so the server **checks size with `HEAD` on complete** and rejects
  (and deletes) oversized objects. Per-user pending-upload and daily caps bound abuse.
- The web client needs a **CORS rule on the private bucket** allowing `PUT` from the web origin.
- HEIC from iPhones: the iOS client converts to JPEG before upload (server stays free of `libheif`).
- Originals can contain GPS/EXIF metadata; they are never public, are deleted with the user, and are covered by the privacy policy.
- New moving parts: the image worker and a lifecycle rule. Both are small and share patterns with the publisher.
- Supersedes the "why upload through the API" reasoning in the previous media-pipeline doc (that doc is rewritten, not an ADR).
