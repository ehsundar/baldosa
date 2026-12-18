# ADR-0031 · People can exist in identity before they first sign in

- **Status:** Accepted (built 2026-12-14; detail in [Identity §14](../../identity/docs/identity.md#14-people-before-they-sign-in-and-events))
- **Date:** 2026-12-14

## Context

Messaging ([ADR-0030](0030-messaging-service.md)) sends only to identity user ids. Some messages go to
people who have never signed in: an invitation, a notice to an imported list, a gift of coins or a tile
pass waiting for a friend. Today a user row is created only by signing in ([Identity §4](../../identity/docs/identity.md#4-browser-sign-in)),
so those people have no id.

The owner's requirement (2026-12-14): identity must be able to create a person **without a sign-in**, so
that every message goes to a user id, and when the person signs in later they find what happened before:
the messages they received, and anything an app recorded against their id.

Sign-in already finds a user by Google subject, else by verified email, else creates one
(`identity/src/repo.rs`, `upsert_user`), so a row created earlier with the same email is joined, not
duplicated.

## Decision

1. **A person may be created by email alone.** `users` gains `origin` (`sign_in`, `invited`, `imported`),
   `created_by_app` and `created_by_user` (who asked), and `first_sign_in_at` (null until the first
   sign-in). Such a row has `email_verified = false`, `status = 'active'`, no `identities` and no sessions,
   and gets the `default_roles` like everyone (harmless without a session).
2. **Who may create people.** Identity's internal API gains `POST /internal/users` `{email, name?, origin,
   on_behalf_of?}` (find or create, case-insensitive, idempotent by email; answers `{id, created,
   signed_in}`), allowed only to apps with `create_people = true` in `[apps.<id>]`, and capped per app per
   day (`limits.people_created_per_app_per_day`). The admin site's People gets **Add someone** (an email and
   an optional name; permission `platform.admin.person.invite`). The email input lives only there and in the
   app screens whose feature is "invite someone"; messaging never takes one.
3. **The first sign-in claims the row.** A sign-in with a verified email equal to a never-signed-in row
   attaches the identity to it, sets `email_verified`, `first_sign_in_at` and `origin` stays as it was (for
   reporting). Nothing else changes: the id the apps and messaging used all along is the person's id.
4. **Identity gets the bus** ([ADR-0027](0027-postgres-bus.md)) in its own database, publishing
   `user.created` (with `origin`), `user.first_sign_in`, `user.suspended` / `user.restored` and
   `user.erased`, delivered to subscribing apps (messaging first) like the CMS's events, signed and retried.
   Identity sends no messages itself: messaging turns `user.created` with origin `invited` into the
   invitation, so creating a person and inviting them is one reliable chain even if messaging is down.
5. **Erasure.** A person who never signed in can be erased (on request, by an admin, or automatically after
   `people.never_signed_in_erase_days` with no sign-in): the row is deleted and `user.erased` tells every
   subscriber to forget the id. Erasure of people who did sign in stays an open question (apps such as the
   wallet keep permanent records).
6. **Listing for audiences.** `GET /internal/users?role=&signed_in=&after=&limit=` pages through ids (no
   emails) for messaging's campaigns, capped by `limits.internal_users_page`.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Messaging keeps "contacts" (email → contact id) for people not yet in identity | No identity change | Two kinds of recipient; history must be merged on sign-in; addresses held outside identity, the thing the owner wants to avoid |
| Apps keep pending invitations by email and create the person on sign-in | Each app decides | Every app stores emails; a person invited by two apps exists three ways; nothing to show them across apps |
| Create the person with a sign-in link ("magic link") instead of Google | Proves the address at once | A new sign-in method and its security model; can still come later and join the same row |
| Mark pre-created people as a separate status (`invited`) | Visible in queries | Every app and the gateway would need to learn a new status; `first_sign_in_at` says the same without touching `status` |

## Consequences

- Every message and every app record can point at a person from the first contact; the inbox shows a
  newcomer their history at once.
- **A mistyped or hostile email** creates a row for someone else, who then receives the invitation and,
  if they sign in, sees what was sent to that id. Invitations are capped per person and per inviter, and
  templates that may reach never-signed-in people are marked as such (ADR-0030); apps must not record
  private data against a person before they sign in.
- Identity stores email addresses of people who never agreed to anything: a lawful basis (the inviter's
  request, or an imported list's consent) is recorded in `origin`, and erasure (5) is built with the feature.
- Identity becomes a bus user and an event publisher; its deploy gains the bus's migrations and an internal
  delivery per subscriber.
- Admin counts and Finexito's "people" counts should distinguish people who signed in from people who
  were only created.
