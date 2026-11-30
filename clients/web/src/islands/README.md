# Native islands

Web-native components embedded in BUI screens. Implemented: `sign_in` (Google Identity Services, plus
the dev sign-in form when `/v1/config` `features.dev_auth` is on) and `tile_preview`. `image_upload`
(square crop + presigned `PUT`) and `colour_picker` arrive in M4; until then their fallbacks render and
they are not declared in `Baldosa-Islands`. See [Server-driven UI](../../../../docs/12-server-driven-ui.md)
and [Media pipeline](../../../../docs/08-media-pipeline.md).
