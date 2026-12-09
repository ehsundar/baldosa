+++
kind = "post"
title = "Drawn natively"
summary = "Why the server sends screens as data, never as HTML or code."
+++
A BUI document says *what* is on a screen — a section, a row, a button that navigates — and never *how* it looks. The web draws it with shadcn/ui; iOS will draw it with SwiftUI.

- No scripts, no expressions, no templates.
- Links are allow-listed: a route in the app, an `https` address, or mail.
- Newer components carry a **fallback**, so an older app shows something sensible instead of breaking.

---

*This post, like every page here, was written as Markdown and turned into BUI on the server.*
