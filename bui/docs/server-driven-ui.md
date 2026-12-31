# Server-driven UI (SDUI)

**Summary.** Each client is fully native (web: TypeScript + React + WebGL2; iOS: Swift +
SwiftUI + Metal; Android later: Kotlin + Compose). To avoid building every screen three times, all
screens **around** the grid are described by the server as JSON documents in our own small protocol,
**Baldosa UI (BUI)**, and each client renders them with its own native controls. The grid itself, sign-in,
and a few platform-specific pieces are hand-written **native islands**. The protocol is defined once,
in Rust, and its JSON Schema is the contract from which Swift and TypeScript types are generated. BUI
carries **data, never code**: no scripts, no expressions in v1.

Decision record: [ADR-0008](../../docs/adr/0008-own-sdui-protocol.md). Client strategy:
[ADR-0007](../../docs/adr/0007-native-clients.md).

---

## 1. Goals and non-goals

**Goals**

1. Build each product screen **once** (in Rust) and ship it to web and iOS (and Android later) without app releases.
2. Keep a **native look and feel**: SwiftUI controls on iOS, shadcn/ui (semantic HTML, Radix) on web.
3. A **small, closed vocabulary** that one person can implement on each platform in days, not months.
4. A **typed contract**: impossible to emit a document the clients cannot parse.
5. **Graceful evolution**: older clients keep working when the server adds features.

**Non-goals**

- Pixel-perfect identical rendering across platforms (we want *native*, not *identical*).
- A general-purpose UI language (no arbitrary layout maths, animations, or scripting).
- Server-driving the grid. The grid is the product's heart and stays hand-written per platform.

## 2. What is server-driven and what is native

```mermaid
flowchart TB
    subgraph native[Native shell · hand-written per platform]
        nav[App chrome<br/>tab bar / top bar / router]
        grid[Grid renderer<br/>WebGL2 · Metal]
        auth[Sign-in buttons<br/>Google, later Apple]
        picker[Image picker + crop<br/>+ upload]
        bui[BUI renderer<br/>components → native views]
        pay[Payment sheets<br/>later: IAP / Stripe / Stars]
    end

    subgraph server[Server · Rust]
        screens[Screen builders<br/>bui crate]
        actions[Action handlers]
    end

    screens -- BUI JSON --> bui
    bui -- action --> actions
    actions -- ActionResult --> bui
    bui -. embeds .-> islands[(native islands:<br/>tile_preview, image_upload,<br/>sign_in, colour_picker …)]
    islands -.-> picker
    islands -.-> auth
```

| Area | Rendered by | Why |
|---|---|---|
| Grid (pan, zoom, LOD, hit-testing) | **Native** | Performance-critical, gesture-heavy, platform GPU APIs |
| App chrome (tabs, nav bar, routing, deep links) | **Native** | Must feel native; tiny and stable |
| Sign-in | **Native island** | Platform SDKs (Google Identity Services, GoogleSignIn-iOS) |
| Image picking, cropping, uploading | **Native island** | Photo library access, HEIC handling, progress |
| Tile detail sheet | **SDUI** | Content evolves often |
| Rent / renew flow | **SDUI** | Pricing, durations, copy change often |
| Listing editor | **SDUI** (with image + colour islands) | Fields and limits change |
| Wallet (balance, passes; history and vouchers link to the store) | **SDUI** | |
| Profile, settings, sessions | **SDUI** | |
| Admin (users, grants, wallet attention, world, reports, audit) | **SDUI** | Never worth building three times |
| Announcements, onboarding, empty states | **SDUI** | Changed without releases |
| Error / maintenance / "update required" | **SDUI** with native fallback | |

## 3. How it works

```mermaid
sequenceDiagram
    autonumber
    participant U as User
    participant C as Client (native shell)
    participant CDN as baldosa-cdn (R2)
    participant A as API (Rust)

    U->>C: taps tile (3, -4) on the grid
    C->>CDN: GET l/{listing}/r{rev}.bui-1.json<br/>(listing + rev known from the chunk file)
    CDN-->>C: pre-built public tile screen (immutable)
    C->>C: render natively as a sheet
    C->>A: GET /v1/ui/screens/tile/3/-4/actions<br/>Baldosa-UI: 1.0 · Baldosa-Client: ios/1.0.0
    A-->>C: viewer-specific buttons (Rent / Edit / Report…)
    C->>C: merge buttons into the sheet
    U->>C: taps "Buy" (30 days)
    C->>A: POST /v1/ui/actions/rental.create<br/>{x:3, y:-4, days:30} + Idempotency-Key
    A-->>C: ActionResult {toast, invalidate:[tile:3:-4, wallet], navigate: listing editor}
    C->>C: show toast, refresh grid chunk + wallet,<br/>push listing editor screen
```

