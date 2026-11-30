# 12 · Server-driven UI (SDUI)

**Summary.** Each client is fully native (web: TypeScript + Web Components + WebGL2; iOS: Swift +
SwiftUI + Metal; Android later: Kotlin + Compose). To avoid building every screen three times, all
screens **around** the grid are described by the server as JSON documents in our own small protocol,
**Baldosa UI (BUI)**, and each client renders them with its own native controls. The grid itself, sign-in,
and a few platform-specific pieces are hand-written **native islands**. The protocol is defined once,
in Rust, and its JSON Schema is the contract from which Swift and TypeScript types are generated. BUI
carries **data, never code**: no scripts, no expressions in v1.

Decision record: [ADR-0008](adr/0008-own-sdui-protocol.md). Client strategy:
[ADR-0007](adr/0007-native-clients.md).

---

## 1. Goals and non-goals

**Goals**

1. Build each product screen **once** (in Rust) and ship it to web and iOS (and Android later) without app releases.
2. Keep a **native look and feel**: SwiftUI controls on iOS, semantic HTML / Web Components on web.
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
        screens[Screen builders<br/>baldosa-ui crate]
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
| Wallet, history, voucher redemption | **SDUI** | |
| Profile, settings, sessions | **SDUI** | |
| Admin (users, grants, vouchers, world, reports, audit) | **SDUI** | Never worth building three times |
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
    U->>C: taps "Rent for 30 days"
    C->>A: POST /v1/ui/actions/rental.create<br/>{x:3, y:-4, days:30} + Idempotency-Key
    A-->>C: ActionResult {toast, invalidate:[tile:3:-4, wallet], navigate: listing editor}
    C->>C: show toast, refresh grid chunk + wallet,<br/>push listing editor screen
```

Public, viewer-independent screens (the tile sheet) are **pre-built by the publisher and read from the
bucket**; personalised screens and parts come from the API
([Published content §4](13-published-content.md#4-server-driven-ui-on-static-files)).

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
      "action": { "type": "share", "url": "https://baldosa.ehsandar.dev/@3,-4" } }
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
| `refresh.keys` | Invalidation keys this screen depends on (see §8) |
| `toolbar`, `body`, `footer` | Component trees |

### 4.2 Components

Every component is a JSON object with a `type` discriminator, an optional `id`, and type-specific props.
Layout is **semantic** (stacks, sections, rows) — no absolute positions, no pixel sizes except where noted.

#### Layout

| Type | Purpose | iOS (SwiftUI) | Web |
|---|---|---|---|
| `vstack` / `hstack` | Stack children; `spacing`: `none·xs·s·m·l·xl`; `align` | `VStack` / `HStack` | flexbox |
| `section` | Titled group with optional footer text | `Section` in `Form`/`List` | `<section>` with heading |
| `list` | Vertical list of `row`s, optional pagination cursor | `List` / `LazyVStack` | `<ul>` + IntersectionObserver |
| `row` | Leading icon/image, title, subtitle, trailing value/accessory, `action` | `LabeledContent` / `NavigationLink` | `<li>` with button semantics |
| `spacer`, `divider` | | `Spacer`, `Divider` | |
| `card` | Visually grouped content | rounded material background | `<article>` |

#### Content

| Type | Purpose | Notes |
|---|---|---|
| `text` | Text with semantic `style`: `title·headline·body·callout·caption·mono` and `tone`: `default·secondary·positive·warning·danger` | Maps to Dynamic Type / CSS type scale |
| `rich_text` | Restricted inline markup: **bold**, *italic*, links | A tiny tagged-span format, **not** HTML or Markdown parsing on clients |
| `image` | URL, `aspect` (`square·wide·original`), `alt`, optional placeholder colour | Image cache + downsampling natively |
| `badge` | Short label with tone | |
| `avatar` | User image or initials | |
| `key_value` | Label + value pairs (e.g. "Rented until · 24 Dec") | |
| `coin_amount` | Amount formatted with the coin symbol | One place to format coins on all platforms |
| `colour_swatch` | Shows a `#RRGGBB` colour | |
| `empty_state` | Icon, title, message, optional action | |
| `banner` | Info / warning / error notice with optional action | |

