# BUI renderer

One Lit element per BUI component (`elements/`), driven by the generated types in `../gen/bui.ts` and
verified against `bui/contracts/bui-fixtures/` (`conformance.test.ts`). `screen.ts` renders a screen
document; `actions.ts` runs actions and applies `ActionResult`s; `validate.ts` mirrors the server's
declarative form rules. See [Server-driven UI](../../../../../docs/12-server-driven-ui.md).
