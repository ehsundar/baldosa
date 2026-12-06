+++
kind = "post"
title = "Content everywhere"
summary = "One content service whose pages show up inside every app, drawn by the app itself."
+++
Pages like Baldosa's *What a listing gets you* are not written in Baldosa's code any more. They live in the content service, and Baldosa shows them as if they were its own.

## Two ways in

**A whole page.** Every app reserves `/pages/`. The gateway sends those screen requests to the content service, which answers with an ordinary BUI screen whose route is the app's. Baldosa's server does not even know it happened.

**A piece of a page.** BUI 1.2 adds one component, `embed`: “fetch this route and draw its body here”. The listing editor embeds `/pages/blocks/listing-tips`, and the tips appear inside the form, in Baldosa's own look.

```bui
{
  "type": "card",
  "children": [
    { "type": "text", "text": "This card is a BUI block", "style": "headline", "tone": "default" },
    { "type": "text", "text": "Prose is Markdown, converted on the server. Anything richer is one BUI component, checked before it is saved.", "style": "body", "tone": "secondary" }
  ]
}
```

## Why not a headless CMS?

Because it would bring its own users, its own sign-in, its own format and its own process. Here a page is a list of blocks in PostgreSQL, published as an immutable revision, and every app draws it natively.
