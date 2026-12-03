# 15. Design system

The look and feel of everything around the wall: the panels, sheets, forms, buttons, toasts and dialogs.
The wall itself (tiles, grout, LOD) is specified in [Grid & rendering](03-grid-and-rendering.md) and is
not part of this system.

The design system has three layers, and code may only use the layer below it:

1. **Brand:** the palette and the brand inputs the server sends in `GET /v1/ui/theme`
   ([BUI §7](12-server-driven-ui.md#7-styling-and-theming)).
2. **Tokens:** named roles (colour, shape, space, type, elevation, motion) derived from the brand.
3. **Components:** buttons, fields, choices, lists, surfaces, feedback, dialogs, media. They are built
   only from tokens. Screens, the BUI renderer and the shell use components and tokens, and never
   hard-code a colour, radius, size or shadow.

On the web the layers live in `clients/web/src/design/` (`tokens.ts`, `components.ts`). The BUI layout
(`clients/web/src/bui/styles.ts`) maps BUI semantic tokens (`spacing: m`, `style: headline`,
`tone: danger`) onto them. The iOS client (M5) maps the same tokens onto SwiftUI.

## 1. Brand

Baldosa is Spanish for a floor tile, so the palette comes from glazed tiles.

| Name | Light | Dark | Role |
|---|---|---|---|
| Cobalt | `#2B4FD8` | `#8FA8FF` | The accent: primary buttons, selection, focus, links. Azulejo blue. |
| Saffron | `#C98A12` | `#F0A830` | Coins: balances, prices, wallet amounts. |
| Grout | `#0B0D12` | `#0B0D12` | The wall behind the tiles, and shell controls floating over it. |
| Glaze | `#F7F8FB` | `#181A20` | The tint of glass panels. |

The server theme ships cobalt as `accent` / `accent_dark` (`THEME_VERSION` 2). A different theme from the
server changes the accent everywhere at once. Text on the accent is white in light mode and deep cobalt
(`#0B1240`) in dark mode, where the accent is light (WCAG AA).

Type: the platform's system face for body text, and its **rounded** face for titles, buttons and amounts
(`ui-rounded`, i.e. SF Pro Rounded on Apple devices, falling back to the system face elsewhere). No web
fonts are downloaded.

## 2. Tokens

All tokens are CSS custom properties prefixed `--ds-`. Dark mode follows the system.

| Group | Tokens |
|---|---|
| Brand palette | `--ds-cobalt`, `--ds-saffron`, `--ds-grout`, `--ds-glaze` |
| Colour roles | `--ds-accent`, `--ds-on-accent`, `--ds-coin`, `--ds-fg`, `--ds-fg-muted`, `--ds-fill`, `--ds-fill-strong`, `--ds-separator`, `--ds-positive`, `--ds-warning`, `--ds-danger`, `--ds-info` |
| Glass | `--ds-glass`, `--ds-glass-strong`, `--ds-glass-edge`, `--ds-glass-blur`, `--ds-scrim` |
| Elevation | `--ds-elevation-1` (controls), `-2` (floating chips, toasts), `-3` (panels) |
| Shape | `--ds-radius` (the brand `corner_radius_dp`, controls), `--ds-radius-sm`, `--ds-radius-md` (inner surfaces), `--ds-radius-lg` (panels), `--ds-radius-pill` |
| Space | `--ds-space-0` … `--ds-space-6` (0, 4, 8, 12, 16, 20, 32 px) |
| Type | `--ds-font`, `--ds-font-display`, `--ds-font-mono`, `--ds-text-xs` … `--ds-text-2xl` (13, 14, 16, 17, 20, 24 px) |
| Size | `--ds-hit` (44 px minimum touch target), `--ds-control` (48 px buttons and rows), `--ds-tab-bar-clearance` (room the tab bar takes, for toasts above it) |
| Motion | `--ds-ease`, `--ds-fast` (120 ms), `--ds-slow` (260 ms); all motion is off under `prefers-reduced-motion` |

Fills are translucent tints of the foreground rather than opaque greys, so they sit on glass without
hiding the wall.

BUI semantic tokens map onto them: spacing `none/xs/s/m/l/xl` → `--ds-space-0/1/2/3/5/6`; text styles
`title/headline/body/callout/caption` → `2xl/lg/md/sm/xs` (title and headline in the rounded face);
tones → the colour roles.

## 3. Components

| Component | Use | Variants |
|---|---|---|
| Surface | `.glass` for floating panels and sheets (translucent, blurred, `radius-lg`, edge highlight); `.fill` for inner surfaces | `.glass.strong` for dialogs |
| Button | `.btn`: a pill, at least `--ds-control` tall | `.primary` (accent, soft accent glow), `.destructive`, `.plain`; `.icon-btn` (round, 44 px); `.chip` (dark glass pill floating over the wall), `.chip.accent` (the avatar) |
| Tab bar | `.tab-bar`: the floating liquid-glass island at the bottom (deep blur with raised saturation, a top specular highlight, an inner rim, a refraction sheen); `.tab` with `aria-current="page"` sits in a lighter glass lens; `.tab-avatar` | Always dark glass, since it floats over the wall |
| Field | `.field` with a muted label, a tinted input that takes the accent border on focus, help and error text | text, email, URL, number, text area, select |
| Choice | Each option is a selectable rounded row with its detail (e.g. the price) at the end; the selected row takes an accent tint and ring | `.choice.segmented`: a pill switcher |
| Switch | `input[role='switch']` | |
| List | `.list` (a `fill` surface with inset separators), `.row` (48 px), `.interactive` rows, `.divider` | |
| Feedback | `.badge`, `.banner` (tinted by tone), `.toast` (dark glass pill with a tone dot), `.spinner`, `.skeleton`, `.progress-bar` | tones: info, positive, warning, danger |
| Dialog | `dialog.dialog.glass.strong` with `.dialog-title`, `.dialog-message`, `.dialog-actions` | the confirm dialog, the crop dialog |
| Media | `.avatar` (small, medium, large), `.thumb`, `.swatch`, `.image` | |

Rules:

- A new look is a new variant in `components.ts`, never a local override in a screen or shell component.
- Panels are the only glass layer; content inside them uses `fill` surfaces, not more glass.
- A form inside a section is not boxed again: its fields and choice rows are its surfaces.
- Tiles stay square-cornered wherever they appear (tile preview, crop preview), as on the wall.
- Every interactive element is at least `--ds-hit` and has a visible `:focus-visible` ring in the accent.

## 4. Showcase

`/dev/gallery` (development builds) renders every BUI conformance fixture, so it shows every component in
every state with the current tokens. Check it in light and dark mode after changing the design system.

## 5. App chrome

The web shell's only chrome over the wall is the **tab bar**, centred at the bottom on every screen size:
Wall, My tiles, Wallet and Profile (the member's initials) when signed in; Wall and Sign in otherwise.
A tab opens its screen as the only open screen; Wall closes everything. On narrow screens it steps aside
while a bottom sheet is open; on wide screens it centres in the space left of the side panel. Wall URLs
(`/@x,y…`) keep only the shell's own query parameters (`fixture`, `bench`), never a screen's.

