/** The editor's extensions for a set of tools and blocks: what a document can hold and how it is typed. */
import { Extension, Node, mergeAttributes, type Extensions } from '@tiptap/core';
import { Code } from '@tiptap/extension-code';
import Image from '@tiptap/extension-image';
import { ListItem } from '@tiptap/extension-list';
import { Placeholder, Selection } from '@tiptap/extensions';
import { ReactNodeViewRenderer } from '@tiptap/react';
import StarterKit from '@tiptap/starter-kit';
import { BLOCK_NODE } from './markdown';
import { BlockCard, Picture } from './node-views';
import type { EditorTool } from './types';

/** Whether an address may be a link: a route of the app, `https`, mail or phone; like the server's rule. */
export function isLinkAddress(url: string): boolean {
  return /^(\/(?!\/)|https:\/\/[^\s/]|mailto:[^\s@]+@|tel:\+?\d)/i.test(url) && !/\s/.test(url);
}

/** What people type or paste as an address, made whole: `example.com` → `https://example.com`. */
export function completeAddress(typed: string): string {
  const url = typed.trim();
  if (isLinkAddress(url)) return url;
  if (/^http:\/\//i.test(url)) return url.replace(/^http:/i, 'https:');
  if (/^[^\s@/:]+@[^\s@/:]+\.[^\s@/:]+$/.test(url)) return `mailto:${url}`;
  if (/^[\w-]+(\.[\w-]+)+([/?#]\S*)?$/.test(url)) return `https://${url}`;
  return url;
}

const Block = Node.create({
  name: BLOCK_NODE,
  // Not in group `block`: blocks of the app's own live at the top level only, never in a list or quote.
  group: 'appBlock',
  atom: true,
  draggable: true,
  selectable: true,
  addAttributes() {
    return {
      type: { default: '', rendered: false, parseHTML: (el) => el.getAttribute('data-type') },
      data: {
        default: {},
        parseHTML: (el) => {
          try {
            return JSON.parse(el.getAttribute('data-block') ?? '{}') as unknown;
          } catch {
            return {};
          }
        },
        renderHTML: (attrs) => ({ 'data-block': JSON.stringify(attrs.data) }),
      },
    };
  },
  parseHTML: () => [{ tag: 'div[data-bui-block]' }],
  renderHTML: ({ HTMLAttributes, node }) => [
    'div',
    mergeAttributes(HTMLAttributes, {
      'data-bui-block': '',
      'data-type': node.attrs.type as string,
    }),
  ],
  addNodeView: () => ReactNodeViewRenderer(BlockCard),
});

const BlockPicture = Image.extend({
  addAttributes() {
    return {
      ...this.parent?.(),
      // An upload on its way (its local id); never written to the text.
      pending: { default: null, rendered: false },
    };
  },
  addNodeView: () => ReactNodeViewRenderer(Picture),
}).configure({ inline: false });

/** Moves the top-level block at the cursor, or takes a copy of it. */
const Arrange = Extension.create({
  name: 'arrange',
  addKeyboardShortcuts() {
    return {
      'Alt-Shift-ArrowUp': () => this.editor.commands.moveBlock(-1),
      'Alt-Shift-ArrowDown': () => this.editor.commands.moveBlock(1),
      'Mod-Shift-d': () => this.editor.commands.duplicateBlock(),
    };
  },
  addCommands() {
    return {
      moveBlock:
        (by) =>
        ({ state, tr, dispatch }) => {
          const { $from } = state.selection;
          const index = $from.index(0);
          const other = index + by;
          if (index >= state.doc.childCount || other < 0 || other >= state.doc.childCount)
            return false;
          if (dispatch) {
            const node = state.doc.child(index);
            const from = $from.posAtIndex(index, 0);
            const to =
              by < 0
                ? from - state.doc.child(other).nodeSize
                : from + state.doc.child(other).nodeSize;
            const selection = state.selection.toJSON() as Record<string, unknown>;
            tr.delete(from, from + node.nodeSize).insert(to, node);
            // The cursor goes with it.
            const shift = to - from;
            const moved = Object.fromEntries(
              Object.entries(selection).map(([k, v]) => [k, typeof v === 'number' ? v + shift : v]),
            );
            try {
              tr.setSelection(
                (state.selection.constructor as unknown as SelectionClass).fromJSON(tr.doc, moved),
              );
            } catch {
              // A selection over several blocks cannot follow one of them.
            }
            dispatch(tr.scrollIntoView());
          }
          return true;
        },
      duplicateBlock:
        () =>
        ({ state, tr, dispatch }) => {
          const { $from } = state.selection;
          const index = $from.index(0);
          if (index >= state.doc.childCount) return false;
          const node = state.doc.child(index);
          dispatch?.(tr.insert($from.posAtIndex(index, 0) + node.nodeSize, node).scrollIntoView());
          return true;
        },
      deleteBlock:
        () =>
        ({ state, tr, dispatch }) => {
          const { $from } = state.selection;
          const index = $from.index(0);
          if (index >= state.doc.childCount) return false;
          const from = $from.posAtIndex(index, 0);
          dispatch?.(tr.delete(from, from + state.doc.child(index).nodeSize).scrollIntoView());
          return true;
        },
    };
  },
});

interface SelectionClass {
  fromJSON(
    doc: import('@tiptap/pm/model').Node,
    json: Record<string, unknown>,
  ): import('@tiptap/pm/state').Selection;
}

declare module '@tiptap/core' {
  interface Commands<ReturnType> {
    arrange: {
      moveBlock: (by: -1 | 1) => ReturnType;
      duplicateBlock: () => ReturnType;
      deleteBlock: () => ReturnType;
    };
  }
}

export interface SchemaOptions {
  /** The tools people get, with those the text already uses. */
  readonly tools: ReadonlySet<EditorTool>;
  readonly hasBlocks: boolean;
  readonly placeholder?: string | undefined;
}

export function extensions({ tools, hasBlocks, placeholder }: SchemaOptions): Extensions {
  const on = (t: EditorTool) => (tools.has(t) ? {} : (false as const));
  const lists = tools.has('bullet_list') || tools.has('ordered_list');
  const out: Extensions = [
    StarterKit.configure({
      document: false,
      underline: false,
      code: false,
      listItem: false,
      heading: tools.has('heading') ? { levels: [1, 2, 3, 4, 5, 6] } : false,
      bold: on('bold'),
      italic: on('italic'),
      strike: on('strike'),
      bulletList: on('bullet_list'),
      orderedList: on('ordered_list'),
      listKeymap: lists ? {} : false,
      blockquote: on('quote'),
      codeBlock: tools.has('code_block') || hasBlocks ? {} : false,
      horizontalRule: on('divider'),
      link: tools.has('link')
        ? {
            openOnClick: false,
            autolink: true,
            defaultProtocol: 'https',
            isAllowedUri: (url) => isLinkAddress(url),
            shouldAutoLink: (url) => isLinkAddress(completeAddress(url)),
          }
        : false,
      dropcursor: { color: 'var(--ring)', width: 2 },
    }),
    Node.create({
      name: 'doc',
      topNode: true,
      content: hasBlocks ? '(block | appBlock)+' : 'block+',
    }),
    // The selected words stay marked while a form (a link's) has the cursor.
    Selection.configure({ className: 'bui-editor-selection' }),
    Arrange,
  ];
  // Code in a line may be bold or a link too, and sits innermost (as in Markdown).
  if (tools.has('code')) out.push(Code.extend({ excludes: '', priority: 10 }));
  // A list item may start with something other than text (a picture, a heading), as in Markdown.
  if (lists) out.push(ListItem.extend({ content: 'block+' }));
  if (tools.has('image')) out.push(BlockPicture);
  if (hasBlocks) out.push(Block);
  if (placeholder) out.push(Placeholder.configure({ placeholder }));
  return out;
}
