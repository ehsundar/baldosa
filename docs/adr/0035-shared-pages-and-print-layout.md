# ADR-0035 · CMS pages shared with named people, and a print layout (BUI 1.3)

- **Status:** Accepted (2026-12-19, the owner); decisions 1–3 built
- **Date:** 2026-12-19

## Context

The owner wants to write their résumé in the CMS as a page, show it to chosen people, and print it from the
browser (⌘P) as a clean A4 document to save as a PDF and upload elsewhere. Today every published page is
public, listed on the blog if it is a post, and prints with the app's chrome and theme.

Two needs, both wanted as properties of any CMS page rather than a one-off:

- **Restricted access.** A page that is published but readable only by the people it is shared with, and
  not indexed by search engines or AI crawlers, nor listed anywhere on the site.
- **Print.** A page that prints as a document: A4, no navigation or toolbar, light, sensible breaks.

Forces: the web app is a static SPA drawing BUI from the server (ADR-0007, ADR-0020, no server
rendering); BUI is data only (ADR-0008); apps never read another app's schema (ADR-0034); identity can
already create a person by email before they sign in (ADR-0031); every action needs a permission (ADR-0023).

The owner first considered **secret links** (anyone with the URL may read) and dropped them as too complex:
tokens, revocation, expiry, and several layers of `noindex` / `robots.txt` handling for pages that would be
reachable without signing in.

## Decision

1. **Visibility per page:** `public` (default) or `restricted`, a live setting on the page, not part of
   revisions. A restricted page is shown to editors (`cms.admin.view`) and to the people it is shared with;
   signed out it is a 401 (the shell signs in and comes back), signed in otherwise a 404. It is never listed
   and is sent `Cache-Control: private, no-store`. No anonymous access of any kind: no secret links.
2. **Shares are platform user ids.** An editor shares by email; the CMS gets the person's id from identity's
   `POST /internal/users` (finding or creating them, ADR-0031) and stores `(page_id, user_id)` in its own
   `page_shares`. The CMS gets a service secret and `create_people` in identity's config.
3. **`cms.page.shared`** is published on the bus, in the same transaction, when a person is added, carrying
   the page, its URL, the person and who shared it, so an app (Messaging) can notify them later. Other
   changes stay `cms.page.updated`.
4. **Print is a property of the content:** `layout { print: a4 | null, look: screen | paper, file_name }`
   on the draft and every revision.
5. **BUI 1.3** adds, as data: a screen `document` (`paper`, `look`, `file_name`), which makes the web client
   apply a print stylesheet (no chrome, light, `@page` A4) and, for `paper`, an on-screen A4 sheet; an action
   `print`; and `hstack.wrap`. Clients below 1.3 are sent none of it.
6. **Résumé blocks** `entry` and `tags` are CMS block types rendered from existing BUI components; no
   multi-column layout for now.

Details: [Shared pages and print layout](../../cms/docs/shared-pages-and-print.md).

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| **Secret share links** (`/c/s/{token}`, revocable, optional expiry) | Readers need no account; easy to paste into an application form | Anonymous reach means `X-Robots-Tag`, meta robots and AI-crawler rules, each imperfect for a SPA; token storage, revocation and expiry screens. Dropped by the owner as too complex |
| **Unlisted pages** (normal URL, hidden from lists, `noindex`) | Tiny change | Not access control: anyone who guesses or is forwarded the URL reads it; `noindex` on a SPA relies on JavaScript and well-behaved crawlers |
| **Share by email, matched on `X-Auth-Email`** | No call to identity | Breaks if the person's email changes; differs from ADR-0031's way of naming people before they sign in |
| **Server-rendered or generated PDF** (headless browser, PDF library) | Exact output, a download button | A new rendering stack and process; the owner rejects server rendering; the browser's print already makes PDFs |
| **A résumé template** (ADR-0029 document with typed fields) | Structured data | Templates have no repeated groups; the owner wants a page of text, and print as a property of every page |

## Consequences

- Any page, in any space and any app's mount, can be restricted or printable; the résumé is just the
  first such page.
- Readers of a restricted page need a platform account (Google sign-in). That is a hurdle for a recruiter
  who will not sign in; the PDF from the print layout is the answer for them.
- The CMS gains a dependency on identity's internal API for adding people (not for reading pages).
- Screens of restricted pages depend on the viewer, so they are never cacheable by a shared cache; if
  content later moves to the public bucket (ADR-0011), restricted pages must stay out of it.
- BUI 1.3 needs schema, fixtures and web renderer work; iOS ignores `document` and `print` until it can print.
- The browser's own print header and footer remain the reader's choice in the print dialog.
- Follow-up: a Messaging template subscribed to `cms.page.shared`.
