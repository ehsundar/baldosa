# ADR-0015 · shadcn/ui design language, as an in-repo Lit component library

- **Status:** Superseded by [ADR-0020](0020-shared-bui-react-shadcn-static-web.md)
- **Date:** 2026-12-04

## Context

The first web design system (frosted glass panels, pill controls, a rounded display face, a cobalt
primary) read as inconsistent and hard to use: translucent panels over a busy, colourful wall lowered
contrast, and each surface had its own one-off look. The owner asked for the shadcn/ui system, applied
to the wall's rendering too, and for the UI to be extracted into a component library.

shadcn/ui itself is React + Radix + Tailwind. [ADR-0007](0007-native-clients.md) rules out React on the
web (Lit only, minimal dependencies), and BUI elements render into the light DOM so inputs stay real
form controls ([BUI](../../bui/docs/server-driven-ui.md)).

## Decision

- Adopt shadcn/ui's **design language**: its token names and `neutral` OKLCH values, Tailwind v4's
  spacing, type, radius and shadow scales, and its component recipes (Button, Badge, Card, Input,
  Label, RadioGroup, Tabs list, Switch, Item, Alert, Sonner, Dialog, Sheet/Drawer, Skeleton, Avatar).
- Re-implement them as a **Lit component library in `tiles/clients/web/src/ui/`**: one CSS module per
  component plus `cva`-style class builders (`buttonVariants`, `badgeVariants`). No React, Radix,
  Tailwind or new runtime dependency.
- Primary actions are neutral, as in shadcn; the server theme's accent becomes `--brand`, an accent for
  links, the avatar and progress.
- The wall uses the same zinc greys (wall, empty tiles, lifted empty tile, selection outline).
- Controls follow shadcn's sizes with a mouse and grow to 44 px under `pointer: coarse`.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| shadcn/ui proper (React) in an island | The real components | Violates ADR-0007; two UI runtimes; Radix needs React |
| Tailwind + shadcn class strings in Lit | Closest to shadcn source | Build step and a large utility layer inside shadow roots; long class strings in every template |
| A web-component port (e.g. a third-party "shadcn for Lit") | Less code to write | A new dependency of uncertain upkeep; shadow-DOM inputs break native form participation |
| Keep and polish the glass system | No churn | Does not address the owner's request or the contrast problem |

## Consequences

- One recognisable vocabulary: anyone who knows shadcn can read the tokens and variants.
- Screens, the shell and islands use `ui/` only; a new look is a new variant there.
- Updates from upstream shadcn are manual: we copy values and recipes, not code.
- The server theme's accent no longer colours primary buttons; `THEME_VERSION` and the theme payload are
  unchanged.
- iOS (M5) maps the same token names onto SwiftUI.
