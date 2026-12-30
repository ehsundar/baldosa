# ADR-0069 · People can sign in with a link by email

- **Status:** Accepted (decided while building the owner's design; the owner is told afterwards)
- **Date:** 2026-12-30
- **Builds on:** [ADR-0016](0016-platform-identity-service-and-gateway.md), [ADR-0042](0042-web-tokens-in-local-storage.md), [ADR-0067](0067-write-to-us-and-messages-to-an-address.md)

## Context

Google was the only way in. Who has no Google account, or does not want to use it here, could not have a tile. We keep no passwords and set no cookies.

## Decision

1. **A method beside Google**, for every app but the admin site: type an address, get an email with a link and a six-digit code. No password.
2. The link works **only in the browser that asked for it**: that is where the PKCE verifier and the state are. Opened elsewhere it says so and uses nothing up, and the code can be
   typed where one started. Opening the link by itself signs nobody in, because mail programs open links too: a script in the right browser goes on.
3. Link and code live 15 minutes, work once, and only their SHA-256 is stored in identity. A code may be tried five times.
4. Limits: another email to the same address after 30 seconds, 10 a day to an address, 30 a day from one place (an IPv6 network is one).
5. The address is proved by the link, so it joins the account with the same address, whether that came from Google or an invitation. A new person is named by the first part of the
   address until they change it.
6. Identity asks messaging to send it (`identity.sign-in-link`, to an address), on the bus like any app.
7. The **admin site stays with Google**: whoever reads an admin's email should not be an admin. The web has one session for every app, so the session itself remembers: one that
   began with an email is an **everyday session**, which carries only the roles everybody has (`default_roles`), whatever else was granted. An admin signs in with Google for the
   rest. Sessions that an app opens on a device are everyday ones too.
8. **No admin can read a code.** The browser that asked may be a stranger's who typed somebody else's address, so a code seen in the admin site would sign them in. The bus message is
   private (`bus::Message::private`), and messaging shows no parameters of a message to an address and deletes them, with the address, once it is sent.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Passwords | Known to everybody | Something to leak, to reset and to forget |
| Passkeys | Strong, nothing to type | A second device or a lost phone needs another way in anyway; later, beside this |
| A link that signs in wherever it is opened | Works when the email is read on another device | Somebody could be signed in to a stranger's account by a link, and forwarding an email would give the account away |
| Sign in with Apple | One tap on an iPhone | A paid developer account, and again only for those who have one |

## Consequences

- Easier: anybody with an email address can put up a picture.
- Harder: signing in depends on email arriving; Google does not.
- Tasks and the other apps now show a page with two ways in, where they went to Google at once.
- Who runs the database can still read a code that waits on the bus. It is worth nothing after 15 minutes, and that person could do anything anyway.
