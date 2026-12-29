# Design system

The look and feel of every app on `baldosa.app`: panels, sheets, forms, buttons, toasts and dialogs, and
Baldosa's wall colours: gold on night, everywhere (the palette and when to use each colour are in
[the brand guide](../../docs/baldosa-logo/README.md)). It is real [shadcn/ui](https://ui.shadcn.com) — thin borders, small
shadows, `rounded-md` controls, `text-sm` everywhere, a 3 px focus ring — on React, Radix and Tailwind
CSS v4, in the shared package **`@ehsandar/bui`** (`bui/web/`, [ADR-0020](../../docs/adr/0020-shared-bui-react-shadcn-static-web.md)).
Every app imports it; a new look is made there once.

The system has three layers, and code may only use the layer below it:

1. **Brand:** what the app's server sends in `GET /v1/ui/theme` ([BUI §7](server-driven-ui.md#7-styling-and-theming)). It is the
   same in every app: `bui::Theme::baldosa` (`bui/rust/src/theme.rs`). An app has no colour of its own.
2. **Tokens:** `bui/web/src/styles.css`: the palette, shadcn's colour roles on it, and BUI's own.
3. **Components:** `bui/web/src/components/ui/` (shadcn, copied in) and the BUI renderer
   (`bui/web/src/render/`), built only from tokens. App shells, islands and screens use components and
   tokens, and never hard-code a colour, radius, size or shadow.

## Principles

What every screen is checked against. A screen that breaks one is changed, not explained.

1. **The wall comes first.** Whoever opens Baldosa sees the tiles and nothing that asks for something. Signing in comes up when
   someone wants a tile, never before.
2. **One thing to do on a screen.** One main button, in gold, always in view. If a second thing matters as much, it is another screen.
3. **Show the picture, not a description of it.** The tile on the wall, the crop, the icon. Words only where a picture cannot say it.
4. **Say it once.** No title that repeats the button, no help text for what is obvious, no heading over a single thing.
5. **One box deep.** A card never sits in a card. Related things are held together by the space around them, not by a border.
6. **Space has three steps:** 8 px inside a thing, 16 px between things, 24 px between groups. Anything else is a mistake.
7. **Three sizes of text:** a title, the text, and a quiet small one. Weight and colour do the rest.
8. **Made for a thumb.** Everything to press is at least 44 px high and in the lower half of a phone's screen where it can be.
9. **Ask late, ask little.** Only what the next step needs. Everything optional is behind "More", closed.
10. **End where people wanted to be.** After a job is done, show its result, not a list or a receipt.

## 1. Brand

| Input | Becomes | Used for |
|---|---|---|
| `accent_dark` (`#D4B26A`, gold) | `--brand` | Links, the avatar, progress, focus of a drop zone. |
| `accent` (`#7A5F24`, a darker gold) | `--brand-light` | The same on paper (documents) and in light clients, where gold is too pale to read. |
| `corner_radius_dp` | `--radius` (0–32 px) | Every radius (`--radius-sm` … `--radius-xl` derive from it). |

`themeCss` / `useThemeStyle` apply it; values that are not a `#RRGGBB` colour or an integer never reach
CSS. Primary actions are gold with night text; one per screen. Baldosa stores the last theme in `localStorage`
so the next start renders with it at once.

**Dark only** (since 2026-12-28): there is no light theme, whatever the system says. The one light surface is a
document drawn as paper.

**Type:** Inter for everything people read or press, Cormorant Garamond SemiBold (`font-display`, 32 px) for the BUI
text style `title` and nothing smaller. Numbers that matter, such as amounts of coins, stay in Inter: Cormorant's zero
reads as an "o". Both fonts come with the build (`@fontsource*`); identity's pages and the landing page, which have no
build, use the two files in `landing/fonts/`.

## 2. Tokens

CSS custom properties named as in shadcn, so they read the same as its docs, mapped into Tailwind with
`@theme inline`. The `dark:` variant always applies, except inside a document drawn as paper.

| Group | Tokens |
|---|---|
| Palette (used by the roles only) | `--night`, `--empty-tile`, `--glow`, `--gold-dim`, `--gold`, `--gold-bright`, `--cream`, `--rose` |
| shadcn colour roles | `--background`, `--foreground`, `--card`, `--popover`, `--primary`, `--secondary`, `--muted`, `--accent`, `--destructive`, `--border`, `--input`, `--ring`, `--sidebar*` (each with `-foreground` where shadcn has one) |
| BUI roles | `--brand`, `--success`, `--warning`, `--info` |
| Shape | `--radius` (from the brand) and Tailwind's `rounded-*` derived from it |
| App roles | Baldosa: `--wall` (night, behind the tiles), in its own `main.css` |

BUI's semantic tokens map onto classes in one file, `bui/web/src/render/styles.ts`: text styles
`title/headline/body/callout/caption/mono` → `display/lg/sm/sm/xs/mono`; tones `neutral/info/positive/warning/danger`
→ secondary / info / success / warning / destructive (text, badges, alerts, toasts, checkboxes); button
styles `primary/secondary/destructive/plain` → shadcn's `default/outline/destructive/ghost` (the BUI style
stays on the element as `data-style`); stack spacing `none…xl` → `gap-0…gap-8`.

