# Shared pages and print layout

> **Status:** §1 (restricted pages) and §2 (print layout) **built** (2026-12-19). Decision:
> [ADR-0035](../../docs/adr/0035-shared-pages-and-print-layout.md). [CMS](cms.md) describes what runs.

**Summary.** Two page features for the CMS, first used for the owner's résumé. A page can be **restricted**:
published, but readable only by editors and the people it is **shared** with, who sign in with the platform
sign-in. And a page can have a **print layout**: in a browser, ⌘P (or a *Print* button) gives a clean A4
document with no app chrome, ready to save as a PDF. Two new block types, `entry` and `tags`, give a résumé
its shape without writing BUI JSON. Sharing a page publishes `cms.page.shared` on the bus, so an app
(Messaging, later) can tell the person.

Out of scope: links that open a page without signing in (considered and dropped: see ADR-0035), iOS
printing, and multi-column layouts.

## 1. Restricted pages

### 1.1 Who may read

`pages.visibility` is `public` (the default, today's behaviour) or `restricted`. It applies to pages and
posts; fragments stay what they are (embedded only, never shown on their own), and a restricted page may
include public fragments.

| Reader | Gets |
|---|---|
| Anyone, on a `public` page | The page (as today) |
| Signed out, on a `restricted` page | **401**: the BUI shell starts the platform sign-in and comes back to the page. The title is not shown |
| Signed in, neither shared with nor an editor | **404**, the same as a page that does not exist |
| Signed in and shared with, or holding `cms.admin.view` | The page |

The CMS already receives `X-Auth-User-Id` on every screen route, through `/c/api` and every app's
`/pages/…` mount (`forward_auth` in `cms_pages`); public screens just ignore it today. A restricted page
works the same in the `site` space and in a mounted space (`/tiles/pages/…`).

- Restricted screens are sent with `Cache-Control: private, no-store` (their `ETag`s stay).
- Restricted pages are never listed: not on `/blog`, not in the home's blog embed, nor in any later list,
  sitemap or search.
- The share button still shares the page's ordinary URL; whoever opens it must be on the list.
- Because the page sits behind sign-in, crawlers (search engines and AI) only ever get a 401: no
  `robots.txt` or `noindex` handling is needed.

### 1.2 Sharing with someone

The editor types an email. The CMS asks identity for that person (`POST /internal/users`
`{email, origin: "invited", on_behalf_of: <editor>}`, ADR-0031), which finds them or creates them before
they ever sign in; their first sign-in with that verified email claims the row. The CMS stores the **user
id**, so access follows the account, and reads nothing from identity's schema (ADR-0034).

Configuration: identity's `[apps.cms]` has `create_people = true` and a `service_secret`; the CMS's
`[identity]` has `internal_url` (identity's internal listener) and the same `service_secret`
(`cms/src/identity.rs`, timeout `limits.api.identity_timeout_secs`). Development: `dev-cms-service-secret`
on both sides (`config/dev.toml` sets identity's). Production: every `deploy.sh config` fills in whichever
side is missing (`cms_link`) and restarts the apps when it did. Without a usable secret (empty, or `dev-`
in production) sharing is off: adding someone is an `error` with code `sharing_off`, logged at start-up.
While identity cannot answer, adding someone is an `error` (`identity_unavailable`); a bad email is
`invalid` on `email`; over identity's daily cap, `over_cap`. Reading pages never calls identity.

When identity erases a person who never signed in (`identity.user.erased`, ADR-0031), the subscription
`cms.shares-forget-people` deletes their shares.

### 1.3 Data

```sql
ALTER TABLE pages
    ADD COLUMN visibility text NOT NULL DEFAULT 'public'
        CHECK (visibility IN ('public', 'restricted'));

CREATE TABLE page_shares (
    page_id  uuid        NOT NULL REFERENCES pages (id) ON DELETE CASCADE,
    user_id  uuid        NOT NULL,          -- the platform user (identity); no foreign key across schemas
    email    text        NOT NULL,          -- as identity answered, shown to editors only
    added_by uuid,                         -- a platform user id (no users table, ADR-0037)
    added_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (page_id, user_id)
);
CREATE INDEX page_shares_user_idx ON page_shares (user_id);
```

Visibility and shares are **live settings**, not part of the draft or of revisions: making a page
restricted or removing someone takes effect at once, without publishing. Restoring a revision does not
change them. The number of people per page is capped by `limits.content.shares_per_page`.

### 1.4 Admin

| Route | Presentation | Shows |
|---|---|---|
| `/admin/pages/{id}/settings` | sheet | Visibility (`choice`: *Everyone* / *Only people I share with*); later the print layout (§2.1). A fragment gets an explanation instead |
| `/admin/pages/{id}/people` | push | The people it is shared with (email, added when, by whom; **Remove**), **Add someone** (an email) |

The page editor shows a *Restricted* banner and "Readers: Editors and N people"; its menu gains *Who can
read it* and *People (N)*. The space's page list badges restricted pages.

| Action | Params | Does |
|---|---|---|
| `admin.page.settings` | `id`, `visibility` (later also `version`, `print`, `look`, `file_name` for the draft's layout) | Sets visibility (live). A fragment cannot be restricted, nor a restricted page become a fragment (`invalid`) |
| `admin.share.add` | `id`, `email` | Finds or creates the person, adds them; publishes `cms.page.shared`. Adding someone already there is `ok` and publishes nothing |
| `admin.share.remove` | `id`, `user_id` | Removes them; publishes `cms.page.updated` (with `removed_user_id`) |

Each needs `cms.<action id>`; the `cms.editor` role's `cms.admin.*` already covers them. Every change goes
to `audit_log`.

### 1.5 Events

In the same transaction as the change ([Bus](../../bus/docs/bus.md) §7), keyed by the page id:

| Topic | When | Payload |
|---|---|---|
| `cms.page.shared` | A person is added to a page | the usual page fields (`page_id`, `space`, `path`, `kind`, `title`, `by`), `url` (the page's public URL), `published` (bool), `visibility`, `user_id`, `email`, `shared_by` (user id), `shared_by_name` |
| `cms.page.updated` | Visibility changed, a person removed (later: layout changed) | the usual page fields, plus `visibility` (and `removed_user_id` for a removal) |

Nothing subscribes to `cms.page.shared` at first. Messaging can later send "*Amir shared Résumé with you*"
from it with a template of its own ([Messaging](../../messaging/docs/messaging.md)); it must skip
`published: false` until the page is published, or wait for `cms.page.published`.

## 2. Print layout

### 2.1 The page's layout

`pages.layout` (and `page_revisions.layout`), JSON, part of the content, so it is drafted, published and
restored with the blocks:

```json
{ "print": "a4", "look": "paper", "file_name": "Amir Ehsandar – CV" }
```

| Field | Values | Effect |
|---|---|---|
| `print` | `null` (default) · `a4` | Turns on the document print style and the *Print* button |
| `look` | `screen` (default) · `paper` | `paper` shows the page on screen as an A4 sheet, so what you see is what prints |
| `file_name` | text, ≤ `limits.content.file_name_chars`; default the title | The document title while printing, which browsers offer as the PDF's name |

Editors set it in the page's *Details* sheet (*Printing*, *On screen*, *PDF file name*), saved with
`admin.page.update`; a form without these fields leaves the layout as it is.

### 2.2 BUI 1.3

Data only, as ever (ADR-0008); clients below 1.3 get none of it and the page reads as today.

| Addition | Shape | Web client |
|---|---|---|
| Screen `document` | `{ "paper": "a4", "look": "screen" \| "paper", "file_name"? }` | While the screen is on top: `html[data-bui-document]`. In `@media print`: hide the shell (navigation, top bar, toolbar, other stack entries), force the light palette with black text on white, `@page { size: A4; margin: 14mm 16mm }`, `break-inside: avoid` on sections, cards and stacks, links printed as their text. `look: paper` draws a 210 mm-wide sheet with a shadow on screen. `beforeprint` / `afterprint` swap `document.title` for `file_name` |
| Action `print` | `{ "type": "print" }` | `window.print()`. The CMS puts *Print* in the toolbar of pages whose layout has `print` |
| `hstack.wrap` | `bool`, default false | Children wrap onto new lines (skill badges). Every web `hstack` already wraps, so this is for clients whose native stack does not |
| Icon `print` | | Baldosa's own (docs/baldosa-logo) |

The CMS always builds `document` and the *Print* button; `Screen::for_client` drops both for clients below
1.3 (capability negotiation, BUI §9), like every 1.x addition. `print` takes an optional `fallback` action,
as actions added in 1.x do. iOS ignores `document` and `print` until it has a printing renderer.

The browser's own header and footer (URL, date, page numbers) are the reader's choice in the print dialog
("Headers and footers"); the page cannot turn them off without losing its margins on later pages.

### 2.3 Résumé blocks

Two block types, turned into existing BUI components by the CMS (no BUI change), each with its own form in
the block editor:

| Block | Fields | Becomes |
|---|---|---|
| `{"type": "entry", …}` | `title` (role), `org`, `place`, `start`, `end` (free text: "2021", "Mar 2024", "now"), `body` (Markdown) | An `hstack`: the title (`headline`) over "org · place" (secondary) on the left, a `spacer`, then `start – end` (`caption`, secondary) on the right; then `body` as Markdown (bullets) |
| `{"type": "tags", "label"?, "items": [...]}` | An optional label, up to `limits.content.tags_per_block` short items | An `hstack` with `wrap`: the label (`callout`) first, then a `badge` per item. Older clients get the same (they wrap or not as their stack does) |

Section headings stay Markdown (`## Experience`). A résumé is then: a Markdown block (name, headline,
contact line), `## Experience` and `entry` blocks, `## Skills` and `tags` blocks.

### 2.4 Preview

`/admin/pages/{id}/preview` carries the draft's `document` and the *Print* button, so an editor checks the
A4 output before publishing. Its "Draft preview" notice, which would print, becomes the title ("Preview: CV")
instead. Revision screens (`/admin/revisions/{id}`) keep their notice and show as web pages.

## 3. Limits

In `cms/server/config/default.toml` ([Limits](../../tiles/docs/limits.md)): built, `limits.content.shares_per_page`
(200), `limits.content.email_chars` (254), `limits.api.identity_timeout_secs` (5),
`limits.content.file_name_chars` (100; BUI allows 120), `tags_per_block` (40), `tag_chars` (40) and
`entry_field_chars` (120).

## 4. Tests

- Built: `cms/server/tests/sharing.rs`, with identity faked on a loopback port. Repository and screens (`sqlx::test`): a restricted page is 401 signed out, 404 for a stranger, shown to a
  person it is shared with and to an editor, missing from `/blog` and the home embed, `no-store`; removing
  someone takes effect at once; restoring a revision keeps visibility.
- Actions: `share.add` with identity faked (found, created, unavailable), idempotent re-add, the
  `cms.page.shared` row on the bus in the same transaction; permissions per action.
- Built: `pages_print_as_a4_documents` in `cms/server/tests/api.rs` (entry and tags saved and refused, the
  layout set, previewed, published, restored and kept across block edits, `document` and *Print* only for
  1.3) and unit tests in `content/mod.rs`.
- Built: fixtures `screen.document`, `action.print` and `component.hstack_wrap` in
  `bui/contracts/bui-fixtures/`; `bui` tests for `for_client` and `file_name`; Vitest for the `<html>`
  marks, the title swap and `print`.
- Built: `just print-check` (`bui/web/scripts/print-check.mjs`, part of `just ci` where Chrome is installed)
  prints the whole web shell showing `screen.document` to PDF with Playwright and headless Chrome, and
  checks one A4 page, no shell, white, only the document's text, and the file name as the title.

## 5. Order of work

1. Migration, visibility and shares in the CMS (reading rules, admin, events), identity client and config. **Done.**
2. BUI 1.3 (`document`, `print`, `hstack.wrap`) in the crate, schema, fixtures and `@ehsandar/bui`. **Done.**
3. Layout on pages and revisions, the details sheet, `entry` and `tags` blocks, preview. **Done.**
4. The résumé itself, restricted and shared.