Public, viewer-independent screens (the tile sheet) are **pre-built by the publisher and read from the
bucket**; personalised screens and parts come from the API
([Published content §4](../../tiles/docs/published-content.md#4-server-driven-ui-on-static-files)). A *part* such as
`/tile/{x}/{y}/actions` is an ordinary screen document: the client appends its `toolbar` items to the
sheet's toolbar and its `body` to the sheet's body, replaces the sheet's `footer` with its `footer`, adds its
`refresh.keys`, and ignores its presentation. On a tile without an ad the part's `body`, if it has one
("This tile is taken"), replaces the client's own "This tile is free".

Key principle: **a screen response contains both layout and data.** There is no separate "fetch the
data, then render it" step on the client for SDUI screens. The server decides what to show.

## 4. Document model

### 4.1 Screen envelope

```json
{
  "bui": "1.0",
  "id": "tile",
  "route": "/tile/3/-4",
  "title": "Ehsan's bakery",
  "presentation": "sheet",
  "detents": ["medium", "large"],
  "refresh": { "on_appear": true, "keys": ["tile:3:-4"] },
  "toolbar": [
    { "type": "icon_button", "icon": "share", "label": "Share",
      "action": { "type": "share", "url": "https://baldosa.app/tiles/@3,-4" } }
  ],
  "body": [ /* components */ ],
  "footer": [ /* sticky components, e.g. primary button */ ]
}
```

| Field | Meaning |
|---|---|
| `bui` | Protocol version the document was built for |
| `id` | Stable screen identifier (analytics, tests, client overrides) |
| `route` | Canonical route; used for deep links, history, and re-fetching |
| `presentation` | `push` · `sheet` · `full_screen` · `replace` · `root` |
| `detents` | For sheets: `medium` / `large` (iOS detents; web uses side panel ≥ 900 px, bottom sheet below) |
| `refresh.on_appear` | Re-fetch (stale-while-revalidate) every time the screen appears |
| `refresh.keys` | Invalidation keys this screen depends on (see §8) |
| `toolbar`, `body`, `footer` | Component trees |
| `document` | BUI 1.3: the screen prints as a document, `{paper, look, file_name}` (see below) |

A screen without a `title` whose first body component is a `text` with style `title` shows that text in the title bar's place, large
("You're on the wall"): for the few moments that are not a place with a name. Clients that do not do this show it as the first line.

Only `bui`, `id`, `route` and `presentation` are required. Throughout BUI, optional props are omitted when
unset, `false` booleans and empty lists are omitted, and enum props that have a default are always written.

**`document` (BUI 1.3).** `paper` is `a4`; `look` is `screen` (default: looks like any screen, only printing
changes) or `paper` (drawn on screen as the printed sheet: white, the paper's width, light colours whatever the
theme); `file_name` (plain text, ≤ 120 characters) is offered as the name of a saved PDF. While such a screen is
shown, printing shows only its **body**: no navigation, title bar, toolbar, footer, sheets or toasts; light
colours; `@page { size: A4; margin: 14mm 16mm }`; rows (`hstack`s), cards and list items are kept on one page
and headings with what follows; links print as their text. The web client marks `<html>` with
`data-bui-document` and `data-bui-look`, the screen's body `data-bui-sheet`, the shell's chrome
`data-bui-chrome` (`@ehsandar/bui`'s `styles.css`), and swaps `document.title` for `file_name` between
`beforeprint` and `afterprint`. The browser's own header and footer (address, date, page numbers) are the
reader's choice in the print dialog. Clients below 1.3 never get `document`; iOS ignores it until it can print.

The same schema also defines the other top-level documents: `ActionResult` (§4.4) and `Theme` (§7). The
schema's root is `BuiDocument = Screen | ActionResult | Theme`.

### 4.2 Components

Every component is a JSON object with a `type` discriminator, an optional `id`, and type-specific props.
Layout is **semantic** (stacks, sections, rows) — no absolute positions, no pixel sizes except where noted.
The exact props of every component are in `bui/contracts/bui.schema.json`; the tables below summarise them.

#### Layout

| Type | Purpose | iOS (SwiftUI) | Web |
|---|---|---|---|
| `vstack` / `hstack` | Stack children; `spacing`: `none·xs·s·m·l·xl` (default `m`); cross-axis `align`: `start·centre·end` (default `start`); `hstack.wrap` (BUI 1.3): children flow onto new lines | `VStack` / `HStack` (a flow layout with `wrap`) | flexbox; every `hstack` wraps |
| `section` | Optional `title`, `children`, optional `footer` text | `Section` in `Form`/`List` | `<section>` with heading; a box, unless it holds only cards |
| `list` | `rows` (row objects **without** `type`), optional `next` page route, `placeholder_rows`, `empty` component | `List` / `LazyVStack` | `<ul>` + IntersectionObserver |
| `row` | `leading` (`icon` · `image` · `avatar` · `colour`), `title`, `subtitle`, `trailing` (`text` · `value` · `badge`), `action`, `a11y_label`. A `navigate` action shows a chevron, `open_url` an external mark. Coin amounts in a trailing `value` are shown signed (`+300 coins`, `−120 coins`), as in a history | `LabeledContent` / `NavigationLink` | `<li>` with button semantics |
| `spacer`, `divider` | Flexible space along the stack's axis; thin rule | `Spacer`, `Divider` | |
| `card` | `children`, optional `action` (whole card is one button) | rounded material background | `<article>` |

**Pagination.** When a `list` has `next`, the client fetches `GET /v1/ui/screens{next}` as the end scrolls
into view (showing `placeholder_rows` skeleton rows meanwhile); the response is a screen whose first `list`
with the same `id` supplies the rows to append and the following `next`. A paginated list must have an `id`.
`empty` is shown when there are no rows and no `next`.

#### Content

| Type | Purpose | Notes |
|---|---|---|
| `text` | Text with semantic `style`: `title·headline·body·callout·caption·mono` and `tone`: `default·secondary·positive·warning·danger` | Maps to Dynamic Type / CSS type scale |
| `rich_text` | Restricted inline markup: `spans[{text, bold, italic, link}]`, where `link` is a `navigate` or `open_url` action | A tiny tagged-span format, **not** HTML or Markdown parsing on clients |
| `image` | URL, `aspect` (`square·wide·original`), `alt`, optional `placeholder` colour | Image cache + downsampling natively |
| `badge` | Short `text` with `tone` | |
| `avatar` | `name` (initials, accessible label), optional `url`, `size` (`small·medium·large`) | |
| `key_value` | `items[{label, value}]` with typed values (§11) (e.g. "Resets on · 24 Dec") | |
| `coin_amount` | Integer `amount` with the theme's noun (`300 coins`; mosaic writes the symbol); `style`, `tone`, `signed` (always show + / −) | One place to format coins on all platforms |
| `colour_swatch` | Shows a `#RRGGBB` `colour` with optional `label` (else the hex code) | |
| `empty_state` | `icon`, `title`, `message`, optional `button` | |
| `banner` | `tone`, optional `title`, `text`, optional `button` | |

Tones of `badge`, `banner` and toasts are `neutral·info·positive·warning·danger`; text tones are those of `text`.

#### Inputs (only inside a `form`)

| Type | Props | Validation (declarative) |
|---|---|---|
| `text_field` | `name`, `label`, `placeholder`, `value`, `help`, `keyboard` (`text·email·url·number`), `autocapitalise` (`none·words·sentences·characters`), `disabled` | `required`, `min_len`, `max_len`, `pattern` (simple anchored regex) + `pattern_message` |
| `text_area` | as above + `lines` | same |
| `choice` | `name`, `label`, `options[{value,label,detail}]`, `style`: `segmented·list·menu`, `value`, `disabled` | `required`; value must be an option |
| `toggle` | `name`, `label`, `value`, `disabled` | — |
| `stepper` | `name`, `label`, `min`, `max`, `step` (default 1), `value`, `disabled` | range, on a step from `min` |
| `hidden` | `name`, `value` (string, integer, boolean or list of strings) | — |

#### Interactive

| Type | Purpose |
|---|---|
| `button` | `label`, `style` (`primary·secondary·destructive·plain`, default `secondary`), `action`, `confirm` (optional dialog: `title`, `message`, `confirm_label`, `cancel_label`, `destructive`), `icon`, `disabled`, `a11y_label` |
| `icon_button` | Toolbar-style button: `icon` from the shared icon set, `label` (accessible name; shown as text if the icon is unknown), `action`, `confirm`, `disabled` |
| `link` | Inline `label` whose `action` is `navigate` or `open_url` |
| `form` | Groups inputs. `id` is required (footer buttons submit it by id); optional `submit` action runs on implicit submission (Return). Values are keyed by input `name`, unique within the form |

#### Native islands

```json
{ "type": "native", "island": "image_upload", "props": { "name": "image_ids", "label": "Pictures", "value": ["01JD…"],
    "min": 1, "max": 10, "min_crop_px": 256, "max_bytes": 26214400, "accepted_types": ["image/jpeg", "image/png", "image/webp"] },
  "fallback": { "type": "banner", "tone": "warning", "text": "Update the app to change the picture." } }
```

| Island | Purpose | Props |
|---|---|---|
| `tile_preview` | Renders a tile exactly as the grid does (same renderer), e.g. in the listing editor | `accent_color`, `image_url?`, `alt`, `live` (follow the form's `image_upload` / `colour_picker` — and its `title` input, shown as a caption — before saving) |
| `image_upload` | Ordered image list: pick → **square crop** → direct upload to the private bucket → complete → wait for processing; reorder (first = tile). Writes `image_ids` into the enclosing form | `name`, `label`, `value` (ids; thumbnails from `GET /v1/media/images/{id}`), `min`, `max`, `min_crop_px`, `max_bytes`, `accepted_types` — all caps from `[limits.images]` |
| `colour_picker` | Native colour picker; writes `#RRGGBB` into the form | `name`, `label`, `value?`, `required` |
| `sign_in` | Platform sign-in buttons | `providers` (`google`, `email`; ones a client does not know are left out), `then?` (action after success) |
| `grid_locator` | Mini-map with a "jump to tile" action | `x`, `y` |
| `audio` | Plays a private recording: fetched with the access token once someone wants to hear it. Every web app has it | `src` (a path of the app's API), `label` |
| `editor` | Rich text over Markdown, with the app's own blocks, pictures and autosave ([The editor](editor.md)). Every web app has it; since BUI 1.5 | `name`, `label`, `value`, `tools`, `blocks`, `images?`, `look`, `autosave?`, and `text_area`'s rules |
| `purchase` *(later)* | Native payment sheet for coin packages | — (not in 1.0) |

Islands are the escape hatch: anything that needs platform APIs or GPU rendering. Each island has a
documented prop schema like any component. **Every island usage must declare a `fallback`**, built only from
core components (no nested `native`). Input islands (`image_upload`, `colour_picker`, `editor`) must sit inside a form;
their fallback may be a `hidden` input that keeps the current value.

#### Later additions (BUI 1.1 to 1.9)

Additions are not core: the server rewrites them for older clients (`Screen::for_client`), so they never
see them.

| Type | Since | Purpose | Older clients get |
|---|---|---|---|
| `menu` | 1.1 | `label` (accessible name), `icon` (default `more`), `items[{label, icon, action, confirm, destructive, checked}]` behind one button | the items as plain buttons |
| `row.leading` `check`, `row.badges`, `row.indent` | 1.1 | A checkbox row, badges after the title, nesting (0–4) | a `check` icon (or nothing); the props are ignored |
| `embed` | 1.2 | `route`, required core-only `fallback`: the **body** of the screen at `route`, fetched from the same API as the enclosing screen and drawn in place ([ADR-0021](../../docs/adr/0021-cms-content-service-mounts-and-embeds.md)) | its `fallback` |
| Screen `document`, action `print`, `hstack.wrap`, icon `print` | 1.3 | Print layout (§4.1, §4.3; [ADR-0035](../../docs/adr/0035-shared-pages-and-print-layout.md)) | no `document`, no toolbar items that `print`; `wrap` and the icon are ignored |
| `progress` | 1.4 | How far along something is: `value` (integer ≥ 0, default 0) out of `max` (integer ≥ 1, default 100), `style` (`bar` default, `ring`), optional `label`, `caption` and `tone` | a `text`: the label and caption ("24:59 · Focus"), or the percentage when it has neither |
| `rich_text` spans' `code` and `strike`, `values` of an `ok` result | 1.5 | Fixed-width and crossed-out words; new values for a form's inputs (§4.4) | the words as plain text; `values` is ignored |
| `squares` | 1.6 | Lit and unlit squares: `value` of `total` with a required `label` in words, `style` `days` (default, 15 to a line, `added` brighter ones), `line` (30 in one thin line), `each` (up to 20 people or things) or `share` (100, one per cent each) | the `label` as a `text` |
| `stats` | 1.6 | One to three `items[{value, label, change}]` side by side, all texts | one `text`: "48 people opened it · 9 tapped your link" |
| `day_chart` | 1.6 | `label`, `days[{label, value}]` (1 to 31, oldest first), `first` and `last` under its ends: a column of squares per day | a `text` with the label and the sum |
| `choice.options[].shows`, `.image`, style `pictures` | 1.7 | `shows`: components under the options while that one is chosen, such as what it would do and its button (no inputs). `image`: the option's square picture, for style `pictures` (three to a line, the labels are their names) | the options alone (`pictures` as `menu`) and one button "Continue" with the action of the first button shown |
| `pictures` | 1.7 | `items[{image, title, action}]`: square pictures with their names, three to a line | a `list` of rows with pictures |
| `card.tone`, `row.leading` `image`'s `large` | 1.7 | An edge in a tone around a card that needs somebody; the row's picture larger, for a row that is about it | the props are ignored |
| `section.folded` | 1.8 | Only the title shows until somebody opens it, for questions and their answers (needs a `title`) | an open section |
| `toggle.help`, `.on_change` | 1.8 | Small text under the label; a `submit` that runs as soon as it is switched, with the new value | the props are ignored |
| `meter` | 1.9 | How strong something is right now, such as a voice: `value` out of `max` (default 100) as a row of columns that rise together, highest in the middle; required `label` (accessible name, not shown), `tone` | a `progress` bar |
| `transcript` | 1.9 | What was said, oldest first: `lines[{text, at}]` with `at` (RFC 3339) shown as the time of day, `open` (words that may still change, quieter), `empty` (shown while there is nothing), required `label`. Each line runs in the direction of its own script | one `text` with the lines below each other |
| A `datetime` value's style `time` | 1.9 | The time of day alone ("14:05") | the date and the time |

**`progress` rules.** A `value` above `max` is drawn as full. A `ring` is a circle that fills clockwise from the
top, with the `label` large in its middle and the `caption` small under it, inside the ring; a `bar` is
horizontal, with the `label` on the left and the `caption` on the right above it. `tone` is one of the badge
tones (`neutral·info·positive·warning·danger`); without it the filled part is in the brightest gold. On the web a bar is 20 squares of 5 %. The
texts are the server's (nothing is computed from the numbers) and together are the accessible name; on the web
it is `role="progressbar"` with `aria-valuenow` (at most `max`), `aria-valuemin` and `aria-valuemax`. It shows a
state only and has no action.

```json
{ "type": "progress", "value": 1499, "max": 1500, "style": "ring", "label": "24:59", "caption": "Focus", "tone": "danger" }
```

**`embed` rules.** The embedded screen's title, toolbar, footer, presentation and refresh keys are ignored.
An `embed` inside embedded content renders its fallback (one level only). The client shows a skeleton while it
loads and the `fallback` on any failure (404, network, invalid document); a refetched host screen refetches
the embed and keeps the old content meanwhile. Actions inside embedded content are the host's: `navigate`
routes resolve in the host app, `call`/`submit` go to the host's API. In the admin site a route `/admin/~<app>/…` is another
app's admin screen, to embed or to link to, and `/~<app>/…` a place in that app itself ([ADR-0072](../../docs/adr/0072-admin-screens-lead-to-other-apps.md)); a screen made to be embedded there writes its links that way. Its main use is content from the CMS
through the gateway's `/pages/` mount (`/pages/blocks/listing-tips`, [CMS](../../cms/docs/cms.md)).

#### Icons

`icon` values come from one shared set (§7): `add`, `admin`, `back`, `calendar`, `check`, `chevron_right`,
`clock`, `close`, `coin`, `colour`, `copy`, `delete`, `edit`, `error`, `external`, `flag`, `gift`, `grid`,
`hide`, `history`, `image`, `info`, `link`, `location`, `lock`, `mail`, `menu`, `phone`, `refresh`, `search`,
`settings`, `share`, `show`, `sign_in`, `sign_out`, `ticket`, `user`, `wallet`, `warning`; from 1.1 `archive`,
`filter`, `folder`, `inbox`, `more`, `star`, `tag`, `undo`; from 1.3 `print`.

### 4.3 Actions

Actions are data describing what should happen; the client executes them.

| Action | Payload | Behaviour |
|---|---|---|
| `navigate` | `route`, optional `presentation` | Fetch and show the screen for `route` |
| `dismiss` | — | Close current sheet / pop |
| `submit` | `action_id`, optional `extra`, optional `form` (form `id`) | POST the form's values (enclosing form, or the one named by `form`, e.g. from a footer button) merged with `extra` to `/v1/ui/actions/{action_id}` |
| `call` | `action_id`, `params` | POST without a form (e.g. "Hide listing") |
| `open_url` | `url`, `trusted` | Open externally (allow-listed schemes: `https`, `mailto`, `tel`). Unless `trusted` (set by the server for its own domains and the payment page it made), the client shows the destination and asks first |
| `share` | `url` (`https`), optional `text` | Native share sheet / Web Share API |
| `copy` | `text`, `toast` | Clipboard + toast |
| `refresh` | `keys` | Re-fetch screens/data that depend on these keys |
| `grid_focus` | `x`, `y`, optional `zoom` (`overview` = L0 colours · `medium` = the first-view scale · `close` = L3) | Close sheets and fly the grid camera to a tile; without `zoom`, keep the current zoom |
| `sign_in` | optional `then` (action) | Hand over to the native auth flow; on success run `then` and re-fetch visible screens |
| `sign_out` | — | Sign out natively and return to the grid |
| `print` | optional `fallback` (action) | BUI 1.3: open the print dialog for the current screen (`window.print()`); meant for screens with a `document`. Servers send it to 1.3 clients only, and `Screen::for_client` drops toolbar items that `print` without a fallback for older ones |

`call` and `submit` carry a client-generated **idempotency key** per user intent (`Idempotency-Key` header), so
retries never double-charge. The server stores each action's result per `(user, action, key)`: a retry with the
same key and body replays the stored `ActionResult`, the same key with a different body is answered with
`error` `idempotency_key_reused`, and a retry while the first request still runs with `request_in_progress`
([API §3.2](../../tiles/docs/api.md#32-actions-v1),
[ADR-0013](../../docs/adr/0013-ledger-invariants-in-postgres-and-idempotent-actions.md)).
Action ids are dotted lower-case words (`rental.create`, `admin.voucher.create`).

### 4.4 Action results

Every action endpoint returns one `ActionResult`:

```json
{
  "status": "ok",
  "toast": { "text": "Tile rented until 28 Dec", "tone": "positive" },
  "invalidate": ["tile:3:-4", "chunk:0:-1", "wallet"],
  "published": { "chunk:0,-1": 43 },
  "then": { "type": "navigate", "route": "/content/pick/tiles.ad?then=rental.attach_ad&rental_id=01JD…", "presentation": "replace" }
}
```

or, on validation failure:

```json
{
  "status": "invalid",
  "field_errors": { "title": "Title must be 60 characters or fewer." },
  "banner": { "tone": "danger", "text": "Please fix the highlighted fields." }
}
```

| `status` | Meaning | Client behaviour |
|---|---|---|
| `ok` | Done; optional `toast`, `invalidate`, `published`, `values`, `then` | Toast, invalidate, run `then` |
| `invalid` | `field_errors` (by input `name`), optional `banner` | Show inline errors, keep form state; errors for names not on screen go to the banner |
| `error` | Business error: `code` (`insufficient_funds`, `tile_taken`, …; never shown), `banner`, optional `invalidate`, `then` | Show banner, keep the screen, invalidate, run `then` (e.g. navigate to wallet) |
| `replace` | `screen`, optional `toast`, `invalidate` | Swap the current screen in place |

`values` (BUI 1.5) maps input names of the submitted form to new values, such as a hidden `version`. With it the form keeps
what people typed; without it a successful form starts again.

`published` keys are `chunk:{cx},{cy}` (the `world.json` chunk key with a prefix) mapped to the chunk version
just written, so the grid fetches it without waiting for `world.json`. A client that meets an unknown
`status` treats it as `error`: shows `banner` if present (else a native generic message) and runs nothing else.

## 5. Forms and validation

- **Client-side validation** uses only the declarative rules (`required`, lengths, `pattern`, ranges) for instant feedback.
- **Server-side validation is authoritative**; the same rule set is applied in Rust (`Form::check` in
  `bui`), then domain rules on top.
- Lengths (`min_len`, `max_len`) count **Unicode code points** on every platform (JS `[...s].length`, Swift
  `s.unicodeScalars.count`, Rust `s.chars().count()`). Empty optional values are only checked by `required`.
- `pattern` is anchored (`^…$`) and limited to the subset Rust `regex`, JavaScript and `NSRegularExpression`
  agree on: literals, `.`, classes, `\d \w \s`, groups (`(…)`, `(?:…)`), `|`, `? * + {m,n}`. No flags,
  look-around or back-references. On mismatch the client shows `pattern_message` (or a generic message).
- Caps in rules (`max_len`, image counts, sizes) come from `[limits]` ([Limits](../../tiles/docs/limits.md)), never from literals.
- Form values are sent as a flat JSON object keyed by input `name`: text inputs, `choice` and `colour_picker` →
  string; `toggle` → boolean; `stepper` → integer; `image_upload` → array of ids; `hidden` → its value.
- An input is checked when the person leaves it after changing it, and all are on submitting. In a form with a `required` input,
  the text inputs that are not say "optional": servers leave that out of the `label`.
- While submitting, the client takes no second submit and, once it takes longer than a moment, shows it on the button; on `invalid`, focus moves
  to the first errored field (accessibility).

## 6. Navigation and routes

Routes are path-like strings shared by every platform and by the web URL bar:

| Route | Screen | Default presentation |
|---|---|---|
| `/@x,y`, `/@x,y,{z}z` | Grid focused at tile, optionally at a zoom (native, not SDUI) | root |
| `/tile/{x}/{y}` | Tile detail (the ad's sheet from the CMS, `/content/documents/{id}`; the bucket's tile document as a fallback; buttons from the API) | sheet |
| `/rent/{x}/{y}` | Rent flow | sheet |
| `/content/…` | Ads: sheet, editor, list, picker (CMS screens, [Content templates §6](../../cms/docs/content-templates.md#6-mounts)) | push |
| `/wallet` | Balance, passes, link to the store's wallet | push |
| `/me` | Profile, sessions, sign out | push |
| `/admin/...` | Admin area (admin only) | push |
| `/announcement/{id}` | Announcement | sheet |
| `/pages/{path}` | Content from the CMS, through the gateway mount (every app; [CMS](../../cms/docs/cms.md)) | push |

- **Web**: routes are real URLs (`https://baldosa.app/tiles/tile/3/-4`). The History API drives navigation;
  reloading a deep URL renders the grid underneath and opens the sheet. The tile sheet follows the wall's
  selection, so selecting a tile keeps the `/@x,y` URL of [Grid §7.2](../../tiles/docs/grid-and-rendering.md#72-deep-links)
  and `/tile/x/y` focuses and selects the tile; every other screen is pushed with its route (Back pops it,
  Escape or the close button dismisses it). Shell-only query parameters (`?fixture=`, `?bench=`) are never
  part of a route.
- **iOS**: Universal Links for `baldosa.app/tiles/*` map to the same routes; `NavigationStack` path holds routes.
- `GET /v1/ui/screens{route}` resolves any route (e.g. `/v1/ui/screens/tile/3/-4`).
- **Mounts** (web shell): one shell can show another app's routes under a prefix of its own. The admin site
  ([Admin site](../../admin/docs/admin.md)) shows each app's `/admin/<rest>` at `/admin/<app>/<rest>`, fetching from that
  app's API and keeping its actions and invalidation keys to it. Documents are unchanged: they always carry
  the app's own routes.

## 7. Styling and theming

- The server never sends colours, fonts or sizes for ordinary components — only **semantic tokens**
  (`style: headline`, `tone: danger`, `spacing: m`).
- Each client maps tokens to native styling through the [design system](design-system.md): Dynamic Type
  and system colours on iOS, shadcn/ui in `@ehsandar/bui` on web ([Design system](design-system.md)).
- Brand tokens (accent colour, corner radius, coin symbol) come from `GET /v1/ui/theme`, cached, versioned:
  `{ "bui", "version", "accent", "accent_dark", "corner_radius_dp", "coin": { "symbol", "name_singular", "name_plural" } }`.
  Clients re-fetch the theme when `version` changes.
- Accessibility settings, and dark mode where a client has both looks, are handled natively by each client from the
  same tokens. The web is dark only ([Design system §1](design-system.md#1-brand)).
- Icons: a fixed shared icon set named by semantic keys (`share`, `wallet`, `coin`, …); iOS maps to SF Symbols,
  web to an inline SVG sprite.

## 8. State, caching and refresh

- **Client-local state is limited to** form inputs, scroll position, expanded/collapsed sections.
  No client-side business logic.
- Screens are fetched with `ETag`; the client keeps an in-memory + on-disk cache and renders the cached
  version instantly while revalidating (stale-while-revalidate). The web client keeps an in-memory cache
  only until M6 (an on-disk Cache Storage copy is polish, not correctness).
- **Invalidation keys** (`wallet`, `tile:3:-4`, `chunk:0:-1`, `me`, `admin:vouchers`…) connect actions to
  screens and to the native grid:
  - A screen declares the keys it depends on (`refresh.keys`).
  - An `ActionResult` lists the keys it affected (`invalidate`).
  - The client re-fetches visible screens whose keys intersect, and the grid refreshes affected chunks.
  - Keys match by **exact string equality** (no prefixes or wildcards). Grammar: `:`-separated segments, the
    first `[a-z_]+`, the rest `[a-z0-9_-]+` (`tile:3:-4`, `listing:<uuid>`).
- Loading states: the client shows a native skeleton; long lists include `placeholder_rows` hints (§4.2).

## 9. Versioning and capability negotiation

Every request carries:

```
Baldosa-UI: 1.9                          # highest BUI version the client implements (the server builds 1.9)
Baldosa-Client: ios/1.4.0 (build 87)     # platform/app version
Baldosa-Islands: image_upload,colour_picker,tile_preview,sign_in
```

Rules:

1. **Additive within a major version.** New components, props, actions and enum values bump the minor
   version. Removing or changing meaning requires a new major version (avoid).
2. The server **only emits what the client declares** it supports. Builders take a `Capabilities` value; a component
   newer than the client is replaced with its `fallback` (every non-core component must provide one), and an
   island missing from `Baldosa-Islands` is replaced with its fallback (`Screen::for_client`).
3. Unknown fields are ignored by clients. Unknown `type`s render the `fallback`; if none, a small
   "Update the app to see this" placeholder — never a crash. In detail:
   - **Component** of unknown `type` (or `native` with an unknown `island`): render its `fallback` component, else
     the native placeholder. Any component object may carry `fallback`; 1.0 only uses it on `native`.
   - **Action** of unknown `type`: run its `fallback` action if present, else show the native "Update the app to
     use this." message when triggered. No 1.0 action carries `fallback`; actions added in 1.x will.
   - **Enum value** a client does not know (`style`, `tone`, `spacing`, `icon`…): use the prop's default (an
     unknown `icon` renders no icon; an `icon_button` then shows its `label` as text).
   - **`ActionResult.status`** unknown: treat as `error` (§4.4).
4. The server keeps a **minimum supported client version** per platform; below it, every screen request returns
   the `update_required` screen.
5. Core components — every BUI 1.0 component except `native` islands (Layout, Content, Inputs and
   Interactive: `button`, `icon_button`, `link`, `form`) — are frozen at 1.0 and must be implemented by every
   client. Island fallbacks and the pre-built public screens use only core components.

Header parsing (`bui::Capabilities::from_headers`):

| Header | Format | Missing | Malformed / out of range |
|---|---|---|---|
| `Baldosa-UI` | `major.minor` (decimal integers) | baseline `1.0` | 400; below `1.0` → 400. Above the server's version → capped to the server's |
| `Baldosa-Client` | `platform/major.minor.patch[ (build N)]`, platform lower-case (`web`, `ios`, `android`; others kept) | unknown client | 400 |
| `Baldosa-Islands` | comma-separated island names, spaces ignored | no islands | unknown names are skipped |

## 10. Security

- **No executable code** is ever sent: no JavaScript, no expressions, no templates evaluated on clients.
  This keeps the iOS app within App Store rules on downloaded code and removes a whole class of injection bugs.
- All text is rendered as text. `rich_text` is a structured list of spans, never parsed HTML.
- URLs: only `https`, `mailto`, `tel`; `open_url` targets outside our domains show the destination first
  (the server marks its own URLs `trusted`). Media URLs are `https` (plain `http` only for local MinIO hosts
  listed in the validation policy). Clients apply the same rule: plain `http` media only from
  `localhost` or from the host of an `http` `cdn_base_url` in `/v1/config` (local MinIO reached over a
  LAN); production refuses an `http` CDN at start-up. `Screen::validate` enforces these allow-lists, plus routes, action ids,
  colours, keys, form structure and the document size cap (`limits.api.bui_screen_bytes`). Issues are
  **errors** (URL or route outside the allow-lists, structure, ids, keys) or **advisory** (the size cap).
  The API never serves a document with an error — debug and release builds both answer `500` with the
  generic error body; release builds log and serve documents whose only issues are advisory (debug builds
  refuse those too, so they surface in tests). The publisher refuses any issue in a pre-built tile sheet.
- Screens and actions use the same session authentication as the rest of the API. Authorisation is checked
  in action handlers — hiding a button is never the security boundary.
- Admin screens are only built for admins; admin actions re-check the role.

## 11. Accessibility and localisation

- Every interactive component has an accessible label (explicit `a11y_label` or derived from `label`).
- Images require `alt` (empty string allowed for decorative ones).
- Server renders strings in the user's language (`Accept-Language`); v1 ships English only, but no string is
  hard-coded on clients except native-shell chrome and fallbacks.
- Dates and coin amounts are sent as typed values (`{"type":"datetime","value":"…"}` inside `key_value`), so
  each client formats them with native locale APIs. Typed values: `text`, `number` (integer), `coins`
  (integer), `datetime` (RFC 3339 UTC instant, `style`: `date·date_time·relative`), `colour` (`#RRGGBB`).

## 12. Server implementation (Rust)

```
bui/rust/                    # crate `bui`, shared by every app (ADR-0020)
├── src/screen.rs            # envelope, Screen::for_client
├── src/components.rs        # enums/structs with serde + schemars derives
├── src/islands.rs           # native islands and their props
├── src/actions.rs
├── src/result.rs            # ActionResult
├── src/theme.rs
├── src/values.rs            # Colour, Key, Icon, FormValue, DisplayValue
├── src/builder.rs           # ergonomic builders: Screen::sheet("tile", "/tile/3/-4").title(..).body(ui![...])
├── src/capabilities.rs      # header parsing
├── src/validate.rs          # document checks + authoritative form checks
└── src/fixtures.rs          # conformance fixtures (written by gen-contracts)
bui/server/                  # crate `bui-server`: serving BUI from axum, shared by every app
├── src/http.rs              # capability headers, Idempotency-Key, ETag / If-None-Match, JSON responses
├── src/routes.rs            # route patterns with {captures}
├── src/documents.rs         # serve or refuse a document that failed validation
└── src/idempotency.rs       # run an action at most once per (user, action, key) over the app's Store
tiles/server/
    └── src/ui/
        ├── screens/         # one module per screen: tile.rs, rent.rs, wallet.rs, admin/…
        └── actions/         # one module per action: rental_create.rs, listing_save.rs, …
```

- Components are Rust enums with `#[serde(tag = "type")]`, so an invalid document **does not compile**.
- `schemars` exports `bui.schema.json`; CI fails if the committed schema differs from the generated one.
- Screen builders are plain functions `fn tile_screen(ctx: &UiContext, tile: TileView) -> Screen`, unit-tested with
  snapshot tests (`insta`) on the JSON output.
- Action handlers call the same domain services the data API uses; there is one place for business rules.

## 13. Client implementation outline (no code yet)

| Concern | Web | iOS |
|---|---|---|
| Types | Generated from `bui.schema.json` (`json-schema-to-typescript` → `src/gen/bui.ts`) | Generated (`quicktype` → Swift `Codable`) |
| Renderer | `@ehsandar/bui` (`bui/web`): one React component per BUI component on shadcn/ui, and the app shell (Baldosa builds its own from its pieces) | One SwiftUI `View` per component; `switch` over the enum |
| Presentation | Side panel (≥ 900 px) or bottom sheet; History API | `NavigationStack`, `.sheet` with `presentationDetents` |
| Islands | Registry `name → custom element`; web declares `sign_in`, `tile_preview`, `image_upload`, `colour_picker` (from M4) | Registry `name → View` |
| Networking/cache | `fetch` + Cache Storage / IndexedDB | `URLSession` + `URLCache` + disk cache |

## 14. Tooling and testing

| Tool | Purpose |
|---|---|
| `bui/contracts/bui.schema.json` | Single contract; committed, diffed in PRs |
| **Conformance fixtures** (`bui/contracts/bui-fixtures/*.json`) | Every component and action in every state; each client has a test that decodes and renders all fixtures (format below) |
| **Gallery screen** (`/dev/gallery`, admin/dev only) | All components on one screen — open on web and iOS side by side to compare. The web development build also answers `/dev/gallery` locally from the fixtures (every fixture as a screen; actions answer with a toast instead of reaching the API) |
| **Print check** (`just print-check`, `bui/web/scripts/print-check.mjs`) | The web shell showing the `screen.document` fixture (`bui/web/document.html`), printed to PDF in headless Chrome (Playwright): on screen the A4 sheet and the shell; in print no shell, white, the document's text only, the file name as title; the PDF one A4 page. Run by `just ci` where Chrome is installed |
| Snapshot tests (Rust) | JSON of each production screen for representative inputs |
| Snapshot tests (clients) | Rendered images of fixtures (iOS: swift-snapshot-testing; web: Playwright screenshots) |
| `just ui-preview <route>` | Prints the JSON for a route against the local database |

**Fixture format.** Fixtures are generated from Rust (`bui::fixtures`) by `just gen` and checked by
`just gen-check`. Each file holds one document (a screen, an `ActionResult` or the theme); `index.json` lists
`{name, file, kind: screen|action_result|theme, conforms, description}` where `description` says what a
renderer must show or do. Groups: `component.*` (one per component), `island.*` (one per island, with its
fallback), `action.*` (one per action, as buttons), `result.*` (each `status`), `state.*` (empty, error,
loading/pagination, disabled, long text, nested layout), `screen.*` (envelope, presentations,
`update_required`, the pre-built public tile) and `theme`. `compat.*` fixtures have `conforms: false`: they
simulate a newer server (unknown component, action, island, enum values, status) and test the §9 fallback
rules. Media URLs use the reserved `.test` domain; renderer tests stub them. A Rust test validates every
fixture against the schema, round-trips it through the types and checks that every component, action,
island and status has a fixture.

## 15. Performance budgets

| Metric | Budget |
|---|---|
| Screen JSON size | < 30 KB typical, < 100 KB max (paginate lists) |
| Server build time p95 | < 50 ms |
| Tap → sheet visible (cached) | < 100 ms; uncached < 400 ms on 4G |
| Renderer | No layout work on the grid's render thread; SDUI runs on the main/UI thread only |

## 16. Rollout plan

1. **BUI 1.0 core** — layout, content, inputs, `button`, `form`; actions `navigate`, `dismiss`, `submit`, `call`, `open_url`, `refresh`.
2. Screens in order: tile detail → wallet + voucher → rent flow → listing editor (with `image_upload`, `colour_picker`, `tile_preview` islands) → profile → admin.
3. Web renderer first (fastest iteration), iOS renderer second against the same fixtures.

## 17. Open questions

- Do we want **expressions** (e.g. "show field B when toggle A is on") in BUI 1.x? Default: no — use a `call`
  returning `replace` for dynamic forms until it hurts.
- Offline support beyond the cache: not planned.
- Do admin screens deserve to be web-only to save iOS work? The SDUI renderer makes them free on iOS anyway; keep them everywhere.