#### Inputs (only inside a `form`)

| Type | Props | Validation (declarative) |
|---|---|---|
| `text_field` | `name`, `label`, `placeholder`, `value`, `keyboard` (`text·email·url·number`), `autocapitalise` | `required`, `min_len`, `max_len`, `pattern` (simple anchored regex) |
| `text_area` | as above + `lines` | same |
| `choice` | `name`, `options[{value,label,detail}]`, `style`: `segmented·list·menu` | `required` |
| `toggle` | `name`, `label`, `value` | — |
| `stepper` | `name`, `min`, `max`, `step`, `value` | range |
| `hidden` | `name`, `value` | — |

#### Interactive

| Type | Purpose |
|---|---|
| `button` | `label`, `style` (`primary·secondary·destructive·plain`), `action`, `confirm` (optional confirmation dialog) |
| `icon_button` | Toolbar-style button with SF Symbol / icon-font name from a shared icon set |
| `link` | Inline navigation or external URL |
| `form` | Groups inputs; `submit` action; `fields` keyed by `name` |

#### Native islands

```json
{ "type": "native", "island": "image_upload", "props": { "name": "image_ids", "value": ["01JD…"], "max": 10 },
  "fallback": { "type": "banner", "tone": "warning", "text": "Update the app to change the picture." } }
```

| Island | Purpose |
|---|---|
| `tile_preview` | Renders a tile exactly as the grid does (same renderer), e.g. in the listing editor |
| `image_upload` | Ordered image list: pick → **square crop** → direct upload to the private bucket → complete → wait for processing; reorder (first = tile). Writes `image_ids` into the enclosing form |
| `colour_picker` | Native colour picker; writes `#RRGGBB` into the form |
| `sign_in` | Platform sign-in buttons |
| `grid_locator` | Mini-map with a "jump to tile" action |
| `purchase` *(later)* | Native payment sheet for coin packages |

Islands are the escape hatch: anything that needs platform APIs or GPU rendering. Each island has a
documented prop schema like any component. **Every island usage must declare a `fallback`.**

### 4.3 Actions

Actions are data describing what should happen; the client executes them.

| Action | Payload | Behaviour |
|---|---|---|
| `navigate` | `route`, optional `presentation` | Fetch and show the screen for `route` |
| `dismiss` | — | Close current sheet / pop |
| `submit` | `action_id`, optional `extra` | POST the enclosing form's values to `/v1/ui/actions/{action_id}` |
| `call` | `action_id`, `params` | POST without a form (e.g. "Hide listing") |
| `open_url` | `url` | Open externally (allow-listed schemes: `https`, `mailto`, `tel`) |
| `share` | `url`, `text` | Native share sheet / Web Share API |
| `copy` | `text` | Clipboard + toast |
| `refresh` | `keys` | Re-fetch screens/data that depend on these keys |
| `grid_focus` | `x`, `y`, optional `zoom` | Close sheets and fly the grid camera to a tile |
| `sign_in` / `sign_out` | — | Hand over to the native auth flow |

`call` and `submit` carry a client-generated **idempotency key** per user intent, so retries never double-charge.

### 4.4 Action results

Every action endpoint returns one `ActionResult`:

```json
{
  "status": "ok",
  "toast": { "text": "Tile rented until 28 Dec", "tone": "positive" },
  "invalidate": ["tile:3:-4", "chunk:0:-1", "wallet"],
  "published": { "chunk:0,-1": 43 },
  "then": { "type": "navigate", "route": "/listing/edit?rental=01JD…", "presentation": "replace" }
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
| `ok` | Done | Toast, invalidate, run `then` |
| `invalid` | Field errors | Show inline errors, keep form state |
| `error` | Business error (`insufficient_funds`, `tile_taken`, …) | Show banner or `then` (e.g. navigate to wallet) |
| `replace` | Server returns a whole new screen | Swap the current screen in place |

## 5. Forms and validation

- **Client-side validation** uses only the declarative rules (`required`, lengths, `pattern`, ranges) for instant feedback.
- **Server-side validation is authoritative**; the same rule set is applied in Rust, then domain rules on top.
- Form values are sent as a flat JSON object keyed by input `name`.
- While submitting, the client disables the submit button and shows progress; on `invalid`, focus moves
  to the first errored field (accessibility).

## 6. Navigation and routes

Routes are path-like strings shared by every platform and by the web URL bar:

| Route | Screen | Default presentation |
|---|---|---|
| `/@x,y` | Grid focused at tile (native, not SDUI) | root |
| `/tile/{x}/{y}` | Tile detail (public part from the bucket, buttons from the API) | sheet |
| `/rent/{x}/{y}` | Rent flow | sheet |
| `/listing/edit?rental=` | Listing editor | push |
| `/wallet` | Balance, history, redeem voucher | push |
| `/me` | Profile, sessions, sign out | push |
| `/admin/...` | Admin area (admin only) | push |
| `/announcement/{id}` | Announcement | sheet |

- **Web**: routes are real URLs (`https://baldosa.ehsandar.dev/tile/3/-4`). The History API drives navigation;
  reloading a deep URL renders the grid underneath and opens the sheet.
- **iOS**: Universal Links for `baldosa.ehsandar.dev` map to the same routes; `NavigationStack` path holds routes.
- `GET /v1/ui/screens{route}` resolves any route (e.g. `/v1/ui/screens/tile/3/-4`).

## 7. Styling and theming

- The server never sends colours, fonts or sizes for ordinary components — only **semantic tokens**
  (`style: headline`, `tone: danger`, `spacing: m`).
- Each client maps tokens to native styling: Dynamic Type and system colours on iOS, CSS custom properties on web.
- Brand tokens (accent colour, corner radius, coin symbol) come from `GET /v1/ui/theme`, cached, versioned.
- Dark mode and accessibility settings are handled natively by each client from the same tokens.
- Icons: a fixed shared icon set named by semantic keys (`share`, `wallet`, `coin`, …); iOS maps to SF Symbols,
  web to an inline SVG sprite.

## 8. State, caching and refresh

- **Client-local state is limited to** form inputs, scroll position, expanded/collapsed sections.
  No client-side business logic.
- Screens are fetched with `ETag`; the client keeps an in-memory + on-disk cache and renders the cached
  version instantly while revalidating (stale-while-revalidate).
- **Invalidation keys** (`wallet`, `tile:3:-4`, `chunk:0:-1`, `me`, `admin:vouchers`…) connect actions to
  screens and to the native grid:
  - A screen declares the keys it depends on (`refresh.keys`).
  - An `ActionResult` lists the keys it affected (`invalidate`).
  - The client re-fetches visible screens whose keys intersect, and the grid refreshes affected chunks.
- Loading states: the client shows a native skeleton; screens can include `placeholder` hints for long lists.

## 9. Versioning and capability negotiation

Every request carries:

```
Baldosa-UI: 1.2                          # highest BUI version the client implements
Baldosa-Client: ios/1.4.0 (build 87)     # platform/app version
Baldosa-Islands: image_upload,colour_picker,tile_preview,sign_in
```

Rules:

1. **Additive within a major version.** New components, props, actions and enum values bump the minor
   version. Removing or changing meaning requires a new major version (avoid).
2. The server **only emits what the client declares** it supports. Builders take a `Capabilities` value; a component
   newer than the client is replaced with its `fallback` (every non-core component must provide one).
