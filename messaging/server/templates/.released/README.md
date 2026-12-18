# Released message templates

A copy of each message template as it was when it first went live (messaging/docs/messaging.md §2). The test
`templates::tests::released_templates_change_additively` compares every file here with the template of the
same id in `..`, and fails on a change that could break an app or a stored message: a removed or retyped
parameter, a new required one, a tighter rule, a removed channel or sender, another category. Such a change
is a new template id.

When a template first reaches production, copy its file here (`cp ../<id>.toml .`); after an additive
change has shipped, copy it again. Step 5 (2026-12-17) released the first three: `platform.invitation`,
`baldosa.rental-expiring` and `store.receipt`.
