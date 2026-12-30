# ADR-0066 · Coins are shown inside Baldosa by the store, and people can ask for some

- **Status:** Accepted (asking for coins is the owner's wish; how it is built is this ADR's, and the owner is told afterwards)
- **Date:** 2026-12-30
- **Builds on:** [ADR-0021](0021-cms-content-service-mounts-and-embeds.md), [ADR-0030](0030-messaging-service.md), [ADR-0037](0037-no-app-users-tables.md), [ADR-0044](0044-http-to-ask-bus-to-tell.md)

## Context

Coins belong to the store's wallet, but people meet them in Baldosa: the balance, a code, "where did they go". The way there led out of the wall to the
store's own site. Coins are not for sale, so somebody without a code had no way to more. The owner reads and answers such wishes in person.

## Decision

1. The **store answers the coins screens inside Baldosa**: the gateway sends `/tiles/api/v1/ui/screens/coins…` and the actions `coins.*` to the store's
   `/v1/mounts/tiles/…`, like the CMS's pages, messaging's inbox and stats' numbers. Permissions are the app's (`tiles.coins.redeem`, `tiles.coins.ask`).
2. **Asking for coins** is a row in the store (`coin_requests`): who, in which app, what for (up to 500 characters). One is open per person, and a few a
   month. The admin gives 15, 30 or 60 coins or none, with a line; the coins are an ordinary `grant` in the ledger, in the same transaction.
3. Whoever answers hears of it by a **message to a role**: `MessageRequest.to_role`. Messaging asks identity who has the role when it takes the request.
   The message says who asked and links to the request; what they wrote is only in the store.
   The store configures the role (`coins.alert_role`), and knows no addresses.
4. The answer is a message too, `store.coins-given` or `store.coins-declined`.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Baldosa draws the coins screens from the store's internal API | No gateway rule | The same screens again in the next app, and a second place that words the ledger |
| A link to the store's site, as before | Nothing to build | People leave the wall in the middle of putting up a picture |
| An email to a configured address | One line of configuration | An address in the configuration, no inbox, and messaging would need recipients without an account |
| The store asks identity who the admins are | Messaging stays as it is | Another service secret on the server, and every app that alerts somebody would do it again |

## Consequences

- Easier: another app shows coins with one line in the gateway, and any app can tell "whoever does this" something.
- Harder: the routes in these screens (`/new`, `/me/tiles`) are Baldosa's; a second app needs them as configuration.
- What people write is personal: it is deleted when their account is erased. The coins stay in the ledger.
