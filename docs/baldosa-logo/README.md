# Baldosa logo

Copy everything in `web/` to the root of the site, then add this to `<head>`:

```html
<link rel="icon" href="/favicon.ico" sizes="32x32">
<link rel="icon" href="/favicon.svg" type="image/svg+xml">
<link rel="apple-touch-icon" href="/apple-touch-icon.png">
<link rel="manifest" href="/site.webmanifest">
<meta name="theme-color" content="#0B1310">
```

If the site already has a web manifest, copy only its `icons` list across.

## `logo/`

- `logo-on-dark.svg`, `logo-on-light.svg`: symbol and name, for the site header. The name is outlines, so no font is needed.
- `mark.svg`: the symbol alone, transparent, for dark backgrounds.
- `icon.svg`: the app icon with rounded corners.
- `icon-1024.png`: square, for app stores, which round the corners themselves.

Below 48 px, use the favicon files. They are redrawn for small sizes, without the dark tiles.
