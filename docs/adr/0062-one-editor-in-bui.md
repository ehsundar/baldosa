# ADR-0062 · One rich-text editor in BUI, with Markdown as the stored format

- **Status:** Accepted
- **Date:** 2026-12-25

## Context

Editing in the CMS was a list of blocks, each opened in a sheet with a plain text area, and nothing saved by itself.
The owner wants editing to be handy, "perfect and customisable", and expects to offer the same editor to customers
later (a blog) and in Tasks (descriptions). Texts are Markdown today: the server turns them into BUI
([ADR-0008](0008-own-sdui-protocol.md)), and messages, print and search read them too. Clients without a new piece must
keep working. Versions checked on npm on 2026-12-25: TipTap 3.35.3 and prosemirror-markdown 1.14.3, both MIT.

## Decision

1. **One editor for every app:** the BUI island `editor`, in `bui/web/src/editor`. No app writes or adds another one.
2. **The server configures it with data:** which tools, which blocks of the app's own, pictures, look, autosave.
   React apps can use the same component directly (`@ehsandar/bui/editor`).
3. **Markdown stays the stored format.** A block of the app's own is a fenced block named after it, with a JSON object of
   its fields. No editor JSON and no HTML is stored.
4. **Editing never changes how a text is shown.** `bui/contracts/editor-markdown.json` holds texts before and after
   editing; the web's codec and the server's converter are both tested against it.
5. **It is built on TipTap 3 (ProseMirror)** and `prosemirror-markdown`, open-source packages only, loaded only on
   screens that have an editor.
6. **Autosave is part of the protocol** (BUI 1.5): the form is submitted while people write, and an `ok` result's `values`
   carry the new version back. A conflict is shown to people and never settled silently.
7. **Pictures in text keep their own shape;** tiles stay square ([ADR-0012](0012-direct-private-uploads-and-async-processing.md)).

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| ProseMirror without TipTap | One layer less | We would write menus, React node views, suggestions and input rules ourselves |
| Lexical | Light, made by Meta | Markdown is an add-on with gaps; blocks of our own need more code |
| A Markdown text area with a preview | Small, exact | What the CMS had, plus a preview; not something to give customers |
| Store the editor's own JSON | Nothing is lost between saves | Ties every text to one library; server, messages, print and iOS would all need it |
| A hosted or paid editor | Ready-made comments and collaboration | A dependency on a service for our own content |

## Consequences

- Easier: a text field in any app becomes rich text with one builder call, and a new block is data on the server.
- Harder: an editor of about 210 kB (gzipped) to keep up to date, in a chunk of its own that readers never load.
- Limits: only what Markdown and BUI can show can be offered. Tables and task lists need a BUI component first.
- Limits: two people cannot write in one text together; the second one is asked which text stays.
- Watch out: iOS has no editor yet. It gets the fallback, a plain text field or the list of blocks.
- Follow-up: use it for descriptions in Tasks, and for customers' texts when an app needs them.
