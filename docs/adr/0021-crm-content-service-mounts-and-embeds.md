# ADR-0021 · A content service (CRM) whose pages other apps mount and embed

- **Status:** Accepted
- **Date:** 2026-12-06

## Context

The platform needs content that is written and changed without a release: the blog, the site's own pages,
and pages and snippets inside apps (Baldosa's "what a listing gets you" page and the tip that invites people
to add a listing; Finexito's help). Until now every word lived in Rust screen builders.

The owner wants one content system (called the CRM) that:

- has its own path and serves its pages itself (`/crm/`, the blog);
- lets another app show a **whole page** at the app's own path (`/baldosa/pages/listing/features`) and
  **embed** a piece of content inside one of its own screens (the listing editor), both as BUI;
- is administered through BUI screens and actions built like every other API, by the same people signed in
  the same way, with extra access ([ADR-0022](0022-platform-roles.md)).

Constraints: BUI carries data, never code ([ADR-0008](0008-own-sdui-protocol.md)); SQL only
([ADR-0009](0009-sql-first-no-orm.md)); one Caddy with apps on paths ([ADR-0017](0017-single-origin-path-routing.md),
[ADR-0019](0019-native-processes-one-caddy-monorepo.md)); BUI is shared and grows with each app
([ADR-0020](0020-shared-bui-react-shadcn-static-web.md)).

## Decision

1. **A new app, `crm/`** (Rust server `crm` on `127.0.0.1:8084`, database `crm`, a thin `@ehsandar/bui` web
   app at `/crm/`). It owns content in **spaces**: `site` (its own pages and the blog), `baldosa`,
   `finexito`. A page is addressed by `(space, path)`, has a kind (`page`, `post`, `fragment`), a draft and
   immutable published **revisions**. Its body is a list of **blocks** stored as JSON: `markdown` (converted
   to BUI on the server; clients never parse Markdown), `bui` (one BUI component, validated by the `bui`
   types) and `fragment` (another fragment of the same space, included on the server).
2. **Mounts at the gateway.** An app's screen routes under `/pages/` belong to the CRM: Caddy sends
   `/<app>/api/v1/ui/screens/pages/*` to the CRM as `/v1/ui/screens/mounts/<app>/pages/*` (same
   `forward_auth` as the app's API). The CRM answers a normal BUI screen whose `route` is the host's
   (`/pages/listing/features`), so the host's client shows it like any of its own screens and links in it
   resolve in the host's route space. The host app's server needs no code.
3. **`embed`, a BUI 1.2 component.** `{type: "embed", route, fallback}`: the client fetches
   `GET /v1/ui/screens{route}` from the same API the screen came from and draws that screen's `body` in place.
   With mounts, `route: "/pages/blocks/listing-tips"` embeds CRM content in any app. Rules: the embedded
   screen's title, toolbar, footer and presentation are ignored; an `embed` inside embedded content renders
   its fallback (one level only); while loading the client shows a skeleton and on any failure the
   `fallback`; `fallback` is required and core-only; 1.0/1.1 clients get the fallback from the server.
   Embedded content is for showing: actions in it go to the host's API like any other.
4. **Admin is BUI on each app's own API.** The CRM's admin screens are under `/admin/…` and its actions are
   `admin.*`, built and tested like members' screens and gated by platform roles. No separate admin web app
   yet; a later `/admin` shell can mount each app's admin the same way (decision 2).
5. Content is public and served from the CRM's API for now (strong `ETag`s). Publishing content to the
   public bucket ([ADR-0011](0011-bucket-first-public-reads.md)) is deferred until traffic needs it.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| A headless CMS (Strapi, Directus, Ghost) | Editor UI for free | Node/PHP process or SaaS; its own users and sign-in; content in its format, not BUI; against ADR-0019/0020 |
| Content inside each app's database | No new service | Every app re-implements pages, revisions, Markdown and admin |
| Host app's server fetches CRM content and inlines it | No protocol change | Every app needs an HTTP client, timeouts and caching; one slow CRM call slows every screen |
| Client embeds by app id (`{app: "crm", route}`) | Explicit | Clients (iOS) need an app → origin map; links would resolve in the CRM's routes, not the host's |
| Admins write raw BUI JSON only | Nothing to convert | Unusable for the blog; Markdown blocks cover prose, `bui` blocks the rest |
| Store HTML | Familiar | Clients would parse HTML: rejected by ADR-0008 |

## Consequences

- One more process, database and gateway block (`crm`), and one more mount line per app that shows content.
- `/pages/` is reserved in every app that mounts the CRM; apps must not define their own screens there.
- BUI 1.2 adds `embed`; web renders it now, iOS gets fallbacks until it implements 1.2.
- Embedded content is drawn by the host's renderer with the host's theme, so CRM content looks native in
  every app. It cannot style itself, by design.
- Without bucket publishing every content view reaches the CRM; fine at today's traffic, revisit with
  ADR-0011's publisher.
