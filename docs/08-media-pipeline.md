# 08 · Media pipeline

**Summary.** All image work happens **once, at upload time**, never on read. Pictures are uploaded to
the API, validated, decoded, re-encoded to WebP in three sizes, and written to the public R2 bucket under
immutable keys. The accent colour (and image dimensions) are computed in the same step and stored in the
database, from where the publisher copies them into the published chunk and tile documents. Readers fetch
finished files from `baldosa-cdn.ehsandar.dev` with year-long caching — the API is never involved
([ADR-0011](adr/0011-bucket-first-public-reads.md), [Published content](13-published-content.md)).

---

## 1. Flow

```mermaid
flowchart LR
    U[Client] -- multipart POST /v1/media<br/>≤ 8 MB --> A[API]
    A --> V{validate<br/>magic bytes, size,<br/>dimensions ≤ 8000²}
    V -- bad --> E[415 / 413]
    V -- ok --> D[decode<br/>JPEG/PNG/WebP/HEIC*]
    D --> O[apply EXIF orientation<br/>drop all metadata]
    O --> C[centre-crop to square]
    C --> R[resize → 64, 256, 1024]
    R --> W[encode WebP q≈80]
    C --> K[accent colour]
    W --> S[(R2: i/{image_id}/{size}.webp)]
    K --> DB[(images row)]
    S --> OK[201 {image_id, accent_color}]
```

\* HEIC (iPhone photos) needs `libheif` on the server. Instead, the iOS `image_upload` island converts to JPEG
with ImageIO before upload (and the web island re-encodes via `<canvas>` when needed). Default: convert on the client.

## 2. Why upload through the API

At hobby scale, a direct-to-R2 presigned upload saves little and adds a second confirmation step plus a
window where unvalidated bytes sit in the bucket. Uploading through the API keeps one code path; the
8 MB limit keeps memory bounded. Image work runs in `tokio::task::spawn_blocking` with a semaphore
(e.g. 2 concurrent jobs) so it never starves the request workers.

> Cloudflare's proxy limits request bodies to 100 MB on the free plan — far above our 8 MB limit.

## 3. Crop policy

Tiles are square. The **cover** image is centre-cropped to a square in v1; **gallery** images (up to 4 extra per listing)
keep their aspect ratio, with the longest side resized to 64 / 256 / 1024. v1.x: let the user choose the crop on the client and send
the crop rectangle along with the upload.

## 4. Accent colour (computed once, at upload)

1. Downscale the cropped image to 32 × 32.
2. Convert pixels to OKLab, ignore near-transparent pixels.
3. k-means with k = 4 (deterministic seed); choose the largest cluster, nudging towards the most
   saturated cluster if the largest is near-grey.
4. Return `#RRGGBB`.

The renter can override the colour in the listing editor; the override is stored on the listing, the
computed value stays on the image.

## 5. What is computed once and where it goes

| Artefact | Computed | Stored in | Read by clients from |
|---|---|---|---|
| WebP variants 64 / 256 / 1024 | Upload | R2 `i/{image_id}/…` | Bucket |
| Accent colour | Upload | `images.accent_color` (DB) | Published chunk + tile documents in the bucket |
| Width / height / SHA-256 | Upload | `images` (DB) | — |
| Listing's effective colour (override or image's) | Listing save | `listings` (DB) | Published documents |

## 6. R2 layout (images part of `baldosa-public`)

| Key | Content | Cache |
|---|---|---|
| `i/{image_id}/64.webp` | Thumbnail (L1) | `public, max-age=31536000, immutable` |
| `i/{image_id}/256.webp` | Medium (L2) | same |
| `i/{image_id}/1024.webp` | Large (L3), detail sheet and gallery | same |

- `image_id` is a UUIDv7, so URLs never change meaning. They are only purged when moderation or deletion removes an image.
- Original uploads are **not** stored (privacy and space). The 1024 px variant is the master.
- Images no longer referenced by any listing for 30 days are deleted by a weekly cleanup job.
- Budget: ≈ 4 KB + 25 KB + 150 KB ≈ 180 KB per image → ~55 000 images in R2's free 10 GB.

## 7. Safety

- Re-encoding neutralises malformed or polyglot files and strips GPS/EXIF data.
- Decoder limits (`image::Limits`) cap dimensions and allocation.
- Content moderation is manual in v1 (small trusted audience + report button + admin hide).
