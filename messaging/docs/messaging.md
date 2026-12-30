# Messaging (templated messages to people, any channel)

> **Status: accepted; steps 1–6 of §15 built (2026-12-18; not yet switched on in production: the owner does that,
> [Platform runbook §7](../../platform/docs/runbooks/platform.md#7-one-off-messagings-first-deploy-email-through-resend)).** Decisions:
> [ADR-0030](../../docs/adr/0030-messaging-service.md) (the service, templates, connectors, the bus),
> [ADR-0031](../../docs/adr/0031-people-before-sign-in.md) (people in identity before they sign in),
> [ADR-0034](../../docs/adr/0034-one-database-schema-per-app.md) (one database and one bus: requests and
> events arrive as bus messages, not signed HTTP). Step 1, identity's
> part: [Identity §14](../../identity/docs/identity.md#14-people-before-they-sign-in-and-events). Step 2, the messaging core:
> as built in §15a; the inbox in apps §15b, email §15c, the first real messages §15d, campaigns §15e.
> The `device` channel (notifications on mosaic devices) is §5a, as built §15f. The rest of step 7 (other
> channels) is not built.

**Summary.** `messaging/` is a platform service that sends **templated messages to identity user ids**
over any **channel**: the in-app **inbox** always, **email** first, and later SMS, WhatsApp, Telegram and
push. An app never sends text and never names an address: it asks for a **message template** (code, in
the repository) with **parameters**, for a **user id**. The template's **wording** is a **CMS document**
that editors change without a release. Messaging checks the person, their **consent** for the template's
**category**, renders the wording, keeps the message in the person's inbox, and sends one **dispatch** per
external channel through the **connector** configured for that channel; providers are switched in config.
Every step is a delivery on the platform's one **bus**, with retries, dead letters and a timeline per message.
People who have never signed in are created in identity first, so when they sign in they find everything
that was sent to them.

---

## 1. Ideas

| Term | Meaning |
|---|---|
| **Message template** | A file `messaging/server/templates/<id>.toml`: id, category, channels, parameters, who may request it. Code |
| **Copy** | The wording of a message template: a CMS document of template `messaging.copy`, `external_ref = message:<id>`. Content |
| **Message** | One request for one person: template, user id, parameters, the copy revision used, the requesting app and its idempotency key |
| **Channel** | `inbox`, `email`, `device` (a person's mosaic devices, §5a); later `sms`, `whatsapp`, `telegram`, `push` |
| **Connector** | Code that sends to one provider for one channel (`dev`, `resend`, `mosaic`, `postmark`, `smtp`, `twilio-sms`, `telegram-bot`, `web-push`…) |
| **Dispatch** | One message on one external channel: the connector used, a masked address, its status, the provider's id |
| **Category** | Why the message is sent, which decides consent: `transactional`, `service`, `invitation`, `marketing` (§6) |
| **Campaign** | One template sent to an audience, in batches, by an admin (§9) |

```mermaid
flowchart LR
    subgraph apps[Apps]
        bal[Baldosa]
        fin[Tasks]
        idn[identity]
    end
    bal & fin & idn -- "&lt;app&gt;.messaging.request" --> mbus[(the one bus)]
    mbus -- messaging.requests --> mi[accept: template, params]
    mi -- messaging.message.requested --> mbus
    mbus -- message-plan --> plan{person · consent · copy}
    plan -- inbox item --> mdb[(PostgreSQL baldosa<br/>schema messaging)]
    plan -- messaging.dispatch.send.email --> ds[dispatch-send.email]
    ds -- connector --> prov[Email provider]
    plan -- messaging.dispatch.send.device --> dd[dispatch-send.device]
    dd -- messaging.device.notify --> mos[mosaic]
    prov -- webhook --> mp[messaging public :8088<br/>/messaging/hooks/…]
    mp -- messaging.provider.event --> mbus
    plan -. GET /internal/users/{id} .-> ii[identity internal :8082]
    cms[CMS] -- cms.document.* --> mbus
    idn -- identity.user.* --> mbus
    browser[Browser in any app] -- /<app>/api/v1/ui/screens/inbox/* --> gw[Caddy messaging_inbox] --> mp
```

## 2. Message templates (code)

One TOML file per template, `messaging/server/templates/<id>.toml`; `<id>` is `<app>.<name>` and the app
prefix says who owns it (`platform.` for identity's). Every file is compiled in (`include_str!`); a test
loads them all, checks every rule against `[limits.messaging]`, and renders each with its sample parameters
and its seeded copy. Templates change additively (a new optional parameter, another channel, a relaxed
rule); anything else is a new id, and a test compares each file with `templates/.released/` as the CMS does.

```toml
id = "tiles.rental-expiring"
name = "Rental about to expire"          # admin only
category = "transactional"               # transactional | service | invitation | marketing
channels = ["inbox", "email"]            # inbox is always implied; the rest are sent if allowed
senders = ["tiles"]                         # apps allowed to request it (default: the id's prefix)
reach_never_signed_in = false            # may it go to someone who has never signed in? (§6)
link = "{{tile_url}}"                    # the inbox item's and email button's target (a url parameter)

[[params]]
name = "x"
type = "integer"
min = 0
[[params]]
name = "y"
type = "integer"
min = 0
[[params]]
name = "ends_at"
type = "datetime"                        # rendered in the person's time zone, en-GB, e.g. "Tue 22 Dec, 18:00"
[[params]]
name = "tile_url"
type = "url"                             # https on public_origin only, unless allow_hosts says otherwise
[[params]]
name = "ad_title"
type = "text"
max_len = 60
required = false

[sample]                                 # for tests, the admin preview and "send me a test"
x = 12
y = 40
ends_at = "2026-12-22T18:00:00Z"
tile_url = "https://baldosa.app/tiles/@12,40"
ad_title = "Ehsan's bakery"
```

| Parameter type | Value | Rules | Rendered |
|---|---|---|---|
| `text` | one line | `required`, `max_len` (≤ `limits.messaging.param_text_chars`) | Escaped for Markdown, HTML or plain text |
| `integer` | integer | `min`, `max` | `1,234` |
| `datetime` | RFC 3339 | — | The person's zone when known, else UTC, en-GB |
| `url` | `https://…` | host is `public_origin`'s, or in `allow_hosts` | As a link target only, never as visible text |
| `user` | a user id | — | That person's display name (identity), for "Ana invited you" |
| `coins` | integer | `min` | "12 coins" |

Parameters are data, never markup: a value never becomes Markdown or HTML, so a name like
`[click](https://evil)` is shown as typed. Unknown parameters are refused at request time.

## 3. Copy (CMS documents)

The CMS gains one template file, `cms/server/templates/messaging.copy.toml` ([Templates and documents](../../cms/docs/content-templates.md)):

| Field | Type | Cap | Used by |
|---|---|---|---|
| `email_subject` | `text` | 150 | email |
| `email_preheader` | `text` | 150 | email (the grey line after the subject) |
| `email_body` | `markdown` | 20 000 | email (HTML and a plain-text part) |
| `email_button` | `text` | 40 | email (the label of the `link` button; none when empty) |
| `inbox_title` | `text` | 120 | inbox |
| `inbox_body` | `markdown` | 5 000 | inbox |
| `push_title`, `push_body` | `text` | 60, 180 | device (plain text, one line each; later push too) |
| `sms_text` *(later)* | `long_text` | 640 | sms, whatsapp |

Policy: space `messaging` (not mounted), `create = "editor"`, `read = "owner"` (editors only in practice),
`publish = "on_save"`: the CMS's `version` is the revision, and a half-edited wording is held back by
messaging's check below rather than by a Publish step (the CMS has no draft for documents). One document
per message template, owned by nobody (`owner_id` null), `external_ref = message:<id>`; editors write them
in the CMS admin's **Documents** (**+** new, **Edit**), and `cms seed` creates them from
`messaging/server/copy/<id>.md` (TOML front matter, one string per field, nothing after it). The
template projects every field, so `cms.document.saved` carries the whole wording.

**Messaging keeps the copy it may use.** Messaging's `copy-check` subscription (`messaging.copy-check`)
takes the CMS's `cms.document.*` from the one bus, like Baldosa and Tasks do; the CMS needs no link
for it (`[apps.messaging] templates = ["messaging.copy"]` only says who owns the template):

1. finds the message template from `external_ref` (unknown: stored as refused, "Copy for no template" in
   the admin's Templates; another CMS template or no `message:` name: skipped);
2. checks every `{{name}}` in every field against the template's parameters, and that every channel the
   template uses has its fields (email needs subject and body; device needs `push_title` and `push_body`);
3. stores the revision in `copies` as `valid` or `refused` with the reasons. A refused revision never
   replaces the last valid one; the admin's Templates screen shows it in red with the problem.

A message uses the newest valid revision at plan time and records `copy_rev`, so the admin can always show
exactly what someone received. A template the CMS has never sent copy for goes out with the seed compiled into messaging
(a release just before `cms seed`). One whose copy is refused or withdrawn makes `message-plan` retry, and
dead-letter after its attempts (visible, replayable once the copy is published). A revision delivered
again is checked again (a deploy may have changed the template). A hidden document's revisions are
withdrawn until it is shown again; a deleted one's for good. For a fresh database or a missed event,
`cms resend --app messaging` publishes every `messaging.copy` document again (no listing endpoint).

### 3.1 Rendering

- Placeholders are `{{name}}`, nothing else: no conditions, loops, filters or includes. An optional
  parameter that is absent renders as nothing.
- Markdown with the CMS's rules (no raw HTML, links `https` only), then:
  - **email**: one HTML layout in code (`messaging/server/src/render/email.html`: the mark, a serif headline, always warm paper,
    `light only`), inline CSS, the body, the button, a footer with why the person gets it (the category's
    sentence, from a CMS fragment) and, unless transactional, the unsubscribe link; plus a plain-text part;
  - **device**: the title and text as plain text, cut with `…` to `[limits.messaging.device]`;
  - **inbox**: BUI components, by the Markdown-to-BUI code that moves from the CMS to `bui-server`.
- Rendering is pure (`render(template, copy, params, person) -> Rendered`), tested with every template's
  sample, and run again for the admin preview.

## 4. People and addresses

- **Recipients are user ids** ([ADR-0031](../../docs/adr/0031-people-before-sign-in.md) for people who have not
  signed in), with one exception ([ADR-0067](../../docs/adr/0067-write-to-us-and-messages-to-an-address.md)): a template with `to_address = true` may go to one
  email address (`MessageRequest::to_address`), for a visitor's answer or a sign-in link. Only transactional email, no inbox item; the address is in
  `messages.address` until the message is sent, skipped or has failed, and is then deleted with the parameters, which the admin never shows (a
  sign-in code is among them). The message itself goes after `limits.messaging.address_messages_days` (30). Provider events may hold addresses too.
- **Facts about the person** come from identity when the message is planned, `GET /internal/users/{id}`:
  status, email, `email_verified`, name, `first_sign_in_at`, time zone (later). A suspended or unknown
  person: the message is `skipped` with the reason (an unknown id is a `Fatal`, so it shows as dead).
- **Endpoints** that are not identity's (a push subscription, a Telegram chat id, later) are messaging's,
  in `endpoints`, registered by the person from messaging's own screens. Phone numbers, when SMS comes, are
  identity facts (verified by a code), not endpoints.
- A dispatch keeps a **masked address** (`a•••@gmail.com`) and a SHA-256 of the normalised address, for
  support and suppression; never the address.
- **Suppression.** A hard bounce, a complaint or an invalid number puts the address's hash in
  `suppressions` (channel, hash, reason). A suppressed address is never sent to again, even if another
  person gets it; the admin can lift a suppression. The inbox is never suppressed.

## 5. Connectors

```rust
pub enum Channel { Email, Sms, WhatsApp, Telegram, Push }

pub struct Outgoing<'a> {
    pub dispatch_id: Uuid,            // also the idempotency key sent to the provider
    pub address: &'a Address,         // Email("…"), Phone("+44…"), Chat("…"), Push(subscription)
    pub content: &'a Rendered,        // Email { subject, preheader, html, text, headers }, Text { body }, Push { … }
    pub category: Category,           // providers with separate streams (transactional / broadcast)
    pub tags: &'a [(&'a str, String)],// template id, message id: echoed back in webhooks
}

pub struct Sent {
    pub provider_id: Option<String>,  // matches the provider's webhooks to this dispatch
}

pub enum SendError {
    Retry { reason: String, after: Option<Duration> }, // 429, 5xx, timeouts: the bus retries
    Permanent { reason: String, suppress: bool },      // invalid address, rejected: dispatch failed
}

pub trait Connector: Send + Sync + 'static {
    fn id(&self) -> &'static str;                     // "resend", "dev"
    fn channel(&self) -> Channel;
    fn send<'a>(&'a self, out: Outgoing<'a>) -> BoxFuture<'a, Result<Sent, SendError>>;
    /// Provider callbacks (delivered, bounced, complained, opened…), if the provider has them.
    fn webhook(&self) -> Option<&dyn WebhookVerifier> { None }
}

pub trait WebhookVerifier: Send + Sync {
    fn verify(&self, headers: &HeaderMap, body: &[u8]) -> Result<Vec<ProviderEvent>, WebhookError>;
}
```

- **Boxed futures, no new crate**: `BoxFuture` is `Pin<Box<dyn Future<Output = …> + Send + 'a>>`, so
  connectors are `Arc<dyn Connector>` chosen at start-up, with no `async-trait` dependency.
- **Configuration picks the connector per channel**; the code never names a provider outside
  `connectors/`:

  ```toml
  [channels.email]
  connector = "resend"                     # or "dev", "postmark", "smtp"…
  from = "baldosa.app <hello@baldosa.app>"
  reply_to = ""                            # empty: no Reply-To

  [connectors.resend]
  kind = "resend"
  api_key = ""                             # messaging.connectors.resend.api_key in /etc/baldosa/secrets.toml
  webhook_secret = ""                      # messaging.connectors.resend.webhook_secret
  base_url = "https://api.resend.com"

  [connectors.dev]
  kind = "dev"                             # keeps what would be sent; never in production for real channels
  ```

  Several connectors of one kind may exist (two accounts); a channel with no connector is off, and its
  dispatches are `skipped` ("channel off"). Production refuses `dev` for a channel unless
  `allow_dev_in_production` names it, and refuses empty keys for an enabled connector.
- **First connectors.** `dev` (every channel; writes the rendered message to `dev_outbox`, shown in the
  admin and by `messaging admin outbox`, with a link, signed and short-lived, to open the email's HTML) and **one email provider**
  over HTTPS with `reqwest` (already a dependency of the platform): **Resend** (chosen 2026-12-17: accepts an
  `Idempotency-Key`, Svix-signed webhooks, an EU region; built in step 4, §15c).
- **Adding a channel** is a `Channel` variant, its `Rendered` shape, the copy fields for it (an additive
  change to `messaging.copy`), a connector, and config. **Switching a provider** is a config change.
- Connectors run in `dispatch-send.<channel>` (§7), so a connector never touches the database: it gets an
  `Outgoing` and returns an outcome. A test double (`connectors::scripted`) returns scripted outcomes.

## 5a. The device channel

A message may also be a **notification on the person's mosaic devices** ([ADR-0053](../../docs/adr/0053-notifications-on-the-device.md)),
with a sound; a tap opens an app at a route. A template that lists `device` in `channels` has a table:

```toml
channels = ["inbox", "device"]

[device]
app = "timer"                # a mosaic app id; `home`, the launcher, for the platform's own notices
route = "/start/{{minutes}}" # default "/": the app's first screen
sound = "notice"             # notice (default), up, down, tick, none
```

- `app` and `route` may hold placeholders of `text` and `integer` parameters (an integer is written
  plainly, `1234`). They are checked when the template loads (known parameters, and a valid result with the
  sample) and again for each message: a bad app or route skips the dispatch with the reason, and the inbox
  still has the message. An empty route is `/`.
- **The connector is `mosaic`**, on by default in development and production: no provider, address or
  secret. `dispatch-send.device` publishes, in the transaction that marks the dispatch `sent`, topic
  `messaging.device.notify`, key the user id, dedup `device:<dispatch id>`:

  ```json
  {"dispatch_id": "0193…", "user_id": "0193…",
   "notification": {"app": "timer", "route": "/start/10", "title": "…", "text": "…", "sound": "notice"}}
  ```

  `app` is `[a-z][a-z0-9_]{0,14}`; `route` starts with `/`, at most 127 bytes; `title` is 1 to 60
  characters and `text` 0 to 180. mosaic (`mosaic.notifications`) knows which devices the person has. `sent`
  means handed to mosaic, not shown: a person with no device is `sent` too.
- Consent is per category as for email (§6). There are no unsubscribe links (the preferences screen has
  the toggles), so `[unsubscribe] secret` does not matter here, and invitations never go to devices.
- **`mosaic.notice`** (service; inbox and device; sent by messaging) is the template for campaigns: `headline`
  (60), `message` (180), `app` (15) and an optional `route` (127).

## 6. Categories and consent

| Category | Examples | Inbox | Email | Unsubscribe link (email) |
|---|---|---|---|---|
| `transactional` | Receipt, rental expiring, a report on your ad resolved, sign-in from a new device | always | always (unless suppressed) | no |
| `service` | A new feature, a change to terms, planned downtime | always | on by default; the person may turn it off per channel | yes |
| `invitation` | "Ana invited you to Baldosa" | always | only to people who have **never signed in**, at most `limits.messaging.invitations_per_person` in `invitation_window_days`, and one per inviter | yes (also stops further invitations) |
| `marketing` | Offers, newsletters | always | **only with an opt-in** for that channel | yes |

On **devices**: `transactional` always, `service` on by default, `marketing` only with an opt-in for devices,
`invitation` never.

- **Preferences** are per person, category and channel (`preferences`), with defaults from config
  (`[categories.service] email = true`). The person changes them on the inbox's **Preferences** screen; an
  unsubscribe link changes the same rows.
- **Unsubscribe without signing in.** Non-transactional emails carry `List-Unsubscribe: <https://baldosa.app/messaging/u/{token}>`
  and `List-Unsubscribe-Post: List-Unsubscribe=One-Click` (RFC 8058). The token is an HMAC of
  `(user id, category, channel, issued day)` with `[unsubscribe] secret`, so no table is needed; `POST` turns
  the preference off at once; `GET` shows a small page with the same button (mail scanners only `GET`).
  Tokens stay valid for `limits.messaging.unsubscribe_token_days`.
- **Caps.** Non-transactional messages to one person are capped at `limits.messaging.non_transactional_per_person_per_day`;
  a message over the cap goes to the inbox only. Transactional messages are not capped but are deduplicated
  (the app's idempotency key).
- **Consent is checked at plan time**, not at request time, so a preference changed while a campaign is
  queued is respected. Every decision is written on the dispatch (`skipped: no marketing opt-in`).
- **Lawful basis** (UK PECR / GDPR) is not code, but the categories map to it: transactional and service
  are the contract; invitations rely on the inviter's request, capped; marketing needs consent, recorded in
  `preferences` with `source` (`settings`, `sign_up`, `import`) and time.

## 7. The flow on the bus

### 7.1 Requesting a message (apps → messaging)

An app asks for a message by publishing, in the transaction of the change that caused it, on **its own**
topic `<app>.messaging.request` (`messaging_client::send` / `request` build it):

```text
topic   tiles.messaging.request          (the prefix is the asking app)
key     tiles:0193…                      (the app and the first recipient)
payload { "template": "tiles.rental-expiring",
          "to": ["0193…"],               // 1 … limits.messaging.recipients_per_request user ids
                                         // or "to_role": "admin": whoever has the role (ADR-0066),
                                         // or "to_address": "a@b.c": templates that allow it (ADR-0067)
          "params": { "x": 12, "y": 40, "ends_at": "…", "tile_url": "…" },
          "correlation_id": "0193…",     // optional: the app's story (the rental)
          "send_at": null }              // optional: a time, at most limits.messaging.max_delay_days ahead
```

- Messaging's `messaging.requests` subscription (`*.messaging.request`) reads the asking app from the topic.
  It must be listed in `[apps.<app>]` (or be messaging itself); its `templates` patterns and the
  template's `senders` must both allow the template. The bus message id is the idempotency key: the same
  `(app, key, user)` again answers the same message ids and does nothing.
- It inserts one `messages` row per recipient and publishes `messaging.message.requested` for each (key =
  user id, so one person's messages are planned in order; `available_at = send_at`). Nothing is checked
  against the person here (that is plan time), so a request needs identity only for `to_role`.
- A refusal (`unknown_template`, `template_not_allowed`, `invalid_params` with one sentence per problem,
  `params_too_large`, `bad_recipients`, `send_at_too_late`, an app not in `[apps]`) is a **dead delivery**
  with the reason, in the bus admin; a database error is retried. Repeated recipients count once. With `to_role` instead of `to`,
  identity is asked who has the role when the request is taken; nobody is a skipped delivery, identity away a retried one.
  Messaging's own messages (invitations, app `messaging`) go through the same code (`requests::accept`).
- The key of a request to a role is its own (`<app>:role:<role>:<correlation>`). Otherwise the key is `<app>:<first recipient>`, so a dead request blocks only that app's later requests for that
  person, until the admin replays or skips it.

**`messaging-client`** (`messaging/client`, a path dependency like `bus`) holds the wire types
(`MessageRequest`, `Accepted`, `Refusal`, `Queued`), `topic(app)` / `app_of(topic)`, and
`send(app, template, user, params)` / `request(app, &MessageRequest)`, which return the `bus::Message` an
app publishes: `publisher.publish(tx, messaging_client::send("tiles", "tiles.rental-expiring", user, params))`.

### 7.2 Inside messaging

| Topic | Subscription | Does |
|---|---|---|
| `messaging.message.requested` | `message-plan` (local; calls identity first) | Person facts from identity; status and `reach_never_signed_in`; newest valid copy; render; insert the **inbox item**; per external channel of the template: consent, cap, suppression, endpoint → a `dispatches` row `queued` (publish `messaging.dispatch.send.<channel>`, key `user:channel`) or `skipped` with the reason. Message `planned` |
| `messaging.dispatch.send.<channel>` | `dispatch-send.email` (remote; one per channel) | Resolve the address (identity's email at send time), connector `send` with the dispatch id as idempotency key → `sent` + provider id; `Retry` → back-off; `Permanent` → `failed` (and a suppression when asked). Bus retry policy per channel in `[channels.*] retry` |
| `messaging.dispatch.send.device` | `dispatch-send.device` | Publishes `messaging.device.notify` for mosaic (§5a) → `sent` |
| `messaging.provider.event` | `dispatch-status` (local) | Match by provider id (or the tags): `delivered`, `bounced` (suppress if hard), `complained` (suppress, and turn marketing off), `opened` and `clicked` only if `[channels.email] track = true` (off by default) |
| `cms.document.saved` · `deleted` | `copy-check` (local) | §3 |
| `messaging.campaign.started` · `messaging.campaign.page` | `campaign-start`, `campaign-page` (local) | §9 |
| `identity.user.*` (identity's, on the one bus) | `people-sync` (local) | `user.created` with `origin` `invited`: a `platform.invitation` request; `user.erased`: delete the person's messages, inbox, preferences, endpoints; keep suppressions (hashes) |
| schedule `inbox-prune` | `inbox-prune` | Archived items older than `retention.archived_inbox_days` |

As built (step 2):

- Subscription names in this section are messaging's (`messaging.message-plan` on the bus).
- The send topic is per channel, `messaging.dispatch.send.<channel>` (`.email`), so each
  `dispatch-send.<channel>` subscription sees only its own; key `user:channel`, dedup `send:<dispatch id>`.
- An unknown person is `skipped` ("identity does not know this person"), like a suspended one, rather than a
  dead delivery: the Messages screen shows it. Identity being away, or copy that is not valid, is retried.
- The rendered content is kept on the dispatch (`dispatches.content`, migration 0002) from plan to send,
  so sending never renders again, and cleared once the dispatch is final. The address is read from
  identity again at send time (masked and hashed on the dispatch; never stored).
- Identity's events are its own topics on the one bus; `people-sync` takes `identity.user.*` and acts on
  `identity.user.created` and `identity.user.erased` (others are skipped). `identity.user.created` with `origin` `invited` becomes a `platform.invitation`
  request from app `messaging` (key `invitation:<user id>`): `inviter` = `created_by_user`, `join_url` =
  `<public_origin>/<created_by_app>/`, or `<public_origin>/` for identity's own admin (`platform`). Without a
  `created_by_user` (identity's CLI) nothing is sent: the template names the inviter. `user.erased` deletes
  the person's messages (with dispatches, inbox items and dev outbox entries) and preferences, and clears
  their id as `messages.inviter`.
- Consent at plan time: transactional always; otherwise the person's `preferences` row, else
  `[categories.<category>] <channel>`; invitations only to people who never signed in, at most
  `invitations_per_person` emailed in `invitation_window_days` and one per inviter (the template's first
  `user` parameter, `messages.inviter`); every non-transactional message counts towards
  `non_transactional_per_person_per_day`. Only queued or sent dispatches count.
- A connector's `Retry` after the bus's `max_attempts` marks the dispatch `failed` ("gave up after …").
- Connectors: `dev` (keeps what it "sent" in `dev_outbox`; production switches a channel served by it off
  unless `allow_dev_in_production`) and `scripted` (tests). Resend and its webhooks came with step 4 (§15c).

The provider webhook (`POST /messaging/hooks/{connector}` on the public listener) verifies the provider's
signature, publishes `messaging.provider.event` (dedup by the provider's event id) and answers `200`; it does nothing
else, so it cannot fail half-way.

### 7.3 States

```mermaid
stateDiagram-v2
    [*] --> requested
    requested --> planned: message-plan
    requested --> skipped: person suspended / unknown / not allowed
    state dispatch {
        [*] --> queued
        queued --> sent: connector ok
        queued --> failed: permanent / attempts exhausted
        queued --> skipped_d: consent / cap / suppressed / channel off
        sent --> delivered: provider event
        sent --> bounced
        delivered --> complained
    }
```

A message's own status is `requested`, `planned` or `skipped`; each channel's result is on its dispatch.
The inbox item exists as soon as the message is planned.

### 7.4 Status back to apps

Not in the first pass: no app needs to know whether an email was opened. When one does, messaging gets
`[subscribers.<app>] topics = ["dispatch.failed"]` and delivers like the CMS (§8.1 of
[Templates and documents](../../cms/docs/content-templates.md)).

## 8. The inbox

Every planned message has an **inbox item** (title, body as BUI, link, category, `read_at`,
`archived_at`). The inbox is BUI served by messaging and shown **inside every app** through a gateway mount,
like the CMS's `/content/`:

```caddy
# A host app's inbox (ADR-0030): screens under /inbox/, actions inbox.*, the unread count.
#   import messaging_inbox <app path> <app id> <identity internal> <messaging upstream>
(messaging_inbox) {
	@inbox path {args[0]}/api/v1/ui/screens/inbox {args[0]}/api/v1/ui/screens/inbox/* {args[0]}/api/v1/ui/actions/inbox.* {args[0]}/api/v1/inbox/*
	handle @inbox {
		forward_auth {args[2]} { uri /verify?app={args[1]} copy_headers X-Auth-User-Id X-Auth-Name X-Auth-Permissions }
		uri replace {args[0]}/api/ /v1/mounts/{args[1]}/ 1
		reverse_proxy {args[3]}
	}
}
```

| Route (as the host sees it) | Presentation | Shows |
|---|---|---|
| `/inbox` | push | The person's items, newest first, unread in bold, paged by `limits.messaging.inbox_page_size`; refresh key `inbox` |
| `/inbox/{id}` | push | One item: title, body, the link as a button; opening it marks it read |
| `/inbox/preferences` | sheet | Per category (not transactional) and channel: toggles; the email address shown read-only from identity with "managed by your account" |
| `GET /v1/inbox/unread` | JSON | `{"unread": 3, "poll_secs": 60}` for the shell's bell (cheap; `ETag`; `poll_secs` is `limits.messaging.inbox_poll_secs`) |

| Action | Permission (host app's, as for content) | Does |
|---|---|---|
| `inbox.read` · `inbox.unread` | `<app>.inbox.read` | Mark |
| `inbox.archive` · `inbox.archive_all` | `<app>.inbox.archive` | Hide from the list |
| `inbox.preferences.save` | `<app>.inbox.preferences` | Change preferences |

- As built (step 2, tested directly; the snippet, the bell and the `member` permissions are step 3, the
  preferences screen step 4, §15c): messaging answers `GET /v1/mounts/{app}/ui/screens/inbox[/{id}]`,
  `POST /v1/mounts/{app}/ui/actions/inbox.*` and `GET /v1/mounts/{app}/inbox/unread` (weak `ETag` of the
  count), so the snippet's rewrite is `{args[0]}/api/v1/ → /v1/mounts/{args[1]}/` for screens and actions
  and `{args[0]}/api/v1/inbox/ → /v1/mounts/{args[1]}/inbox/`. Unread items carry a "New" badge (BUI rows
  have no bold); `inbox.archive_all` is a confirmed toolbar button; an archived item still opens from a
  link. Actions are idempotent per `Idempotency-Key` under `<app>:<action>`.
- The `member` role gains `*.inbox.*` for each app that mounts it (`tiles.inbox.*`, `todos.inbox.*`,
  `store.inbox.*`).
- **One inbox across apps.** Items from every app appear in every app's inbox, each labelled with its app
  (a person has one platform account); the item's link opens in the app it belongs to.
- **The shell.** `createApp` in `@ehsandar/bui` gains an `inbox` option: a bell with the unread count in
  the app bar, polling `GET /v1/inbox/unread` every `inbox_poll_secs` while visible, opening `/inbox`.
  As built (step 3): the interval comes with the count (`poll_secs`), so no client carries the number; the
  count is also asked for when the page becomes visible and whenever the shell's screens change (a `304`
  when nothing did). A `404` means the app has no inbox mount: the bell stays hidden and stops asking, so
  an app can opt in before messaging is deployed where it runs. The poller is `UnreadPoller` (also
  `useUnread`); Baldosa, whose shell is its own, shows it as an Inbox tab in the dock with the same badge.
- **First sign-in.** Because messages were addressed to the person's id all along, the inbox simply has
  them. Invitations and other items sent before `first_sign_in_at` are shown under "Before you joined".

## 8a. Write to us

[ADR-0067](../../docs/adr/0067-write-to-us-and-messages-to-an-address.md), `messaging/server/src/contact.rs`. No address of ours receives email: every email's footer leads to Help
(`[contact] help_path`), and Help to this form. An app mounts it with `import contact_screens` in the gateway and gives `member` `<app>.contact.send`.

| Route or action (as the host sees it) | |
|---|---|
| `/contact?about=<route>` | The form, signed in or not; a visitor also leaves an address. "Include which phone and browser I use" can be switched off |
| `contact.send` | Keeps it in `contact_messages`, publishes `messaging.contact.received` (no words in it) and tells everyone with `[contact] alert_role` that somebody wrote (`platform.contact-received`). A person gets a copy (`platform.contact-copy`), a visitor does not |
| `/admin/contact`, `/admin/contact/{id}` | Who waits, oldest first; the answer goes out once by email (`platform.contact-answer`), or it is closed without one |

`/inbox/emails` is the short version of the preferences for the You page: the reminder before a tile comes down, and news. Caps: `[limits.messaging.contact]`;
messages are pruned after `keep_days`, and go with the person's account.

## 9. Campaigns

An admin sends one template to many people: notices (`service`), marketing (`marketing`) and batches of
invitations (`invitation`, to people an admin or an import created in identity).

- **Compose** (admin screens): template (only those whose `senders` include `messaging`), parameters (one
  set for everyone; `user` parameters are per person), audience, time. **Audience**: explicit user ids
  (pasted, at most `limits.messaging.campaign_ids_max`), a role, everyone, or never-signed-in people with
  `origin = imported`; consent filters it at plan time, so the screen shows an estimate, not a promise.
- **Preview** with the sample person; **send me a test** (to the admin's own id, marked `[test]`);
  **schedule** or **start**, and **pause** / **cancel** while running.
- **Fan-out on the bus.** `campaign.started` pages the audience (identity's `GET /internal/users?…` for
  roles and everyone) and publishes one `campaign.batch` per `limits.messaging.campaign_batch_size` ids;
  each batch inserts messages (idempotency key `campaign:<id>:<user>`) and publishes `message.requested`,
  so a 50 000-person campaign never runs in one transaction and can be resumed after a crash.
- **Throughput.** `dispatch-send.email` is throttled per connector (`[connectors.*] per_second`) so a
  campaign never trips the provider's rate limit; transactional messages share the channel, so campaigns
  use a separate subscription `dispatch-send.email.bulk` with a lower priority (its own workers).
- As built (step 6, §15e): the bus has no priorities, so campaigns are **paced when requested** instead:
  `[channels.<channel>] bulk_per_second` (default 1; Resend allows 2 requests a second) spaces each page's
  messages, and the next page is due when the last of them is. Each page is a `campaign.page` delivery
  that reads `campaign_batch_size` ids after the campaign's `cursor` (pasted ids from
  `campaign_recipients`; the rest from identity's listing, which leaves out people who never signed in
  unless the template reaches them) and inserts their messages with the key `campaign:<id>`. Pasted ids
  are capped at `campaign_ids_max` (1,000: they come in one admin form). The audience has no estimate
  beyond the count of pasted ids. Pausing stops at the next page (the page in flight still goes out);
  cancelling also skips the campaign's messages not yet planned. User parameters (an invitation's
  inviter) default to the composing admin. Campaign templates so far: `platform.notice` (service),
  `platform.news` (marketing), `mosaic.notice` (service, to devices, §5a) and `platform.invitation`. A
  template on several channels is paced at the slowest one's `bulk_per_second` (`device`: 10).

## 10. Data (schema `messaging` in `baldosa`)

SQL only, `messaging/server/migrations/`; the bus in schema `bus`.

| Table | Holds |
|---|---|
| `copies` | `template`, `rev` (the CMS revision), `document_id`, `fields` jsonb, `status` (`valid`, `refused`), `problems`, `received_at`; the newest valid per template is the one in use |
| `messages` | `id` (v7), `template`, `user_id`, `app`, `idempotency_key`, `params` jsonb, `category`, `copy_rev`, `campaign_id`, `test` (an admin's test, marked `[test]`), `correlation_id`, `status`, `skip_reason`, `requested_at`, `send_at`, `planned_at`; unique `(app, idempotency_key, user_id)` |
| `dispatches` | `id` (v7), `message_id`, `channel`, `connector`, `status`, `reason`, `address_masked`, `address_hash`, `provider_id`, `attempts`, `queued_at`, `sent_at`, `final_at` |
| `inbox_items` | `id`, `message_id`, `user_id`, `app`, `title`, `body` jsonb (BUI), `link`, `category`, `created_at`, `read_at`, `archived_at`; index `(user_id, archived_at, created_at desc)` |
| `preferences` | `(user_id, category, channel)`, `enabled`, `source`, `updated_at` |
| `contact_messages` | What people wrote to us and the answer (§8a): `app`, `user_id` or a visitor's `email`, `body`, `about`, `device`, `answer`, `answered_by`, `answered_at` |
| `endpoints` | `id`, `user_id`, `channel`, `value` (encrypted at rest later), `status`, `created_at` (push, Telegram: later) |
| `suppressions` | `(channel, address_hash)`, `reason`, `provider_event`, `created_at`, `lifted_by`, `lifted_at` |
| `provider_events` | `connector`, `event_id` (unique), `dispatch_id`, `kind`, `payload` jsonb, `received_at` (kept `retention.provider_events_days`) |
| `campaigns` | `id`, `name`, `template`, `params`, `audience` jsonb (`ids`, `role`, `everyone`, `imported`), `status` (`draft`, `scheduled`, `running`, `paused`, `done`, `cancelled`), `scheduled_at`, `cursor` and `generation` (where the fan-out stands; a restart makes older pages stale), `requested`, `created_by`, `started_at`, `finished_at` |
| `campaign_recipients` | `(campaign_id, user_id)`: a pasted audience |
| `dev_outbox` | `dispatch_id`, `channel`, the rendered content, `created_at` (dev connector only) |
| `admin_log` | Who did what in the admin (campaigns, suppressions, resends) |

**Retention.** Messages and inbox items are the person's history and stay until they archive and
`retention.archived_inbox_days` passes, or `user.erased`. Rendered emails are not stored (they can be
rendered again from `params` + `copy_rev`); provider events and `dev_outbox` are pruned.

## 11. Admin (section *Messaging*)

| Screen | Shows / does |
|---|---|
| `/admin` | Last 24 h per channel: requested, sent, delivered, failed, bounced; dead deliveries; copies refused; running campaigns |
| `/admin/messages?template&user&status&app&campaign` | Search; a user id from the platform's People screen links here |
| `/admin/messages/{id}` | Parameters, copy revision, the inbox item, each dispatch with its attempts and provider events, the bus timeline; **resend** (a new message with the same parameters) |
| `/admin/templates`, `/admin/templates/{id}` | Definitions, channels, category, senders; copy status per revision (with problems); a preview per channel with the sample; **send me a test** |
| `/admin/campaigns…` | §9: the list; `/new` (a template messaging sends that is not transactional, then its parameters and the audience); `/{id}` (audience, progress per status and channel, a preview with its parameters, **send me a test**, **start**, **schedule**, **pause**, **resume**, **cancel**, a link to its messages; BUI screens do not poll, so while it is under way a **Refresh progress** button, and it refetches when it reappears) |
| `/admin/suppressions` | Search by address (hashed for the lookup, never stored), lift with a note |
| `/admin/contact…` | §8a |
| `/admin/waiting` | Who waits for an answer, for Baldosa's "Today" ([ADR-0072](../../docs/adr/0072-admin-screens-lead-to-other-apps.md)) |
| `/admin/outbox` | The dev connector's messages (development and staging) |

Permissions: `messaging.admin.view`; actions `messaging.admin.message.resend`,
`messaging.admin.template.test`, `messaging.admin.campaign.*`, `messaging.admin.suppression.lift`. New
role `messaging.admin` (`messaging.admin.*`); `admin` has it through `*`. Messaging's part of the bus is in
the admin site's Bus section (the `bus` app, filtered by app `messaging`; [Bus §4](../../bus/docs/bus.md#4-seeing-what-happens)).

## 11a. Identity's part ([ADR-0031](../../docs/adr/0031-people-before-sign-in.md))

> **Built 2026-12-14**, as below except: identity publishes **no** `messaging.send`; messaging turns
> `user.created` with `origin` `invited` into `platform.invitation` (identity stays unaware of templates). The
> admin button is **Add someone**. As built: [Identity §14](../../identity/docs/identity.md#14-people-before-they-sign-in-and-events).

| Change | Detail |
|---|---|
| Migration | `users` gains `origin` (`sign_in` default, `invited`, `imported`), `created_by_app`, `created_by_user`, `first_sign_in_at` (back-filled from `last_sign_in_at`) |
| `POST /internal/users` | `{email, name?, origin, on_behalf_of?}` → `{id, created, signed_in}`; only apps with `create_people = true`; `limits.people_created_per_app_per_day` |
| `GET /internal/users/{id}` | Also `first_sign_in_at`, `origin` |
| `GET /internal/users?role=&signed_in=&origin=&after=&limit=` | Ids only, for audiences |
| Sign-in | Joining a never-signed-in row sets `email_verified`, `first_sign_in_at`; publishes `user.first_sign_in` |
| Bus | Identity adopts the bus: `user.created`, `user.first_sign_in`, `user.suspended`, `user.restored`, `user.erased`, delivered to `[subscribers.messaging]` |
| Admin | People: **Invite** (email, optional name, then the `platform.invitation` message), a "Not signed in yet" badge, **Erase** for never-signed-in people |
| CLI | `baldosa identity admin invite <email> [--name]`, `baldosa identity admin erase <email>` (refuses people who signed in) |

The invitation chain, end to end and on two buses:

```mermaid
sequenceDiagram
    participant A as Admin (or an app's "invite" screen)
    participant I as identity
    participant IB as the one bus
    participant M as messaging
    participant P as Email provider
    A->>I: Invite ana@example.com
    I->>I: create user (origin invited) + publish identity.user.created in one transaction
    IB->>M: people-sync (a delivery of identity.user.created)
    M->>M: user.created (invited) → messaging.message.requested(platform.invitation) → plan: never signed in, invitation cap ok, copy rev 3 → inbox item + dispatch
    M->>P: dispatch-send.email (idempotency key = dispatch id)
    P-->>M: webhook delivered
    Note over A,P: Later: Ana signs in with Google (verified ana@example.com) → same user id → her inbox shows the invitation
```

## 12. Configuration and limits

`messaging/server/config/default.toml` (messaging's defaults in the one configuration tree,
[Apps](../../kit/docs/app-template.md)); production
(`environment = "production"`) refuses `dev` connectors on enabled channels, empty provider keys,
`dev-` secrets and an http `public_origin`.

As built (step 2): the listeners are `[server] bind` / `internal_bind` (the internal one serves only
`/healthz` since ADR-0034); `[channels.email] connector = "dev"` and
`[connectors.dev]`; the caps are in [Limits §8](../../tiles/docs/limits.md#8-configuration). Step 4 added `[unsubscribe]
secret`, `[connectors.resend]`, `[channels.email] senders` (the From per app), `allow_only` and `track`, and
the unsubscribe and webhook caps (§15c); step 6 added `campaign_batch_size`, `campaign_ids_max` and
`[channels.*] bulk_per_second` (§15e). Since ADR-0033 this file is messaging's compiled-in defaults in
the one configuration tree (`[messaging]`, overridable with `BALDOSA_MESSAGING__…`). As designed:

```toml
[listen]
public = "127.0.0.1:8088"
internal = "127.0.0.1:8089"

[identity]
internal_url = "http://127.0.0.1:8082"
service_secret = ""                  # messaging.identity.service_secret

[apps.tiles]                         # who may request messages (by their app on the bus) and which
templates = ["tiles.*"]            # templates; no secret: requests are bus messages (ADR-0034)
[apps.store]
templates = ["store.*"]

[categories.service]
inbox = true
email = true
device = true
[categories.marketing]
email = false                        # opt-in
device = false

[unsubscribe]
secret = ""

[limits.messaging]
recipients_per_request = 100
params_bytes = 8192
param_text_chars = 2000
non_transactional_per_person_per_day = 3
invitations_per_person = 2
invitation_window_days = 90
inbox_page_size = 30
inbox_poll_secs = 60
campaign_batch_size = 500
campaign_ids_max = 1000
unsubscribe_token_days = 365
max_delay_days = 60
webhook_body_bytes = 262144
[limits.messaging.device]            # agreed with mosaic's firmware (§5a)
app_chars = 15
route_bytes = 127
title_chars = 60
text_chars = 180
```

Every cap is also listed in [Limits](../../tiles/docs/limits.md#8-configuration).

## 13. Hosting

| Piece | Where |
|---|---|
| Process | One of the apps of `baldosa.service` (ADR-0040) once `messaging` is in `[serve] apps` of `platform/config/production.toml`; role `messaging` (through the peer map), schema `messaging` in `baldosa` (`setup-host.sh`, ADR-0034) |
| Public listener `:8088` | Caddy: `/messaging/api/*` (`authed_api`, its admin section), `/messaging/hooks/*` (no auth; signatures checked by the connector), `/messaging/u/*` (unsubscribe, no auth) |
| Internal listener `:8089` | `/healthz` only, on loopback; never routed. Requests and identity's and the CMS's events come on the bus (ADR-0034) |
| Mounts | `import messaging_inbox /<app> <app> 127.0.0.1:8082 127.0.0.1:8088` in each app's block, before its `authed_api` |
| Web | None of its own at first: the inbox lives in apps, the admin in the admin site; the unsubscribe page is a server-rendered static HTML response (no Node) |
| Secrets | `/etc/baldosa/secrets.toml`, its `messaging.*` keys: Resend's API key and webhook secret, the identity service secret (shared with identity) and the unsubscribe secret; `platform messaging-link` fills in the last two where missing |
| DNS (Cloudflare) | SPF and DKIM records the provider gives, DMARC `p=none` then `quarantine`, a return-path subdomain; [Platform runbook §7](../../platform/docs/runbooks/platform.md#7-one-off-messagings-first-deploy-email-through-resend) |
| Backups | In the nightly dump of `baldosa` (one schema: `pg_restore -n messaging`) |

## 14. Testing

- Templates: every file loads, every sample renders on every channel with its seeded copy, and the
  released-copy comparison catches breaking changes.
- Rendering: escaping (Markdown, HTML, header injection in subjects), URL hosts, missing optional values.
- Consent and planning: a table test over category × preference × signed-in × suppression × cap.
- Flow: `sqlx::test` with the bus drained by hand (`Bus::drain`) and the `scripted` connector: retries,
  permanent failures, suppression on bounce, idempotent requests, campaign fan-out and resume.
- Connectors: the email provider's request shape and webhook signature against recorded fixtures (no
  network in tests); `dev` end to end in the local stack.
- Identity: create-by-email, the first sign-in claiming the row, erasure, the per-app cap.

## 15. Build order

1. **Identity** (ADR-0031): migration, `POST /internal/users`, the listing, first-sign-in claim, the bus and
   its events, Invite / Erase in the admin and CLI. **Done 2026-12-14.**
2. **Messaging core**: service skeleton (config, listeners, bus, admin section), templates, `messaging.copy`
   in the CMS with seeds and the `copy-check` subscription, the request API and `messaging-client`,
   `message-plan`, the inbox, the `dev` connector. First template: `platform.invitation`. **Done
   2026-12-16** (§15a).
3. **Inbox in apps**: the `messaging_inbox` snippet, the shell's bell, permissions in `member`. **Done
   2026-12-17** (§15b).
4. **Email**: the chosen provider's connector, webhooks, suppressions, unsubscribe, preferences screen,
   DNS records; staging sends to the owner only (`[channels.email] allow_only = ["<owner id>"]`). **Built
   2026-12-17** (§15c); the production switch-on (Resend account, DNS, `MESSAGING_ENABLED`) is the owner's,
   [Platform runbook §7](../../platform/docs/runbooks/platform.md#7-one-off-messagings-first-deploy-email-through-resend).
5. **First real messages**: `tiles.rental-expiring` (a bus schedule in Baldosa, a day before grace),
   `store.receipt`, `platform.invitation` live. **Built 2026-12-17** (§15d).
6. **Campaigns**. **Built 2026-12-18** (§15e).
7. Later, each on its own: SMS / WhatsApp (phone numbers in identity first), Telegram (link a chat from the
   preferences screen), web push (VAPID; a new dependency to decide then), status events to apps,
   languages.

**One bus (ADR-0034, 2026-12-18).** The internal HTTP API (`POST /internal/messages`), the relays of
identity's and the CMS's events (`/internal/identity/events`, `/internal/cms/events`), their secrets and
the apps' `deliver.messaging` subscriptions are gone: apps publish `<app>.messaging.request`, and messaging
subscribes to `identity.user.*` and `cms.document.*` (§7). The "as built" notes below describe each step
as it was built; where they mention those links, §3 and §7 are current.

## 15a. Step 2 as built (2026-12-16)

Decisions taken while building it (also in [ADR-0030](../../docs/adr/0030-messaging-service.md#as-built-step-2) and
[Templates §0](../../cms/docs/content-templates.md)):

1. **Copy** is `messaging.copy` in the CMS space `messaging` (not mounted). Documents get `external_ref`
   (unique per template, in `document.saved` / `document.deleted`) and a null `owner_id`, allowed only for
   `create = "editor"` templates; the CMS admin creates and edits editor documents with the generated form;
   `cms seed` seeds them from `messaging/server/copy/<id>.md`. Publish policy `on_save`: the CMS `version`
   is the revision, and messaging keeps every revision in `copies` (primary key `(document_id, rev)`,
   `withdrawn_at` for hidden or deleted documents). Resync: `cms resend --app messaging`. CMS config
   `[apps.messaging]`, events to `http://127.0.0.1:8089/internal/cms/events` (§3).
2. **Identity's events** arrive at `/internal/identity/events` and become `identity.user.*` on messaging's
   bus; `people-sync` turns an invited person into `platform.invitation` (app `platform`) and forgets an
   erased one (§7).
3. Messaging is **registered in identity's config**: `[apps.messaging]` (its `service_secret` is empty by
   default, set by `just` in development, so production never runs with a dev secret),
   `[subscribers.messaging]` and the role `messaging.admin`.
4. Markdown → BUI is **`bui_server::markdown`** (feature `markdown`), shared by the CMS and messaging.
5. **Email** is rendered in step 2 and goes through `dispatch-send.email` to the `dev` connector
   (`dev_outbox`, the admin's Outbox). Consent = `[categories.*]` defaults + `preferences` + the invitation
   caps.
6. **Hosting is development only** for now: `messaging/justfile`, `Caddyfile.dev`, CI `messaging.yml`. No
   systemd unit, no production Caddy route, no deploy.
7. **Admin**: Overview, Messages, Templates, Outbox, Bus. **Inbox**: its screens, the `inbox.*` actions and
   the unread count at `/v1/mounts/{app}/…`, tested directly; the gateway snippet and the bell are step 3.

Other differences from the design above: listeners are `[server] bind` / `internal_bind`; the send topic is
per channel; an unknown person is skipped rather than dead; rendered content waits on the dispatch; an
invitation from identity's CLI (no inviter) is not sent.

## 16. Open questions

- ~~**Email provider**~~: Resend (decided 2026-12-17, §15c).
- **Languages**: copy is en-GB only now; a `locale` on the person and one copy document per locale later?
- **Erasure of people who signed in**: what messaging forgets is clear; the wallet and other permanent
  records are not (ADR-0031 §5).
- ~~**From address per app**~~: per app (decided 2026-12-17): `[channels.email.senders]`, `from` for the
  rest (§15c).
- **Quiet hours** for non-transactional messages (needs the person's time zone).
- **Who may invite**: admins only at first; a member-facing "invite a friend" in Baldosa needs its own caps
  and abuse handling.

## 15b. Step 3 as built (2026-12-17)

1. **Gateway**: the `messaging_inbox` snippet is in `platform/caddy/snippets.caddy` as §8 shows (one
   rewrite, `<app>/api/v1/ → /v1/mounts/<app>/`, under a named matcher per app as `cms_content` does).
   `Caddyfile.dev` imports it for Baldosa, Tasks and the store; production's `Caddyfile` imports it with
   messaging's deploy (step 4), together with `/messaging/api`.
2. **Permissions**: `member` has `tiles.inbox.*`, `todos.inbox.*` and `store.inbox.*`.
3. **The bell**: `inbox: true` in Tasks' and the store's `createApp`; Baldosa's dock has an Inbox tab.
   The interval is `limits.messaging.inbox_poll_secs`, sent with the count; a `404` (no mount, as in
   production until step 4) hides the bell (§8).
4. **Development**: `just dev` also runs messaging. Wording reaches messaging only from the CMS: after
   `just cms-seed` on a fresh database, run `cms resend --app messaging` (or the CMS must be running while
   it seeds), else messages go out with the compiled seed.
5. Verified end to end on the local gateway: dev sign-in → the count, the list, an item and `inbox.*`
   actions through `/tiles/api`, `/todos/api` and `/store/api`; an admin's Invite → the invitee's first
   sign-in → `platform.invitation` in their inbox, the bell's count 1.

The "Before you joined" grouping (§8) was already drawn in step 2; the preferences screen is step 4.

## 15c. Step 4 as built (2026-12-17)

Decisions: the provider is **Resend**; the sender is **per app**.

1. **Resend connector** (`connectors/resend.rs`): `POST {base_url}/emails` with `Authorization: Bearer`,
   `Idempotency-Key: <dispatch id>` (Resend keeps it 24 h, so a retried send never goes out twice), `from`,
   `to`, `subject`, `html`, `text`, `reply_to`, `headers` and `tags` (template and message; characters
   Resend refuses become `_`). `200 {"id"}` is the provider id. 429, 5xx, 401/403 (a key or domain problem
   the owner fixes) and 409 `concurrent_idempotent_requests` are retried; other refusals fail the dispatch.
   Config `[connectors.resend] api_key, webhook_secret, base_url`; an empty key switches the channel off
   (a configuration problem on the admin overview); production sets `connector = "resend"` in the unit.
2. **Senders per app**: `[channels.email.senders]` maps the template's app (its prefix: `platform`,
   `tiles`, `todos`, `store`) to a From; `from` is the fallback. Checked at start-up (app ids, no empty
   values).
3. **Webhooks**: `POST /messaging/hooks/{connector}` (gateway `messaging_public`, no sign-in) checks the
   Svix signature (`svix-id`, `svix-timestamp`, `svix-signature`; key = base64 after `whsec_`; timestamp
   within `limits.messaging.webhook_tolerance_secs`), drops `opened`/`clicked` unless `[channels.email]
   track`, and publishes `provider.event` (dedup `provider:<connector>:<svix id>`). `dispatch-status` keeps
   each event once (`provider_events`, pruned after `provider_events_days` by the `provider-events-prune`
   schedule) and moves the dispatch forward only: `sent` → `delivered`; `sent`/`delivered` → `bounced` (a
   `Permanent` bounce suppresses; `Temporary` and the like are only recorded) or `complained` (suppresses
   and turns marketing email off for the person); the provider's `email.failed` → `failed`;
   `email.suppressed` → `failed` and suppressed here too.
4. **Suppressions** (migration 0003, `suppressions`): per channel and address hash, with the masked
   address, reason, detail and the provider event; at most one in force per address; lifting keeps the row
   (who, when, a note) and an `admin_log` entry. Checked at plan time for **every** category (also
   transactional) and again at send time (the address may have changed). A connector's
   `Permanent { suppress: true }` suppresses too (Resend's refusals do not ask for it).
5. **Unsubscribe**: non-transactional emails carry `https://baldosa.app/messaging/u/<token>` in the footer,
   the text part and `List-Unsubscribe` with `List-Unsubscribe-Post: List-Unsubscribe=One-Click`; the token
   is `<user>.<category>.<channel>.<day>.<first 32 hex of HMAC-SHA256>` with `[unsubscribe] secret`, valid
   `unsubscribe_token_days`. `GET` shows a page with one button (nothing changes), `POST` (the page's form or
   the mail client's one-click) turns the preference off with `source = 'unsubscribe'`. Without a usable
   secret no link can be made, so non-transactional email is skipped ("no unsubscribe link").
6. **Preferences**: `/inbox/preferences` (a sheet, from the inbox's toolbar) shows a toggle per category
   people choose (`service`, `marketing`; transactional always goes, invitations only reach people who
   never signed in) and channel that is on; `inbox.preferences.save` needs `<app>.inbox.preferences`
   (members have `<app>.inbox.*`) and records `source = 'settings'`. The address is not shown (it is
   identity's).
7. **Staging**: `[channels.email] allow_only` lists the only user ids emailed; anyone else's dispatch is
   skipped ("not on this channel's allow_only").
8. **Admin**: Suppressions (in force, or with lifted ones; search by address, hashed in the action and
   never put in a URL; lift with a note, `messaging.admin.suppression.lift`).
9. **Hosting** (one `baldosa.service` for every app since ADR-0040): then `baldosa@messaging.service` (127.0.0.1:8088 / :8089, user and database `messaging`), the gateway's
   inbox mounts in Baldosa, Tasks and the store, `/messaging/api`, `/messaging/hooks/*` and
   `/messaging/u/*`; `deploy.sh` knows `messaging-api` and `messaging-link` (fills the secrets shared with
   identity and the CMS, and the unsubscribe secret, without changing set values); `deploy.yml` builds and
   checks it always and releases it once `vars.MESSAGING_ENABLED` is true; backups and `setup-host.sh` list
   `messaging`. DNS (Resend's DKIM, return path, DMARC) and switching it on are in the
   [Platform runbook §7](../../platform/docs/runbooks/platform.md#7-one-off-messagings-first-deploy-email-through-resend).

Not done here: no real email has been sent (there is no Resend account yet), so the connector is tested
against Resend's documented request and webhook shapes (and Svix's published signature example) only.
Step 5 (the first real messages) follows.

## 15d. Step 5 as built (2026-12-17)

The first apps ask messaging for messages, through `messaging-client` on their own bus (§7.1).

1. **`tiles.rental-expiring`** (transactional; inbox and email): parameters `x`, `y`, `ends_at` (the end
   of the paid period), `grace_days`, `tile_url` (the tile on the wall, where its sheet offers Renew) and
   the optional `ad_title`. Baldosa's schedule `rentals-remind` (every `sweeper.interval_secs`) marks the
   active rentals whose paid period ends within `limits.rentals.expiry_reminder_secs` (a day; a period no
   longer than that gets none) as reminded of that end (`rentals.reminded_until`) and publishes the
   request in the same transaction, correlated with the rental. A renewal moves the end and re-arms it
   ([Coins §6](../../tiles/docs/coins-and-rentals.md#6-rental-lifecycle)). Links always point at the public site
   (`[messaging] links_base_url`, `https://baldosa.app/tiles`), since messaging takes `https` links on
   its own origin only, whatever Baldosa's `web_base_url` is in development.
2. **`store.coins-asked`**, **`store.coins-given`**, **`store.coins-declined`** (2026-12-30, ADR-0066) came later. **`store.receipt`** (transactional; inbox and email): `product`, `amount` (formatted in the currency
   charged: "£4.50", "120 coins"), `paid_at`, `order_number` (the short number the order page shows) and
   `order_url` (`{public_url}/orders/{id}`: the order page is the receipt and links the invoice). The
   store's `receipt` subscription on `order.paid` publishes it in its delivery's transaction, so money and
   coin orders alike ask once ([Store §6](../../store/docs/store.md#6-invoices-receipts-refunds)).
3. **Apps' links**: `[messaging] secret, internal_url, timeout_secs` in Baldosa and the store
   (`tiles.messaging.secret`, `store.messaging.secret`), messaging's `[apps.tiles]` and new
   `[apps.store]` (`templates = ["store.*"]`). An empty secret, or a `dev-` one in production, switches the
   link off: no `deliver.messaging`, no reminders or receipts (the store lists it as a configuration
   problem). `deploy.sh messaging-link` fills both sides in, before the apps are released.
4. **`platform.invitation` live**: unchanged; it goes out once messaging is deployed (Platform runbook §7).
5. **Released**: the three templates are copied to `templates/.released/`, so from now on they change only
   additively (§2).
6. **Tests**: rendering of both new templates with their seeded copy; Baldosa (a reminder per end, a
   renewal re-arms it, short periods and cancelled rentals get none, the schedule on the bus); the store
   (a coin order's receipt request). Tests point the apps' `internal_url` at a closed port, never at the
   messaging that runs on the VM.

## 15e. Step 6 as built (2026-12-18)

1. **Data** (migration 0004): `campaigns`, `campaign_recipients`, `messages.campaign_id` and
   `messages.test` (§10).
2. **Templates**: `platform.notice` (service) and `platform.news` (marketing), sent by messaging, with
   `headline`, `message` and an optional `link_url`; their copy is seeded like the others. Campaigns may
   use any template messaging sends that is not transactional.
3. **Admin** (§11): Campaigns in the section; actions `admin.campaign.compose`, `.create`, `.test`,
   `.start`, `.schedule`, `.pause`, `.resume`, `.cancel`, each needing `messaging.admin.campaign.*` (in
   `messaging.admin`) and recorded in `admin_log`. Messages can be filtered by campaign.
4. **Fan-out** (§9): `campaign-start` (`campaign.started`, a schedule coming due) and `campaign-page`
   (`campaign.page`, one page of the audience); campaign dispatches go to `dispatch-send.email.bulk`.
   Planning skips a cancelled campaign's messages; a test is marked `[test]` in the inbox title and the
   subject, and skips consent and caps (never `allow_only` or suppressions).
5. **Identity**: `GET /internal/users` takes `origin`; `[apps.messaging] list_people = true` by default.
6. **Tests**: pages, pacing and the bulk subscription; audiences from a fake identity (a role, imported
   people for invitations); pause and resume (nobody twice); cancel; a schedule and a stale reschedule; a
   test to the admin whatever their preferences; compose's refusals and the permission.

Not done: an audience estimate for roles and everyone (identity has no count), editing a draft (cancel it
and compose again), quiet hours (§16).

## 15f. The device channel as built (2026-12-24)

1. A connector still never touches the database: `Sent` may carry a bus message (`publish`), which
   `dispatch_send` publishes as it marks the dispatch `sent`. The `mosaic` connector is only that.
2. The dispatch's masked address is "mosaic devices" (its hash is of the user id, so nothing suppresses it).
   A sent notification's content stays on the dispatch, unlike an email's, so the admin's message screen
   shows what the device got; erasing the person deletes it with their messages.
3. The admin's template and campaign previews have a **Device** section, or say why devices would get
   nothing. A message's channel row opens the Outbox only when the `dev` connector kept something.
4. The preferences sheet is now titled **Message preferences**; each category has "On your mosaic devices".
5. mosaic is not in `[apps]`: it asks for no messages itself. An app that wants its own device messages adds
   a template of its own (`<app>.<name>`) with a `[device]` table.
6. After the release that brings it, `cms seed` creates the wording of `mosaic.notice`; until then its
   messages wait for copy (§3).
