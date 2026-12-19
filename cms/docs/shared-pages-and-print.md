# Shared pages and print layout

> **Status: proposed (2026-12-19), not built.** Decision: [ADR-0035](../../docs/adr/0035-shared-pages-and-print-layout.md).
> Until it is built, [CMS](cms.md) describes what runs.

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
works the same in the `site` space and in a mounted space (`/baldosa/pages/…`).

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

This needs, in identity's `[apps.cms]`: a `service_secret` (today empty) and `create_people = true`, and
the CMS an `identity` client (`[cms.identity]` URL and secret), as Baldosa's `auth::identity`. While
identity cannot answer, adding a person fails with a banner; reading pages does not need identity.

### 1.3 Data

```sql
ALTER TABLE pages
    ADD COLUMN visibility text NOT NULL DEFAULT 'public'
        CHECK (visibility IN ('public', 'restricted'));

CREATE TABLE page_shares (
    page_id  uuid        NOT NULL REFERENCES pages (id) ON DELETE CASCADE,
    user_id  uuid        NOT NULL,          -- the platform user (identity); no foreign key across schemas
    email    text        NOT NULL,          -- as identity answered, shown to editors only
    added_by uuid        REFERENCES users (id),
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
| `/admin/pages/{id}/settings` | sheet | Visibility (`choice`: *Everyone* / *Only people I share with*) and the print layout (§2.1) |
| `/admin/pages/{id}/people` | push | The people it is shared with (email, added when, by whom; **Remove**), **Add someone** (an email) |

The page editor shows a *Restricted* badge and the number of people; its menu gains *Settings* and
*People*.

| Action | Params | Does |
|---|---|---|
| `admin.page.settings` | `id`, `version`, `visibility`, `print`, `look`, `file_name` | Sets visibility (live) and the draft's layout (needs `version`) |
| `admin.share.add` | `id`, `email` | Finds or creates the person, adds them; publishes `cms.page.shared`. Adding someone already there is `ok` and publishes nothing |
| `admin.share.remove` | `id`, `user_id` | Removes them; publishes `cms.page.updated` |

Each needs `cms.<action id>`; the `cms.editor` role's `cms.admin.*` already covers them. Every change goes
to `audit_log`.

### 1.5 Events

In the same transaction as the change ([Bus](../../bus/docs/bus.md) §7), keyed by the page id:

| Topic | When | Payload |
|---|---|---|
| `cms.page.shared` (new) | A person is added to a page | `page_id`, `space`, `path`, `title`, `url` (the page's public URL), `published` (bool), `user_id`, `email`, `shared_by` (user id), `shared_by_name` |
| `cms.page.updated` | Visibility changed, a person removed, layout changed | as today, plus `visibility` |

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

### 2.2 BUI 1.3

Data only, as ever (ADR-0008); clients below 1.3 get none of it and the page reads as today.

| Addition | Shape | Web client |
|---|---|---|
| Screen `document` | `{ "paper": "a4", "look": "screen" \| "paper", "file_name"? }` | While the screen is on top: `html[data-bui-document]`. In `@media print`: hide the shell (navigation, top bar, toolbar, other stack entries), force the light palette with black text on white, `@page { size: A4; margin: 14mm 16mm }`, `break-inside: avoid` on sections, cards and stacks, links printed as their text. `look: paper` draws a 210 mm-wide sheet with a shadow on screen. `beforeprint` / `afterprint` swap `document.title` for `file_name` |
| Action `print` | `{ "type": "print" }` | `window.print()`. The CMS puts *Print* in the toolbar of pages whose layout has `print` |
| `hstack.wrap` | `bool`, default false | Children wrap onto new lines (skill badges) |

The CMS adds `document` only when the client says 1.3 or more (capability negotiation, BUI §9). iOS
ignores `document` and `print` until it has a printing renderer.

The browser's own header and footer (URL, date, page numbers) are the reader's choice in the print dialog
("Headers and footers"); the page cannot turn them off without losing its margins on later pages.

### 2.3 Résumé blocks

Two block types, turned into existing BUI components by the CMS (no BUI change), each with its own form in
the block editor:

| Block | Fields | Becomes |
|---|---|---|
| `{"type": "entry", …}` | `title` (role), `org`, `place`, `start`, `end` (free text: "2021", "Mar 2024", "now"), `body` (Markdown) | An `hstack`: role and organisation (`headline`) on the left, `start – end` (`caption`, secondary) on the right; `place` under it; then `body` as Markdown (bullets) |
| `{"type": "tags", "label"?, "items": [...]}` | An optional label, up to `limits.content.tags_per_block` short items | Optional `caption` label, then an `hstack` with `wrap` of `badge`s (on 1.2 clients a `rich_text` line joined with " · ") |

Section headings stay Markdown (`## Experience`). A résumé is then: a Markdown block (name, headline,
contact line), `## Experience` and `entry` blocks, `## Skills` and `tags` blocks.

### 2.4 Preview

`/admin/pages/{id}/preview` carries the draft's `document` and the *Print* button, so an editor checks the
A4 output before publishing.

## 3. Limits

New under `[limits.content]` in `cms/server/config/default.toml`: `shares_per_page`, `file_name_chars`,
`tags_per_block`, `tag_chars`, `entry_field_chars` ([Limits](../../tiles/docs/limits.md)).

## 4. Tests

- Repository and screens (`sqlx::test`): a restricted page is 401 signed out, 404 for a stranger, shown to a
  person it is shared with and to an editor, missing from `/blog` and the home embed, `no-store`; removing
  someone takes effect at once; restoring a revision keeps visibility.
- Actions: `share.add` with identity faked (found, created, unavailable), idempotent re-add, the
  `cms.page.shared` row on the bus in the same transaction; permissions per action.
- Render: `entry` and `tags` validate as BUI; `document` only for 1.3 clients.
- BUI: fixtures for `document`, `print` and `hstack.wrap` in `bui/contracts/bui-fixtures/`; Vitest for the
  print class and the title swap; a Playwright print-to-PDF snapshot of a sample résumé (one A4 page, no
  chrome).

## 5. Order of work

1. Migration, visibility and shares in the CMS (reading rules, admin, events), identity client and config.
2. BUI 1.3 (`document`, `print`, `hstack.wrap`) in the crate, schema, fixtures and `@ehsandar/bui`.
3. Layout on pages and revisions, the settings sheet, `entry` and `tags` blocks, preview.
4. The résumé itself, restricted and shared.
