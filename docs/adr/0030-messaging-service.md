# ADR-0030 · A platform messaging service: templated messages to user ids, through swappable connectors

- **Status:** Accepted (step 2, the messaging core, built 2026-12-16; step 3, the inbox in apps, 2026-12-17;
  step 4, email through Resend, built 2026-12-17, not yet switched on in production)
- **Date:** 2026-12-14

## Context

Apps need to reach people outside the screen they are looking at: a rental about to expire (Baldosa's
roadmap has had "expiry reminder emails" since M6 was written), a receipt, a notice about a new feature, an
invitation to someone who has never signed in, and later marketing. The channels will grow: email first,
then SMS, WhatsApp, Telegram, push, and whatever comes next. Providers change (price, deliverability,
region), so the code that sends must not know which provider is behind a channel.

The owner's requirements (2026-12-14):

- **Any connector**, behind an interface, so one can be added or switched easily.
- **Templates only**: nothing arbitrary leaves the platform. An app asks for a template with parameters;
  it never sends free text.
- **On the bus** ([ADR-0027](0027-postgres-bus.md)) for tracking, decoupling, monitoring and retries.
- **Recipients are identity user ids only.** No app and no messaging screen takes an email address or a
  phone number. To reach someone who has never signed in, the identity service creates the person first
  ([ADR-0031](0031-people-before-sign-in.md)), so every message belongs to a user id and the person sees it
  once they sign in.
- Decided with the owner on 2026-12-14: a **new service** (not a crate in each app); a template's
  **definition is code** and its **wording is a CMS document**; the first pass builds the **dev**, **email**
  (one HTTP provider) and **in-app inbox** channels; this record and its design document come first.

Constraints: copy that should change without a release belongs to the CMS ([ADR-0021](0021-cms-content-service-mounts-and-embeds.md),
[ADR-0029](0029-cms-templates-and-documents.md)); BUI is data, never code ([ADR-0008](0008-own-sdui-protocol.md));
SQL only ([ADR-0009](0009-sql-first-no-orm.md)); every action needs a permission ([ADR-0023](0023-permissions-per-action.md));
native processes behind one Caddy ([ADR-0019](0019-native-processes-one-caddy-monorepo.md)); caps in `[limits]`.

## Decision

1. **A service, `messaging/`** (server on `127.0.0.1:8088` public, `127.0.0.1:8089` internal; database
   `messaging`; registered in identity as app `messaging` at `/messaging`). It owns message templates'
   definitions, every message and its dispatches, the inbox, preferences and consent, suppressions,
   campaigns, connectors and provider webhooks. Apps own none of that.
2. **Message templates are code.** One TOML file per template in `messaging/server/templates/`
   (`baldosa.rental-expiring.toml`), compiled in and checked by tests: id, **category** (`transactional`,
   `service`, `invitation`, `marketing`), the **channels** it may use, typed **parameters** with rules
   capped by `[limits.messaging]`, which **apps may request** it, and whether it may reach someone who has
   **never signed in**. A breaking change is a new id, as with CMS templates.
3. **Wording is a CMS document.** The CMS gets a template `messaging.copy` (subject, preheader, email body
   in Markdown, inbox title and body, and later SMS and push text); one document per message template,
   `external_ref = message:<id>`, edited and published by editors. Messaging subscribes to the CMS's
   `document.*` events for that template, checks every placeholder against the definition's parameters, and
   keeps the **last valid published revision** locally. A send pins the revision it used. A copy that refers
   to an unknown parameter is refused (shown in the admin) and the previous one stays in use. Sending never
   waits for the CMS.
4. **Placeholders, not a template language.** `{{param}}` only; no conditions, loops or filters. Values are
   escaped for where they land (Markdown, HTML, plain text) and URLs must be `https` on an allowed host.
5. **Recipients are user ids.** Addresses are resolved when a dispatch is sent: the email from identity's
   internal API, channel endpoints that are not identity facts (a push subscription, a Telegram chat) from
   messaging's own `endpoints`. Messages store the user id, never the address; a dispatch keeps a masked
   address for support.
6. **A connector is a trait**, one implementation per provider (`dev`, then one email provider; later
   SMS, WhatsApp, Telegram, push), with a uniform outcome (`sent`, retry later, permanent failure, suppress
   the address) and an optional webhook parser for delivery receipts, bounces and complaints. **Which
   connector serves a channel is configuration** (`[channels.email] connector = "…"`), so switching provider
   is a config change and a deploy. The **inbox** is a channel inside the service, not a connector: every
   message is kept there, whatever else is sent.
7. **Everything runs on messaging's bus.** The internal API (`POST /internal/messages`, signed like the
   store's contract, idempotent per app and key) records the request and publishes `message.requested`;
   `message-plan` checks the person, consent and copy, renders, writes the inbox item and one dispatch per
   external channel; `dispatch-send.<channel>` (one subscription per channel, so one provider's outage
   dead-letters only its channel and can be paused alone) calls the connector with the dispatch id as the
   idempotency key; provider webhooks are verified and published as `provider.event` for `dispatch-status`.
   Apps send through **their own bus** (a remote subscription `deliver.messaging`), so a request survives
   messaging being down.
8. **Consent is enforced by the service, per category and channel.** `transactional` always reaches the
   inbox and email; `service` is on by default and can be turned off; `marketing` needs an opt-in;
   `invitation` reaches only people who have never signed in, at most `limits.messaging.invitations_per_person`
   times. Every non-transactional email carries a one-click unsubscribe (RFC 8058) that works without
   signing in. Hard bounces and complaints suppress the address.