## 3. Components

shadcn components are added with `pnpm -C bui/web ui:add <name>` and imported with relative paths. The
renderer maps BUI onto them: `row` / `list` → Item (a checkbox row's box beside its button, never inside),
`section` → a muted heading over a bordered card, `empty_state` → Empty, `banner` → Alert, `choice` →
ToggleGroup (segmented) / RadioGroup cards (list) / Select (menu), `toggle` → Switch, `menu` → DropdownMenu,
confirmations → AlertDialog, toasts → Sonner (at the top: at the bottom they lie over a sheet's main button). `progress` is drawn from tokens (its tone, or `--brand`, over the
same colour at 20 %). The shared app shell adds a sidebar (wide) or top bar, whose app icon and name lead to all apps (`/apps/`), and
bottom nav (narrow), sheets (right ≥ 900 px, bottom below) and full-screen dialogs. Inside a section's box, rows, lists
and empty states draw no box of their own (`InBox`).

**Bottom sheets** behave as on iOS, in every app (`components/ui/sheet.tsx`, `hooks/use-sheet-drag.ts`): they slide in and out
(`sheetMotion`), follow the finger by the bar at the top or by their content when it is at its top, and settle at the nearest height or
close, also when thrown. The screen's header stays at the top, blurred, and the content scrolls beneath it: put what scrolls in an element with
`data-sheet-scroll`. A sheet that is closed is seen leaving (`hooks/use-closing.ts`). Nothing moves for people who asked for less motion.

Rules:

- A new look is a new variant in `bui/web`, never a local override in an app.
- Content in panels sits in cards and outlined lists; a form inside a section is not boxed again.
- Tiles stay square-cornered wherever they appear (tile preview, crop preview), as on the wall.
- Every interactive element has a visible focus ring; controls grow to 44 px under `pointer: coarse`.
- Everything clickable shows the pointer cursor, disabled controls `not-allowed`. This is one base rule in
  `bui/web/src/styles.css` (buttons, links, tabs, menu items, options, checkboxes, switches, `summary`…), so
  apps and new components get it for free. Never write `cursor-default` on something clickable, and put click
  handlers on a `button` or link, not a `div`: `bui/web/src/cursor.test.ts` fails on both, across every app.
  A different cursor on purpose (the wall's grab, the colour field's crosshair) is a utility class.
- The site is one installable web app: every app's `index.html` links the shared icons and
  `/manifest.webmanifest` from `landing/` (see its README). The brand is [`docs/baldosa-logo/`](../../docs/baldosa-logo/README.md);
  the shell shows its symbol with `BrandMark` (`bui/web/src/shell/brand.tsx`), or the app's own icon (`icon` of `createApp`, from
  `landing/icons/app/`).
- BUI's icons are Baldosa's own drawings (`BuiIcon`, `bui/web/src/render/baldosa-icons.tsx`, a copy from `docs/baldosa-logo/icons/`), in our own
  components too. Lucide stays only where Baldosa has no drawing, and inside shadcn's components. The small lit tile is bright gold,
  and the colour of the text on paper and on buttons (`--icon-lit`).

## 4. The wall

The wall uses the same palette, so the wall and the panels read as one surface
(`tiles/clients/web/src/grid/renderer.ts`): the wall and grid lines are night `#0B1310` (`--wall`), empty tiles
`#151F1A` (half way to "empty tile", so the pictures stand out), an empty tile lifts as glow `#3A3A29`, and the selected
tile has a bright gold outline. Tile shape, lift and LOD are specified in [Grid & rendering](../../tiles/docs/grid-and-rendering.md).

## 5. Showcase

`just gallery` (`bui/web`, port 5180) renders every BUI conformance fixture with the current components and
tokens. Baldosa's development build also answers `/dev/gallery` with the fixtures, through its own shell.
Check a document drawn as paper too after changing the system.

## 6. Baldosa's chrome

Baldosa keeps the wall under everything, so it has its own shell built from the package's pieces
(`tiles/clients/web/src/shell/`): a **dock** centred at the bottom — Wall, My tiles, Wallet and Profile (the
member's initials), for people who are signed in; visitors see only the wall and the logo — and a **panel** over the wall: a side panel at
≥ 900 px, a bottom sheet with medium / large detents below (drag the handle, or scroll up to open it fully),
a full layer for `root` and `full_screen` screens. The panel is not modal: the wall can be moved beside it.
Beside a side panel a tap on a tile opens that one; beside a bottom sheet a tap on the wall closes the sheet.
On narrow screens the dock steps aside while a bottom sheet is open; on wide screens it centres in the space
left of the side panel. Wall URLs (`/@x,y…`) keep only the shell's own query parameters (`fixture`,
`bench`), never a screen's.
