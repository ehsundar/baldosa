# 15. Design system

**Every app: `@ehsandar/bui`** ([ADR-0020](adr/0020-shared-bui-react-shadcn-static-web.md)). The shared web package
(`bui/web/`) is real [shadcn/ui](https://ui.shadcn.com) on React, Radix and Tailwind CSS v4, built statically with Vite:

- **Tokens:** `bui/web/src/styles.css`, shadcn's `neutral` theme (light, and dark following the system) plus BUI's roles
  `--brand`, `--success`, `--warning`, `--info`. The server theme (`GET /v1/ui/theme`) sets `--brand` and `--radius`.
- **Components:** `bui/web/src/components/ui/`, copied from shadcn (`pnpm -C bui/web ui:add <name>`) and imported with
  relative paths. A new look is a new variant there.
- **BUI → shadcn:** `bui/web/src/render/styles.ts` is the one map from BUI's semantic tokens to classes: text styles
  `title/headline/body/callout/caption/mono`, tones (text, badge, alert, toast), button styles
  `primary/secondary/destructive/plain` → `default/outline/destructive/ghost`. `row`/`list` are shadcn Items,
  `section` a muted heading over a bordered card, `empty_state` Empty, `banner` Alert, `choice` ToggleGroup
  (segmented) / RadioGroup cards (list) / Select (menu), `toggle` Switch, confirmations AlertDialog, toasts Sonner,
  sheets Sheet (right ≥ 900 px, bottom below), full-screen screens Dialog.
- **Shell chrome:** a sidebar with the app's nav and the account menu on wide screens; a top bar and a bottom nav
  on narrow ones.
- **Showcase:** `just gallery` renders every conformance fixture.

The rest of this document describes **Baldosa's Lit library**, in use until Baldosa's web client moves to
`@ehsandar/bui`.

The look and feel of everything around the wall: panels, sheets, forms, buttons, toasts and dialogs,
plus the wall's own neutral colours. Baldosa follows the design language of
[shadcn/ui](https://ui.shadcn.com) — neutral greys, thin borders, small shadows, `rounded-md` controls,
`text-sm` everywhere, a 3 px focus ring — rebuilt for Lit as an in-repo component library
([ADR-0015](adr/0015-shadcn-design-language-lit-component-library.md)). No React and no Tailwind:
shadcn's tokens and component recipes are reproduced as CSS custom properties and CSS modules.

The system has three layers, and code may only use the layer below it:

1. **Brand:** the inputs the server sends in `GET /v1/ui/theme`
   ([BUI §7](12-server-driven-ui.md#7-styling-and-theming)): the brand colour and the corner radius.
2. **Tokens:** shadcn's colour roles and Tailwind v4's scales, plus a few Baldosa roles.
3. **Components:** the component library in `baldosa/clients/web/src/ui/`, built only from tokens. Screens,
   the BUI renderer, the shell and the islands use components and tokens, and never hard-code a
   colour, radius, size or shadow.

The BUI layout (`baldosa/clients/web/src/bui/styles.ts`) maps BUI semantic tokens (`spacing: m`,
`style: headline`, `tone: danger`) onto the library. The iOS client (M5) maps the same tokens onto SwiftUI.

## 1. Brand

| Input | Default | Becomes | Used for |
|---|---|---|---|
| `accent` / `accent_dark` | cobalt `#2B4FD8` / `#8FA8FF` | `--brand` | Links, the member's avatar in the tab bar, the loading bar. |
| `corner_radius_dp` | 12 | `--radius` | Every radius (`--radius-sm` … `--radius-xl` derive from it). |

Primary actions are **neutral** (near-black in light mode, near-white in dark), as in shadcn; the brand
colour is an accent, not the colour of every button. Coins are saffron (`--coin`).

Type is the platform's system face (`ui-sans-serif, system-ui`); no web fonts are downloaded.

## 2. Tokens

CSS custom properties, unprefixed and named as in shadcn/ui so they read the same as its docs. Dark
mode follows the system.

| Group | Tokens |
|---|---|
| shadcn colour roles | `--background`, `--foreground`, `--card`, `--card-foreground`, `--popover`, `--popover-foreground`, `--primary`, `--primary-foreground`, `--secondary`, `--secondary-foreground`, `--muted`, `--muted-foreground`, `--accent`, `--accent-foreground`, `--destructive`, `--destructive-foreground`, `--border`, `--input`, `--ring`, `--overlay` (the `neutral` base colour, OKLCH) |
| Baldosa roles | `--brand`, `--brand-foreground`, `--coin`, `--success`, `--warning`, `--info`, `--wall` (zinc-950, behind the tiles) |
| Shape | `--radius` (from the brand), `--radius-sm` (−4 px), `--radius-md` (−2 px), `--radius-lg`, `--radius-xl` (+4 px), `--radius-full` |
| Space | `--spacing` (0.25 rem, Tailwind v4's unit); components use `calc(var(--spacing) * n)` |
| Type | `--font-sans`, `--font-mono`, `--text-xs` … `--text-2xl` (12, 14, 16, 18, 20, 24 px) |
| Shadow | `--shadow-xs`, `-sm`, `-md`, `-lg`, `-xl` (Tailwind v4) |
| Size | `--control-sm` (32 px), `--control` (36 px), `--control-lg` (40 px), `--hit` (44 px), `--panel-width`, `--tab-bar-clearance` |
| Motion | `--ease-out`, `--ease-in-out`, `--duration-fast` (150 ms), `--duration-slow` (250 ms); all motion is off under `prefers-reduced-motion` |

**Touch:** shadcn's sizes suit a mouse. Under `pointer: coarse`, `--control` grows to `--hit` (44 px)
and `--control-lg` to 48 px, and the switch grows with them, so every touch target stays at least 44 px.

BUI semantic tokens map onto them: spacing `none/xs/s/m/l/xl` → `--spacing` × 0/1/2/3/5/8; text styles
`title/headline/body/callout/caption` → `2xl/lg/sm/sm/xs` (title and headline semibold, tight tracking);
tones → `--success`, `--warning`, `--destructive`, `--muted-foreground`.

## 3. Components

`baldosa/clients/web/src/ui/` — one module per component: its CSS and, where it has variants, a class builder
in the style of shadcn's `cva` (`buttonVariants`, `badgeVariants`, from `cn.ts`'s `variants()`). Markup
stays plain semantic HTML in the light DOM of whoever renders it, so inputs are real form controls.
A shadow root adopts `ui` (tokens + every component) from `ui/index.ts`.

| Module | shadcn counterpart | Classes / API |
|---|---|---|
| `button.ts` | Button | `buttonVariants({ variant, size })` → `.btn` + `default` / `secondary` / `outline` / `ghost` / `destructive` / `link`, sizes `default` / `sm` / `lg` / `icon` |
| `badge.ts` | Badge | `badgeVariants({ variant })` → `default` / `secondary` / `destructive` / `outline` + soft `info` / `success` / `warning` |
| `card.ts` | Card | `.card`, `.card-header`, `.card-title`, `.card-description`, `.card-content`, `.card-footer`; `.card.interactive` |
| `field.ts` | Label, Input, Textarea, Select, Field | `.field`, `.label`, `.input` (on `input` / `textarea` / `select`), `.field-description`, `.field-error`, `aria-invalid` |
| `choice.ts` | RadioGroup (choice cards), Tabs list, Switch | `.choice .option` cards, `.choice.segmented`, `input.switch[role=switch]` |
| `list.ts` | Item (outlined group) | `ul.list > li > .row` with `.leading` / `.icon-box` / `.thumb`, `.row-text`, `.trailing`, `.row-mark`; `.row.interactive` |
| `alert.ts` | Alert | `.alert` + `.alert-info` / `-success` / `-warning` / `-destructive`, leading `.icon`, `.alert-title`, `.alert-description` |
| `overlay.ts` | Sonner, Dialog, Sheet / Drawer | `.toast` + tones; `dialog.dialog` with `.dialog-header`, `-title`, `-description`, `-footer`; `.sheet` + `.sheet-right` / `.sheet-bottom` (with `.sheet-handle`) / `.sheet-full` |
| `display.ts` | Separator, Skeleton, Spinner, Progress, Avatar | `.separator`, `.skeleton`, `.spinner`, `.progress-bar`, `.avatar` (small / medium / large), `.swatch`, `.image` |
| `dock.ts` | (Tabs as bottom navigation) | `.dock`, `.dock-item` with `aria-current="page"`, `.dock-avatar` |
| `index.ts` | — | `ui`, `tokens`, `cn`, `variants`, and the tone map: `BADGE_TONE`, `toneClass()`, `TONE_ICON` |

BUI → library: button styles `primary/secondary/destructive/plain` → `default/outline/destructive/ghost`
(the BUI style stays on the element as `data-style`); tones `neutral/info/positive/warning/danger` →
`secondary/info/success/warning/destructive`; `banner` → alert with the tone's icon; `section` → a muted
heading over a card; `empty_state` → shadcn's Empty (dashed outline, icon in a muted square).

Rules:

- A new look is a new variant in `ui/`, never a local override in a screen or shell component.
- Panels are edge-attached sheets (`--background`, a border on the inner edge, `--shadow-lg`); content
  in them sits in cards and outlined lists. A form inside a section is not boxed again.
- Tiles stay square-cornered wherever they appear in the UI (tile preview, crop preview), as on the wall.
- Every interactive element has a visible `:focus-visible` ring and is at least 44 px on touch screens.

## 4. The wall

The wall uses the same neutral (zinc) palette so the wall and the panels read as one surface
(`baldosa/clients/web/src/grid/renderer.ts`): the wall and grid lines are zinc-950 `#09090B` (`--wall`), empty
tiles zinc-900 `#18181B`, an empty tile lifts as zinc-800 `#27272A`, and the selected tile has a
near-white (zinc-200) outline. Tile shape, lift and LOD are specified in
[Grid & rendering](03-grid-and-rendering.md).

## 5. Showcase

`/dev/gallery` (development builds) renders every BUI conformance fixture, so it shows every component in
every state with the current tokens. Check it in light and dark mode after changing the design system.

## 6. App chrome

The web shell's only chrome over the wall is the **tab bar** (the dock), centred at the bottom on every
screen size: Wall, My tiles, Wallet and Profile (the member's initials) when signed in; Wall and Sign in
otherwise. A tab opens its screen as the only open screen; Wall closes everything. On narrow screens it
steps aside while a bottom sheet is open; on wide screens it centres in the space left of the side panel.
Wall URLs (`/@x,y…`) keep only the shell's own query parameters (`fixture`, `bench`), never a screen's.
