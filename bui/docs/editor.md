# The editor

**Summary.** BUI has one rich-text editor for every app ([ADR-0062](../../docs/adr/0062-one-editor-in-bui.md)): the island
`editor`. The server says what people may write; the text is stored as Markdown. The CMS edits whole pages with it
([CMS §4](../../cms/docs/cms.md)), and every `markdown` field of a CMS template gets it too.

## 1. Using it from a server

```rust
form("task", ui![
    hidden("id", id),
    editor("description", "Description")
        .value(markdown)
        .placeholder("Add details…")
        .max_len(20_000)
        .tools([EditorTool::Bold, EditorTool::Link, EditorTool::BulletList]),
])
```

It is an input like any other: it writes Markdown under its `name`. Clients without the island get a `text_area` with the
same value, or what `.fallback(…)` gives.

| Prop | What it does |
|---|---|
| `name`, `label`, `value`, `placeholder`, `help`, `required`, `max_len`, `lines` | As for `text_area` |
| `tools` | The formatting offered, in the toolbar's order: `heading`, `bold`, `italic`, `strike`, `code`, `link`, `bullet_list`, `ordered_list`, `quote`, `code_block`, `image`, `divider`. None: all of them. Formatting the text already has is kept, offered or not |
| `blocks` | Blocks of the app's own (§2) |
| `images` | Uploads: `endpoint` (the app's media API, `/v1/media`), `max_bytes`, `accepted_types`. Without it a picture is given by its address |
| `look` | `field` (a framed input) or `page` (no frame, the toolbar stays in view, words are counted) |
| `autosave` | `action_id`, `delay_ms` (§3) |

`tools` shapes the editor, not what may be stored: the server checks what it receives, as with every form.

## 2. Blocks of the app's own

A block is a kind of thing people can insert, move and edit in a small form, such as the CMS's tags:

```rust
.block(editor_block("tags", "Tags").icon(Icon::Tag)
    .field(editor_field("label", "Label", EditorFieldKind::Text))
    .field(editor_field("items", "Items", EditorFieldKind::List).required().max_items(40)))
```

Field kinds are `text`, `long_text`, `markdown`, `list` (an array of strings) and `component` (a BUI component as JSON, drawn
in the text). In the stored text a block is a fence named after it:

````text
```tags
{"items":["Rust","SQL"],"label":"Skills"}
```
````

Blocks live at the top level only, never inside a list or a quote. `bui_server::markdown::split_blocks` takes them out of a
text and `fence` writes one.

## 3. Autosave

With `autosave` the client submits the whole form to `action_id` once people pause, one save at a time. The action answers
`ok` with `values`, usually the new `version`:

```rust
ActionResult::ok().value("version", version)
```

- Before a `navigate`, `call` or `submit` on the screen runs, the last changes are saved. If that fails, a submit stops, and
  leaving the screen asks first.
- Without a connection it tries again by itself, and closing the tab asks first.
- A refused text (`invalid`) stops saving until it changes. The message is shown under the editor.
- For a version conflict, answer `error` with `invalidate`, so that the screen is fetched again. If only something else changed,
  saving goes on. If the text changed too, people choose between theirs and their own.

## 4. Using it from React

```tsx
import { COMPACT_TOOLS, RichTextEditor } from '@ehsandar/bui/editor';

<RichTextEditor label="Comment" value={text} onChange={setText} tools={COMPACT_TOOLS} />;
```

Beyond the island's props it takes `renderBlock(type, data)` to draw blocks in an app's own way, and
`pictures.upload(file)` for another upload. Import it lazily, because it is large.

**Look.** Colours come from the design tokens ([Design system](design-system.md)). The text is styled under `.bui-editor-text` in
`styles.css`, the same as a page is shown.

## 5. For people writing

Type `/` for everything that can be added. Markdown works while typing (`# `, `- `, `> `, `**bold**`) and when pasted. Pictures can be
pasted or dropped. ⌘K adds a link, ⌥⇧↑ and ⌥⇧↓ move a block, ⌘⇧D copies it, and **More → Edit as Markdown** shows the text itself.

## 6. Tests

`bui/contracts/editor-markdown.json` holds texts as written and as saved: `markdown.test.ts` checks that the editor saves them so,
and `bui_server::markdown` that both show the same. Add a case there for every bug in the conversion.
