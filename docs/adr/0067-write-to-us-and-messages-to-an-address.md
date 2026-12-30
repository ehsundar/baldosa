# ADR-0067 · "Write to us" is messaging's, and a message may go to an address

- **Status:** Accepted (decided while building the owner's design; the owner is told afterwards)
- **Date:** 2026-12-30
- **Builds on:** [ADR-0030](0030-messaging-service.md), [ADR-0034](0034-one-database-schema-per-app.md), [ADR-0066](0066-coins-inside-an-app-and-asking-for-them.md)

## Context

No address of ours receives email, and somebody with a question had no way to ask it. Visitors have questions too, and messaging only knew people:
it took user ids and kept no address.

## Decision

1. **One form for every app**, `/contact`, answered by messaging inside the app (`contact_screens` in the gateway), signed in or not. A visitor leaves an address.
2. What people write is a row in messaging (`contact_messages`), kept for a year. Whoever has the role `[contact] alert_role` gets a message that says **that** somebody
   wrote, not what. They answer once, in the admin, and the answer goes out by email.
3. **`MessageRequest.to_address`**: a request may name one address instead of people. Only a template that says so (`to_address = true`), and only transactional email.
   There is no inbox item and no preference; suppressions hold. The address is forgotten when the message is sent, skipped or has failed.
4. A person gets a copy of what they wrote. A visitor does not, because anybody can type somebody else's address.
5. Limits: 10 a day for a person, 5 a day from one place for visitors. The place is `CF-Connecting-IP`, which only production trusts.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| A mailbox (`help@`) | Nothing to build | Receiving mail, spam and a second place for personal data; answers outside the platform |
| A help desk service | Ready made | Another company gets what people write; an account and a bill |
| Create a person for each visitor's address | Messaging stays as it is | Accounts nobody asked for, and a way to fill identity |

## Consequences

- Easier: any app gets "Write to us" with one line in the gateway; sign-in links ([ADR-0069](0069-sign-in-by-email.md)) use the same way out.
- Harder: there is no thread. Who wants to say more writes again.
- What a person wrote goes with their account; a visitor's after a year.
