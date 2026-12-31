# Media pipeline

**Summary.** Clients upload **originals directly to a private R2 bucket** with a presigned URL, then
submit a **square crop** chosen in the client's crop UI. A server **image worker** validates the
original, crops it, makes three WebP variants, computes the accent colour, and **writes the variants to
the public bucket**. All of this happens **once**, when the image is submitted — readers only ever fetch
finished files. Every image is square; a listing's **first image is its tile**, the rest are detail
images. Decision: [ADR-0012](../../docs/adr/0012-direct-private-uploads-and-async-processing.md). Caps:
[Limits](../../tiles/docs/limits.md).

> **As built (ADR-0029):** the pipeline is the shared `media/` crate and **the CMS owns uploads**. The upload
> paths below (`/v1/media/…`) are answered by the CMS through the gateway's `cms_content` mount, the originals
> and variants live under `cms/` in the same buckets, and processing runs on the CMS's bus, not on a polling
> worker. Ads are CMS documents, so "attach by saving the listing" (§2.3 step 6) is now saving the ad in the
> CMS; Baldosa projects it and renders its **tile picture** (`i/{image}/…`) from the CMS's master on its own bus
> (`tile-images-render`, asked for when a picture is new or comes back, retried by the bus; ADR-0041). Baldosa's own upload routes, `upload_slots` and image
> worker are gone. The validation, crop and variant rules below still hold, now in the `media` crate.
> Details: [Templates and documents §7 and §9](../../cms/docs/content-templates.md#7-media),
> [ADR-0029](../../docs/adr/0029-cms-templates-and-documents.md).

---

> **Pictures in text (ADR-0062)** are the exception to the square: `complete` with `{"shape": "original"}` takes no crop, scales the
> picture to `limits.images.original_widths_px` and makes no master. The editor uploads this way.

## 1. Buckets

| Bucket | Access | Prefixes | Lifecycle |
|---|---|---|---|
| `baldosa-private` | Private; API token only; presigned `PUT` for clients | `<app>/incoming/{upload_id}` · `<app>/originals/{upload_id}` · `scribe/recordings/…` ([Scribe](../../scribe/docs/scribe.md)) | `<app>/incoming/` deleted after 1 day; `originals/` deleted by cleanup job 30 days after last reference; recordings when their owner deletes them |
| `baldosa-public` | Public via `cdn.baldosa.app` | `<app>/i/{image_id}/{64,256,1024}.webp` (+ Baldosa's published documents under `tiles/`, see [13](../../tiles/docs/published-content.md)) | Deleted by cleanup job 30 days after last reference, or immediately on moderation |

Both buckets are the platform's, shared by every app; each app keeps its objects under its code name as a
folder (`cms/`, `tiles/`), [ADR-0039](../../docs/adr/0039-platform-buckets-with-a-folder-per-app.md). Keys
below are relative to that folder.

## 2. Flow

```mermaid
sequenceDiagram
    autonumber
    participant C as Client (image_upload island)
    participant A as API
    participant P as R2 baldosa-private
    participant W as Image worker
    participant Pub as R2 baldosa-public

    C->>C: pick photo · convert HEIC→JPEG (iOS) · crop UI (square)
    C->>A: POST /v1/media/uploads {content_type, size_bytes}
    A->>A: check caps (size, pending, daily)
    A-->>C: {upload_id, put_url (15 min), headers}
    C->>P: PUT incoming/{upload_id} (original bytes)
    C->>A: POST /v1/media/uploads/{id}/complete {crop:{x,y,size}}
    A->>P: HEAD incoming/{upload_id} → size = size_bytes ≤ cap?
    A->>A: insert images row (status processing)
    A-->>C: 202 {image_id, status: processing}
    W->>P: HEAD, then ranged GET incoming/{upload_id} (≤ recorded size + 1)
    W->>W: validate · decode · orient · crop · resize · encode · accent colour
    W->>Pub: PUT i/{image_id}/64.webp, 256.webp, 1024.webp
    W->>P: copy → originals/{upload_id}, delete incoming/
    W->>W: images.status = ready
    loop every 500 ms, up to 30 s
        C->>A: GET /v1/media/images/{image_id}
        A-->>C: {status, accent_color, urls}
    end
```

### 2.1 Client responsibilities (each native client)

- Let the user pick a photo and **crop to a square** (pan/zoom inside a square frame). For position 0 the crop
  UI shows how the image will look **as a tile** (using the `tile_preview` island).
- Convert formats the server does not accept (HEIC/HEIF → JPEG at high quality) — iOS via ImageIO.
- Optionally downscale before upload if the original exceeds the pixel cap; never upscale.
- Send the crop in the **pixel space of the EXIF-oriented original** (what the user sees), as integers.
- Upload with progress and retry; the slot is valid for 15 minutes.

### 2.2 Server responsibilities (image worker)

| Step | Detail |
|---|---|
| Claim | `SELECT … FROM images WHERE status = 'processing' … FOR UPDATE SKIP LOCKED`; bounded concurrency, run in `spawn_blocking` |
| Validate | Magic bytes are JPEG / PNG / WebP; size and dimensions within [caps](../../tiles/docs/limits.md); decoder `image::Limits` set |
| Orient | Apply EXIF orientation, then **drop all metadata** |
| Crop | Validate: square, `size ≥` minimum side, fully inside the image; otherwise fail with a clear reason. No crop → centre square |
| Resize | Lanczos3 to 64, 256, 1024 px (never upscale: a 700 px crop yields 64, 256 and a 700 px "1024" variant) |
| Encode | WebP lossy, quality ≈ 80 (64 px: ≈ 85) |
| Colour | Accent colour from the cropped square (§4) |
| Publish | `PUT` variants to `baldosa-public/i/{image_id}/` with `Cache-Control: public, max-age=31536000, immutable` |
| Finish | Move original to `originals/`, store `accent_color`, dimensions, SHA-256; status `ready` (or `failed` + reason) |

Failures are shown to the user in the editor ("This file isn't a supported image", "Crop is too small").

### 2.3 The contract for the `image_upload` island

All requests are JSON, signed in (`Authorization: Bearer`). Errors use the data API shape
(`{error: {code, message, details}}`); `message` is a sentence to show as is.

1. **Slot** `POST /v1/media/uploads {content_type, size_bytes}` → `201`
   `{upload_id, put_url, method: "PUT", headers: {"content-type": "<type>"}, expires_at}`.
   `size_bytes` must be the exact file size. The signature covers `Content-Length`, so S3 and MinIO refuse a
   body of another length (403); the server does not rely on that (R2 may not enforce it, and the slot stays
   usable until it expires): `complete` and the worker re-check the size (step 3 and §2.4). Errors:
   `415 unsupported_media_type`, `413 file_too_large`, `400` empty file, `409 limit_reached` (`details: {limit, value}`: `pending_slots_per_user`, `uploads_per_user_day`,
   `originals_bytes_per_user`), `429 rate_limited` (`limits.rate.upload_slots_per_user`, `Retry-After`).
2. **PUT** the bytes to `put_url` with exactly `headers` (no credentials; the browser adds `Content-Length`).
   The private bucket allows `PUT` from the web origin (CORS preflight on `content-type`).
3. **Complete** `POST /v1/media/uploads/{id}/complete {crop?: {x, y, size}}` → `202 {image_id, status}`.
   Unknown fields (e.g. `width`/`height`) are refused (400): crops are square by construction. Checks: crop
   `size ≥ min_crop_px` and within `max_original_side_px` (400); the object exists (`409 upload_not_received`:
   PUT, then retry); its size (`HEAD`) is within the cap (`413`, object deleted) and exactly `size_bytes`
   (`409 upload_size_mismatch`, object deleted) and its magic bytes match the declared type (`415`, object
   deleted); a refused slot then answers `409 upload_expired`; `processing_per_user` (`409 limit_reached`).
   The storage checks run outside any transaction; the upload's state is re-checked under its row lock (and
   the owner's `FOR NO KEY UPDATE` lock) before the image is queued. Completing a completed upload again
   answers `202` with its first image (lost responses). A slot can be completed until twice its lifetime
   after it was issued.
4. **Poll** `GET /v1/media/images/{id}` → `{image_id, status: processing|ready|failed, failure_reason?,
   accent_color?, urls?: {"64": …, "256": …, "1024": …}, crop?, original_width?, original_height?,
   original_url?}`. `original_url` is a short-lived presigned `GET` of the private original for the re-crop UI.
   Other people's images answer `404`.
5. **Re-crop** `POST /v1/media/images/{id}/recrop {crop}` → `202 {image_id, status: "processing"}` (a new id);
   `409 original_unavailable` when the original is gone.
6. **Attach** by saving the listing: `listing.save` with `image_ids` (ordered; `[0]` = tile). The server accepts
   1 to `per_listing` distinct images of the user that have not failed (processing ones are fine: they appear
   when ready), through `tiles::media::set_listing_images` (checks, rewrites `listing_images`, then
   `outbox::listing_edited`) or `repo::listing_images::replace` when the caller republishes itself.

### 2.4 Worker behaviour

> Historical: Baldosa's polling worker and its `[media]` worker settings are gone. Processing runs on the
> CMS's bus (`cms.media-process`) and Baldosa's tile renders on its own (`tiles.tile-images-render`); the
> validation, decoding and variant rules below still hold, in the `media` crate.

- Runs inside `baldosa serve` (`[media] worker_enabled`), woken by `NOTIFY image_jobs` whenever an image is
  queued, and polls every `poll_interval_secs`. Claims up to `limits.images.worker_concurrency` images
  (`FOR UPDATE SKIP LOCKED`), bumping `attempts` and leasing them for `lease_secs`; decoding runs in
  `spawn_blocking` under `processing_timeout_secs`.
- Validation and crop errors fail the image at once with a sentence (`failure_reason`). Storage errors are
  retried (`retry_base_secs × 2^(attempts − 1)`, at most `retry_max_secs`) and fail after `max_attempts`.
- Decoder: dimensions are checked from the header before any pixel is decoded (side and megapixel caps), plus an
  allocation cap; EXIF orientation is applied, metadata dropped.
- The original is never read unbounded: the worker `HEAD`s it and fails the image ("The picture changed after it
  was uploaded") unless it is exactly the size `complete` recorded (`uploads.actual_bytes`, ≤ `max_original_bytes`),
  then reads it with a ranged `GET` of at most that size + 1 bytes and checks the length again. A same-length
  replacement is still decoded under the decoder limits; only the owner can make one.
- Variants are `i/{image_id}/{nominal}.webp` for each `limits.images.variant_sizes_px`, lossy WebP
  (`[media] webp_quality`; `webp_quality_small` for the smallest), with
  `Cache-Control: public, max-age=31536000, immutable`.
- Finishing takes the image row lock and re-checks the claim (`claim_id`, drawn fresh by every claim,
  migration 0020), so a worker whose lease expired cannot overwrite a newer result. `attempts` is only the
  retry budget: a purged picture re-queued by a republish gets a fresh budget but never reopens an old claim.
  `ready` with its derived values and `outbox::image_ready` (or `failed` with `outbox::image_failed`) commit
  together. The original is copied to `originals/` before; `incoming/` is deleted
  after.
- `baldosa tiles admin media process` drains the queue by hand.

## 3. Listing images

- A listing has an **ordered list of images**: **position 0 = tile image**, positions 1…N = detail images
  (N capped, see [limits](../../tiles/docs/limits.md)).
- All are square and use the same three variants. The tile uses 64/256/1024 by zoom level
  ([grid §6](../../tiles/docs/grid-and-rendering.md#6-level-of-detail-lod)); the detail sheet uses 1024 for the large view and 256 for thumbnails.
- Reordering needs no reprocessing: moving an image to position 0 makes it the tile, and the listing's default
  accent colour comes from it.
- **Re-crop**: `POST /v1/media/images/{id}/recrop {crop}` creates a **new** `image_id` from the stored original.
  Old variants stay until unreferenced, so published immutable URLs never change content.
- Images belong to the uploader and can only be attached to their own listings.

## 4. Accent colour (computed once, in the worker)

1. Downscale the cropped square to 32 × 32.
2. Convert pixels to OKLab, ignore near-transparent pixels.
3. k-means with k = 4 (deterministic seed); choose the largest cluster, nudging towards the most saturated
   cluster if the largest is near-grey.
4. Store `#RRGGBB` on the image.

The listing's tile colour = the renter's override if set, else the accent colour of its position-0 image.

## 5. What is computed once and where it goes

| Artefact | Computed by | Stored in | Read by clients from |
|---|---|---|---|
| WebP variants 64 / 256 / 1024 | Image worker | `baldosa-public/i/{image_id}/…` | Bucket |
| Accent colour | Image worker | `images.accent_color` | Published chunk + tile documents |
| Dimensions, SHA-256, crop | Complete call / worker | `images` | — |
| Listing's effective colour | Listing save | `listings` | Published documents |

## 6. Cleanup

A daily job inside `baldosa serve` (`[media] cleanup_*`; by hand: `baldosa tiles admin media cleanup`):

- deletes `failed` images that no listing uses, and their objects, after 7 days (`failed_retention_days`);
- deletes images that no listing has referenced for 30 days (`unreferenced_retention_days`, tracked in
  `images.unreferenced_since`) with their variants, then the originals no image is made from any more;
- deletes `uploads` slots that never completed a day after they expired, with any bytes left
  (`abandoned_upload_retention_days`);
- sweeps orphans older than a day: `i/{id}/` objects without an image row, and private objects that are not
  their upload's current key;
- deletes superseded published documents ([Published content §5.2](../../tiles/docs/published-content.md#52-the-publisher-tilespublisher), step 5).

Rows are deleted before objects, so a row never points at a deleted object; the sweep catches leftovers. An image
row is only deleted if its own conditions still hold when the delete gets the row lock (`unreferenced_since` set
and old enough, or `failed`): attaching an image clears `unreferenced_since` in the same transaction, so a
concurrent attach always keeps its image (a subquery alone would see the delete's older snapshot).

### 6.1 Moderation

Withdrawing listings (`outbox::listing_hidden`, `user_suspended`, `user_deleting`) marks the pictures that no
listing on the wall still shows as `variants = withdrawn` and queues `purge_image(id)`. The publisher deletes
`i/{id}/` under the image's row lock and marks the image `purged`. Republishing a listing that is back on the wall
(`listing_unhidden`, `user_reinstated`, or any republish) makes its withdrawn pictures `live` again and re-queues
purged ones for the worker, which regenerates the same keys from the original. User deletion purges every picture
of the user. Generated pictures without an original (seed data) are never purged. CDN purge by URL arrives with
production moderation. A rental that ends is not moderation: it republishes and keeps the pictures
([Published content §5.4](../../tiles/docs/published-content.md#54-unpublishing-moderation-deletion)).

## 7. Safety

- Originals never become public; only re-encoded variants do (neutralises malformed or polyglot files, strips EXIF/GPS).
- Upload slots are per user, short-lived, bound to one key, and capped in number. The presigned `PUT` signs
  `Content-Length`, but sizes are re-checked server-side because that cannot be relied on (R2) and the slot stays
  usable after `complete`: `complete` requires `HEAD` size = `size_bytes` ≤ cap, and the worker re-checks the size
  and reads at most that many bytes (§2.4).
- Decoder limits cap dimensions and allocations; worker concurrency is bounded.
- Content moderation is manual in v1 (small trusted audience + report button + admin hide).

## 8. Storage budget

≈ 4 KB + 25 KB + 150 KB ≈ 180 KB of variants per image, plus the original (≈ 2–6 MB for a phone photo) in the
private bucket. R2's free 10 GB is shared by both buckets, so roughly 2 000 images with originals kept — plenty for
v1. If space gets tight: downscale originals to a 4096 px master on completion, or lower the original-size cap.
