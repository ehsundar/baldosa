# ADR-0070 · People change their name and delete their account themselves

- **Status:** Accepted (decided while building the owner's design; the owner is told afterwards)
- **Date:** 2026-12-30
- **Builds on:** [ADR-0031](0031-people-before-sign-in.md), [ADR-0034](0034-one-database-schema-per-app.md), [ADR-0037](0037-no-app-users-tables.md)

## Context

The rules page promises that people can leave and that their details go. Only somebody who never signed in could be erased, by an admin.

## Decision

1. **The You page** in Baldosa changes a person's name and deletes their account. Both are identity's (`PATCH` and `DELETE /internal/users/{id}`), for apps with
   `manage_people`. A name a person chose is not overwritten by Google's.
2. There is **one account for the platform**, so deleting it in Baldosa deletes it everywhere. The screen says so, with the person's own numbers (tiles, coins).
3. Identity deletes the person at once, with their sessions, and publishes **`identity.user.erased`**. Each app forgets them in a subscription of its own: Baldosa takes the
   tiles down and deletes the pictures, the CMS their documents and images, Tasks its rows, messaging the messages, mosaic the pairing of their devices, and stats whose tiles it counted.
4. **The coin ledger keeps its rows**, under an id that belongs to nobody: a double-entry ledger with holes is no ledger.
5. Somebody with a role that was given to them (an admin, an editor) cannot delete themselves: the role is taken back first.
6. Backups keep the first dump of each month for a year. The rules page says so.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Ask us, and we do it | No code to delete by mistake | A person waits for a person, for something that is their right |
| Wait 30 days, then delete | A way back | A state every app has to know; the promise is harder to keep |
| Delete only what is Baldosa's | Tasks stays | The person is still in identity: not what "delete my account" says |

## Consequences

- Easier: a new app that keeps something about people subscribes to one topic, and is done.
- Harder: an app that forgets to subscribe keeps what it has. The reviewer's list and [Apps](../../kit/docs/app-template.md) name it.
- There is no way back. The screen asks once and says what goes.
