# 08 · Media pipeline

**Summary.** Clients upload **originals directly to a private R2 bucket** with a presigned URL, then
submit a **square crop** chosen in the client's crop UI. A server **image worker** validates the
original, crops it, makes three WebP variants, computes the accent colour, and **writes the variants to
the public bucket**. All of this happens **once**, when the image is submitted — readers only ever fetch
finished files. Every image is square; a listing's **first image is its tile**, the rest are detail
images. Decision: [ADR-0012](adr/0012-direct-private-uploads-and-async-processing.md). Caps:
[14 · Limits](14-limits.md).

---

## 1. Buckets

| Bucket | Access | Prefixes | Lifecycle |
|---|---|---|---|
| `baldosa-private` | Private; API token only; presigned `PUT` for clients | `incoming/{upload_id}` · `originals/{upload_id}` | `incoming/` deleted after 1 day; `originals/` deleted by cleanup job 30 days after last reference |
| `baldosa-public` | Public via `baldosa-cdn.ehsandar.dev` | `i/{image_id}/{64,256,1024}.webp` (+ published documents, see [13](13-published-content.md)) | Deleted by cleanup job 30 days after last reference, or immediately on moderation |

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
    A->>P: HEAD incoming/{upload_id} → real size ≤ cap?
    A->>A: insert images row (status processing)
    A-->>C: 202 {image_id, status: processing}
    W->>P: GET incoming/{upload_id}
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
| Validate | Magic bytes are JPEG / PNG / WebP; size and dimensions within [caps](14-limits.md); decoder `image::Limits` set |
| Orient | Apply EXIF orientation, then **drop all metadata** |
| Crop | Validate: square, `size ≥` minimum side, fully inside the image; otherwise fail with a clear reason. No crop → centre square |
| Resize | Lanczos3 to 64, 256, 1024 px (never upscale: a 700 px crop yields 64, 256 and a 700 px "1024" variant) |
| Encode | WebP lossy, quality ≈ 80 (64 px: ≈ 85) |
| Colour | Accent colour from the cropped square (§4) |
| Publish | `PUT` variants to `baldosa-public/i/{image_id}/` with `Cache-Control: public, max-age=31536000, immutable` |
| Finish | Move original to `originals/`, store `accent_color`, dimensions, SHA-256; status `ready` (or `failed` + reason) |

Failures are shown to the user in the editor ("This file isn't a supported image", "Crop is too small").

## 3. Listing images

- A listing has an **ordered list of images**: **position 0 = tile image**, positions 1…N = detail images
  (N capped, see [limits](14-limits.md)).
- All are square and use the same three variants. The tile uses 64/256/1024 by zoom level
  ([grid §6](03-grid-and-rendering.md#6-level-of-detail-lod)); the detail sheet uses 1024 for the large view and 256 for thumbnails.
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

A daily job:

- deletes `failed` images and their objects after 7 days;
- deletes variants and originals of images not referenced by any listing for 30 days;
- deletes `uploads` rows that never completed (the bucket lifecycle rule has already removed the bytes).

Moderation and user deletion remove objects immediately and purge the CDN cache
([Published content §5.4](13-published-content.md#54-unpublishing-moderation-deletion)).

## 7. Safety

- Originals never become public; only re-encoded variants do (neutralises malformed or polyglot files, strips EXIF/GPS).
- Upload slots are per user, short-lived, bound to one key, and capped in number; sizes are re-checked server-side
  because a presigned `PUT` cannot reliably enforce size on R2.
- Decoder limits cap dimensions and allocations; worker concurrency is bounded.
- Content moderation is manual in v1 (small trusted audience + report button + admin hide).

## 8. Storage budget

≈ 4 KB + 25 KB + 150 KB ≈ 180 KB of variants per image, plus the original (≈ 2–6 MB for a phone photo) in the
private bucket. R2's free 10 GB is shared by both buckets, so roughly 2 000 images with originals kept — plenty for
v1. If space gets tight: downscale originals to a 4096 px master on completion, or lower the original-size cap.