9. **The inbox is BUI served by messaging** and mounted in every app through a gateway snippet
   (`messaging_inbox`), as the CMS's `/content/` is: screens under `/inbox/`, actions `inbox.*`, plus an
   unread count for the shared shell's bell. A person who signs in for the first time finds every message
   sent to them before.
10. **Campaigns** (notices and marketing to many people) are an admin feature of messaging: a template,
    parameters, an audience (explicit user ids, or a role, or everyone, filtered by consent) and a time;
    fanned out in batches on the bus.

Detail: [Messaging](../../messaging/docs/messaging.md).

### As built (step 2)

Built locally on 2026-12-16 (not deployed), with these decisions ([Messaging §15a](../../messaging/docs/messaging.md#15a-step-2-as-built-2026-12-16)):

1. Copy: CMS template `messaging.copy` in the unmounted space `messaging`; editor documents (null
   `owner_id`, only for `create = "editor"` templates) with a unique `external_ref`, created and edited in
   the CMS admin, seeded by `cms seed` from `messaging/server/copy/<id>.md`; publish `on_save`, the CMS
   `version` is the revision and messaging keeps every revision; resync with `cms resend --app messaging`.
2. Identity's `user.*` events arrive at `/internal/identity/events` and are re-published as
   `identity.user.*`; `people-sync` sends `platform.invitation` for `user.created` with origin `invited` and
   forgets a person on `user.erased`.
3. Messaging is registered in identity's config: `[apps.messaging]`, `[subscribers.messaging]`, role
   `messaging.admin`.
4. Markdown → BUI lives in `bui_server::markdown` (feature `markdown`).
5. Email is rendered and sent through `dispatch-send.email` to the `dev` connector (`dev_outbox`); consent
   is config defaults, the `preferences` table and the invitation caps.
6. Hosting is development only (justfile, `Caddyfile.dev`, CI `messaging.yml`).
7. Admin: overview, messages, templates, outbox, bus; the inbox's screens, actions and unread count are
   served at `/v1/mounts/{app}/…` and tested directly (the snippet and the bell are step 3).

Step 3 (2026-12-17, [Messaging §15b](../../messaging/docs/messaging.md#15b-step-3-as-built-2026-12-17)): the
`messaging_inbox` snippet (development gateway; production with step 4), `<app>.inbox.*` in `member`, and
the bell (`createApp({ inbox: true })`, Baldosa's dock), hidden where the count answers `404`.

Step 4 (2026-12-17, [Messaging §15c](../../messaging/docs/messaging.md#15c-step-4-as-built-2026-12-17)): the email
provider is **Resend** (idempotency keys, Svix-signed webhooks, an EU region) and the sender is **per app**
(`[channels.email.senders]`). Built: the Resend connector, its webhooks (`provider.event` →
`dispatch-status`), suppressions, unsubscribe links (signed tokens, RFC 8058 one-click), the inbox's
preferences screen, the staging `allow_only`, the admin's Suppressions, and production hosting
(`messaging.service`, gateway routes, `deploy.sh messaging-link`, released behind `vars.MESSAGING_ENABLED`).

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| A `messaging` crate each app embeds (its own DB and bus) | No new process; no hop | Consent, suppressions, provider keys, webhooks and the inbox duplicated per app; a person's history spread over every app |
| Apps call a provider directly | Least code today | Every app holds provider keys and its own retries; free text leaves the platform; switching provider touches every app |
| A SaaS notification platform (Knock, Novu, Courier) | Many channels, preferences and an inbox off the shelf | Personal data and every message in a third party; another account and bill; their template languages, not ours; recipients need their contact details pushed to it |
| Wording in repo files with the definition | One file per template, simplest | Every wording change is a release; against ADR-0021 (copy belongs to the CMS) |
| Definition and wording both in the CMS | Editors could add templates | A new template is a contract with code (its parameters, who sends it); it should be reviewed and tested like code |
| A real template language (Handlebars, Tera, MiniJinja) | Conditions and loops in copy | Logic in content, a new dependency, and errors at send time; placeholders cover every message planned |
| Apps send addresses (email, phone) | No identity change | Exactly what the owner ruled out; no history for people who sign in later; consent and suppression cannot follow the person |

## Consequences

- One place to see every message to a person, its wording revision, each channel's outcome and retries
  (`/admin/bus` and the messaging admin). Adding a channel is a connector and config; adding a message is a
  template file, a copy document and a release.
- Apps lose the ability to send free text, on purpose. A message that needs a new parameter needs a release.
- Messaging depends on identity (addresses, people) and the CMS (copy, through events it caches). Identity
  being down delays external dispatches (they retry); the CMS being down changes nothing until copy is edited.
- The platform becomes an email sender: SPF, DKIM and DMARC for `ehsandar.dev`, a provider account, bounce
  and complaint handling, and the legal rules for marketing and invitations (UK PECR / GDPR) must be kept;
  the service is where they are kept.
- The shell in `@ehsandar/bui` gains an inbox entry with an unread count, and every app that shows it
  imports one more gateway snippet; `/inbox/` and `inbox.*` become reserved in those apps.
- The CMS's Markdown-to-BUI code is needed by messaging for inbox bodies; it moves to `bui-server`.