3. Unknown fields are ignored by clients. Unknown `type`s render the `fallback`; if none, a small
   "Update the app to see this" placeholder — never a crash.
4. The server keeps a **minimum supported client version** per platform; below it, every screen request returns
   the `update_required` screen.
5. Core components (§4.2 Layout + Content + Inputs + `button`) are frozen at 1.0 and must be implemented by every client.

## 10. Security

- **No executable code** is ever sent: no JavaScript, no expressions, no templates evaluated on clients.
  This keeps the iOS app within App Store rules on downloaded code and removes a whole class of injection bugs.
- All text is rendered as text. `rich_text` is a structured list of spans, never parsed HTML.
- URLs: only `https`, `mailto`, `tel`; `open_url` targets outside our domains show the destination first.
- Screens and actions use the same session authentication as the rest of the API. Authorisation is checked
  in action handlers — hiding a button is never the security boundary.
- Admin screens are only built for admins; admin actions re-check the role.

## 11. Accessibility and localisation

- Every interactive component has an accessible label (explicit `a11y_label` or derived from `label`).
- Images require `alt` (empty string allowed for decorative ones).
- Server renders strings in the user's language (`Accept-Language`); v1 ships English only, but no string is
  hard-coded on clients except native-shell chrome and fallbacks.
- Dates and coin amounts are sent as typed values (`{"type":"datetime","value":"…"}` inside `key_value`), so
  each client formats them with native locale APIs.

## 12. Server implementation (Rust)

```
server/crates/
├── baldosa-ui/              # BUI protocol: types, builders, capability filtering, JSON Schema export
│   ├── src/components.rs    # enums/structs with serde + schemars derives
│   ├── src/actions.rs
│   ├── src/builder.rs       # ergonomic builders: Screen::sheet("tile").title(..).body([...])
│   └── src/capabilities.rs
└── baldosa-api/
    └── src/ui/
        ├── screens/         # one module per screen: tile.rs, rent.rs, wallet.rs, admin/…
        └── actions/         # one module per action: rental_create.rs, voucher_redeem.rs, …
```

- Components are Rust enums with `#[serde(tag = "type")]`, so an invalid document **does not compile**.
- `schemars` exports `bui.schema.json`; CI fails if the committed schema differs from the generated one.
- Screen builders are plain functions `fn tile_screen(ctx: &UiContext, tile: TileView) -> Screen`, unit-tested with
  snapshot tests (`insta`) on the JSON output.
- Action handlers call the same domain services the data API uses; there is one place for business rules.

## 13. Client implementation outline (no code yet)

| Concern | Web | iOS |
|---|---|---|
| Types | Generated from `bui.schema.json` (`quicktype` → TS) | Generated (`quicktype` → Swift `Codable`) |
| Renderer | `<bui-screen>` and one Lit Web Component per BUI component | One SwiftUI `View` per component; `switch` over the enum |
| Presentation | Side panel (≥ 900 px) or bottom sheet; History API | `NavigationStack`, `.sheet` with `presentationDetents` |
| Islands | Registry `name → custom element` | Registry `name → View` |
| Networking/cache | `fetch` + Cache Storage / IndexedDB | `URLSession` + `URLCache` + disk cache |

## 14. Tooling and testing

| Tool | Purpose |
|---|---|
| `contracts/bui.schema.json` | Single contract; committed, diffed in PRs |
| **Conformance fixtures** (`contracts/bui-fixtures/*.json`) | Every component and action in every state; each client has a test that decodes and renders all fixtures |
| **Gallery screen** (`/dev/gallery`, admin/dev only) | All components on one screen — open on web and iOS side by side to compare |
| Snapshot tests (Rust) | JSON of each production screen for representative inputs |
| Snapshot tests (clients) | Rendered images of fixtures (iOS: swift-snapshot-testing; web: Playwright screenshots) |
| `just ui-preview <route>` | Prints the JSON for a route against the local database |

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
