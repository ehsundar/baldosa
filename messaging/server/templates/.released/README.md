# Released message templates

A copy of each message template as it was when it first went live (messaging/docs/messaging.md §2). The test
`templates::tests::released_templates_change_additively` compares every file here with the template of the
same id in `..`, and fails on a change that could break an app or a stored message: a removed or retyped
parameter, a new required one, a tighter rule, a removed channel or sender, another category. Such a change
is a new template id.

When a template first reaches production, copy its file here (`cp ../<id>.toml .`); after an additive
change has shipped, copy it again. Step 5 (2026-12-17) released the first three: `platform.invitation`,
`baldosa.rental-expiring` and `store.receipt`.

ADR-0034 (2026-12-18) made Baldosa's sender its app on the one bus, `tiles` (its requests arrive as
`tiles.messaging.request`), so `baldosa.rental-expiring`'s copy here was updated with `senders = ["tiles"]`:
a rename of the asking app, not a change an app or a stored message could notice.
