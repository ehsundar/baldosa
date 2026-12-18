# Native islands

Web-native components embedded in BUI screens, all declared in `Baldosa-Islands`
(`sign_in,tile_preview,image_upload,colour_picker`). See
[Server-driven UI](../../../../../bui/docs/server-driven-ui.md) and
[Media pipeline](../../../../../media/docs/media-pipeline.md).

| Island          | File                            | Notes                                                                                                              |
| --------------- | ------------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| `sign_in`       | `sign-in.ts`                    | Google Identity Services, plus the dev sign-in form when `features.dev_auth` is on                                 |
| `tile_preview`  | `tile-preview.ts`               | DOM layers (accent under the square picture); `live` follows the form's islands and `title`                        |
| `image_upload`  | `image-upload.ts`, `media/`     | Pick / drop / paste → checks → square crop → presigned `PUT` → complete → poll; reorder, remove, re-crop / replace |
| `colour_picker` | `colour-picker.ts`, `colour.ts` | Hex field, suggested swatches (picture accents), saturation/value area and hue slider; writes `#RRGGBB`            |

`media/`:

- `api.ts` — the only place that knows the media endpoints and their JSON (`MediaApi` adapter).
- `put.ts` — the XHR `PUT` with progress and cancellation.
- `job.ts` — the upload state machine (retry resumes the failed step; polling per docs/08).
- `crop.ts` — crop maths in source pixels; `crop-dialog.ts` — the crop UI.
- `validate.ts` — file and dimension checks against `[limits.images]`; `decode.ts` — decoding,
  downscaling and thumbnails.

`form-link.ts` lets islands of one form follow each other (tile picture, accents, colour). In fixture
mode (`?fixture=N`) the media endpoints are served by `src/dev/fake-media.ts`.
