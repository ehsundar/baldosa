# Baldosa brand

A wall of small tiles at night. Most are empty, a few are lit, and one glows because someone has just moved in.
The symbol is a "b" built from those tiles.

<img src="guide/brand-basics.png" alt="The idea, the type, the space around the logo and the rules" width="720">

## What is where

| Folder | What is in it |
|---|---|
| [`logo/`](logo/) | The logo with its name, the symbol alone, the app icon |
| [`web/`](web/) | Favicons, home screen icons and the web manifest |
| [`colour/`](colour/) | The nine colours as CSS variables |
| [`icons/app/`](icons/app/) | 24 app icons as SVG, and as 124 px PNG in `png/` |
| [`icons/small/`](icons/small/) | 54 icons for page content, as SVG |
| [`splash/`](splash/) | Three splash screens, 480 × 480, SVG and PNG |
| [`animation/`](animation/) | The one-second boot animation |
| [`guide/`](guide/) | The brand on five pictures, to look at or send to someone |

Change a file here first, then copy it to where it is used.

## Logo

| Use | File |
|---|---|
| Header on a dark page | `logo/logo-on-dark.svg` |
| Header on a light page | `logo/logo-on-light.svg` |
| Symbol alone, on dark | `logo/mark.svg` |
| App icon with round corners | `logo/icon.svg` |
| App stores, which round the corners themselves | `logo/icon-1024.png` |
| Below 48 px | `web/favicon.svg`, redrawn without the dark tiles |

- Keep one stem tile and its gap free on every side.
- Do not show the logo with its name less than 24 px high. Use the symbol instead.
- Do not recolour, tilt or stretch it, or add a shadow.
- Do not put the gold symbol straight on a light page. Gold on white is too faint.

The name is outlines in the SVGs, so no font is needed.

## Website

Copy everything in `web/` to the root of the site, then add this to `<head>`:

```html
<link rel="icon" href="/favicon.ico" sizes="32x32">
<link rel="icon" href="/favicon.svg" type="image/svg+xml">
<link rel="apple-touch-icon" href="/apple-touch-icon.png">
<link rel="manifest" href="/site.webmanifest">
<meta name="theme-color" content="#0B1310">
```

If the site already has a web manifest, copy only its `icons` list across.

## Colour

| Name | Hex | RGB565 | Use |
|---|---|---|---|
| Night | `#0B1310` | `0x0882` | Page and screen background |
| Empty tile | `#1F2A24` | `0x1944` | Cards, panels, unlit tiles |
| Glow | `#3A3A29` | `0x39C5` | Hover and selected surfaces |
| Dim gold | `#8A7A4E` | `0x8BC9` | Borders, lines, inactive icons |
| Gold | `#D4B26A` | `0xD58D` | Links, small lit tiles, main buttons |
| Bright gold | `#E3C47E` | `0xE62F` | The one brightest thing, headings |
| Cream | `#ECE4D0` | `0xEF3A` | Text |
| Rose | `#C4887A` | `0xC44F` | A tiny warm accent |
| Slate | `#6F7A70` | `0x6BCE` | A tiny cool accent, dividers |

- Mostly dark, a little gold, and one bright thing per screen.
- On cream or white, write in night. Gold is too pale to read there.
- Slate on night is too faint for small text.

The apps add steps between these for surfaces, quiet text and a lighter rose (`#D99C8E`) that small text can be written in: they are in
`bui/web/src/styles.css` ([design system](../../bui/docs/design-system.md)).

[All colours and their contrast](guide/colours.png)

## Type

- **Cormorant Garamond SemiBold**: the name, and headings of 32 px and up.
- **Inter** Regular, Medium and SemiBold: everything people read or press.

Both are free under the SIL Open Font License.

## Icons

**App icons** are flat, on a 124 px square with a grid of 3 × 3 tiles. The SVGs have square corners: the device cuts
them, and on the web `border-radius: 22%` does. [How to draw another one](guide/app-icons.png)

- On the device: `home`, `settings`, `store`, `timer`, `counter`, `todos`, `battleship`, `pomodoro`, `hello`, `sensors`
- On the web: `tiles`, `blog`, `wallet`, `messages`, `account`, `admin`, `devices`
- For apps that do not exist yet: `voice`, `music`, `clock`, `weather`, `calendar`, `photos`, `dice`

**Small icons** are 24 px with lines of 2, in the colour of the text. They have the names of BUI, plus `bell`, `play`,
`pause`, `minus`, `sound` and `brightness`. [All of them](guide/small-icons.png)

- `icons/baldosa-icons.tsx`: the same as one React component. `--icon-lit: #E3C47E` makes the small tile gold on dark pages.
- `icons/baldosa-icons.ttf`: the same as a font for the device, with the codes of the Phosphor icons they replace.

## Splash screen and animation

`splash/moved-in` is the main one. `close-up` and `wraparound` are alternatives.

<img src="animation/boot.gif" alt="Tiles pop up, a gold tile slides in and grows, and the name rises" width="240">

`animation/boot.gif` shows the intro and one idle loop, and `frames/` a still every 100 ms.
[What moves when](guide/boot-animation.png)

`animation/reference/` is the original drawing code in plain C. The device runs its own version, in
[`mosaic/device/os/main/splash.c`](../../mosaic/device/os/main/splash.c).
