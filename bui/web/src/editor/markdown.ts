/**
 * Markdown ⇄ the editor's document. Markdown is what is stored, so a text must come back meaning the
 * same: `bui/contracts/editor-markdown.json` holds cases that this codec and the server's converter
 * (`bui_server::markdown`) are both tested against.
 *
 * A block of the app's own is a fence named after it with a JSON object inside:
 *
 *     ```tags
 *     {"items":["Rust","SQL"],"label":"Skills"}
 *     ```
 */
import MarkdownIt from 'markdown-it';
import type { Node as PmNode, Schema } from '@tiptap/pm/model';
import {
  MarkdownParser,
  MarkdownSerializer,
  defaultMarkdownSerializer,
  type MarkdownSerializerState,
  type ParseSpec,
} from 'prosemirror-markdown';
import { isObject } from '../protocol/types';
import type { BlockData, EditorTool } from './types';

type Token = ReturnType<MarkdownIt['parse']>[number];
type TokenClass = new (type: string, tag: string, nesting: -1 | 0 | 1) => Token;

/** The node of a block of the app's own, and its token. */
export const BLOCK_NODE = 'buiBlock';
const BLOCK_TOKEN = 'bui_block';

/** Our Markdown: CommonMark with `~~strikethrough~~`, addresses kept exactly as written. */
function markdownIt(): MarkdownIt {
  const md = new MarkdownIt('commonmark', { html: false }).enable('strikethrough');
  // Addresses are data here ({{join_url}} in a message's wording); the server decides what may be opened.
  md.normalizeLink = (url) => url;
  md.normalizeLinkText = (url) => url;
  md.validateLink = () => true;
  return md;
}

const TOKEN_TOOL: Readonly<Record<string, EditorTool>> = {
  heading_open: 'heading',
  strong_open: 'bold',
  em_open: 'italic',
  s_open: 'strike',
  code_inline: 'code',
  link_open: 'link',
  bullet_list_open: 'bullet_list',
  ordered_list_open: 'ordered_list',
  blockquote_open: 'quote',
  fence: 'code_block',
  code_block: 'code_block',
  image: 'image',
  hr: 'divider',
};

/** The tools a text already uses: they stay in its editor even when they are not offered. */
export function toolsIn(markdown: string): Set<EditorTool> {
  const used = new Set<EditorTool>();
  const walk = (tokens: readonly Token[]) => {
    for (const t of tokens) {
      const tool = TOKEN_TOOL[t.type];
      if (tool) used.add(tool);
      if (t.children) walk(t.children);
    }
  };
  walk(markdownIt().parse(markdown, {}));
  return used;
}

/** Block data in one canonical form: keys in order, empty values left out. */
export function canonicalData(data: unknown): BlockData {
  const clean = (v: unknown): unknown => {
    if (Array.isArray(v)) return v.map(clean);
    if (!isObject(v)) return v;
    return Object.fromEntries(
      Object.keys(v)
        .sort()
        .map((k) => [k, clean(v[k])]),
    );
  };
  const all = clean(isObject(data) ? data : {}) as Record<string, unknown>;
  return Object.fromEntries(
    Object.entries(all).filter(
      ([, v]) => v !== undefined && v !== null && v !== '' && !(Array.isArray(v) && v.length === 0),
    ),
  );
}

function parseData(body: string): BlockData | null {
  try {
    const v: unknown = JSON.parse(body);
    return isObject(v) ? canonicalData(v) : null;
  } catch {
    return null;
  }
}

/** Turns fences named after a block into its token. One that does not hold an object stays code. */
function liftBlocks(tokens: Token[], types: ReadonlySet<string>, T: TokenClass): Token[] {
  return tokens.map((t) => {
    const name = t.info.trim();
    if (t.type !== 'fence' || t.level !== 0 || !types.has(name)) return t;
    const data = parseData(t.content);
    if (!data) return t;
    const block = new T(BLOCK_TOKEN, '', 0);
    block.meta = { type: name, data };
    return block;
  });
}

/** Pictures are blocks of their own, as readers see them: a paragraph is cut around each one. */
function liftImages(tokens: Token[], T: TokenClass): Token[] {
  const out: Token[] = [];
  for (let i = 0; i < tokens.length; i++) {
    const open = tokens[i];
    const inline = tokens[i + 1];
    const close = tokens[i + 2];
    if (
      !open ||
      inline?.type !== 'inline' ||
      !close ||
      !inline.children?.some((c) => c.type === 'image')
    ) {
      if (open) out.push(open);
      continue;
    }
    let marks: Token[] = [];
    let part: Token[] = [];
    const flush = () => {
      if (part.some((t) => t.type === 'code_inline' || t.content.trim() !== '')) {
        const text = new T('inline', '', 0);
        const closers = marks.map((m) => new T(m.type.replace('_open', '_close'), m.tag, -1));
        text.children = trimBreaks([...part, ...closers.reverse()]);
        text.content = 'x';
        out.push(open, text, close);
      }
      part = [...marks];
    };
    for (const c of inline.children) {
      if (c.type === 'image') {
        flush();
        out.push(c);
        continue;
      }
      if (c.nesting === 1) marks = [...marks, c];
      else if (c.nesting === -1) marks = marks.slice(0, -1);
      part.push(c);
    }
    flush();
    i += 2;
  }
  return out;
}

/** What a picture's description says, without its formatting. */
function plainText(tokens: readonly Token[]): string {
  return tokens
    .map((t) =>
      t.type === 'softbreak' || t.type === 'hardbreak'
        ? ' '
        : t.children
          ? plainText(t.children)
          : t.content,
    )
    .join('');
}

/** Without the spaces and line breaks that separated a picture from the text around it. */
function trimBreaks(tokens: Token[]): Token[] {
  const isBreak = (t: Token) => t.type === 'softbreak' || t.type === 'hardbreak';
  const text = (t: Token) => t.nesting === 0 && !isBreak(t);
  const first = tokens.findIndex(text);
  const last = tokens.findLastIndex(text);
  const trimmed = (t: Token, content: string): Token =>
    t.type === 'text' ? Object.assign(Object.create(t) as Token, { content }) : t;
  return tokens
    .map((t, i) => {
      if (i === first) t = trimmed(t, t.content.trimStart());
      if (i === last) t = trimmed(t, t.content.trimEnd());
      return t;
    })
    .filter((t, i) => !(isBreak(t) && (i < first || i > last)));
}

/** Reads Markdown into documents of `schema`, whose nodes say what is allowed. */
export function markdownParser(schema: Schema, blockTypes: readonly string[]): MarkdownParser {
  const md = markdownIt();
  const has = (name: string) => name in schema.nodes || name in schema.marks;
  const off: string[] = [];
  if (!has('heading')) off.push('heading', 'lheading');
  if (!has('bold') && !has('italic')) off.push('emphasis');
  if (!has('strike')) off.push('strikethrough');
  if (!has('code')) off.push('backticks');
  if (!has('link')) off.push('link', 'autolink', 'reference');
  if (!has('bulletList') && !has('orderedList')) off.push('list');
  if (!has('blockquote')) off.push('blockquote');
  if (!has('codeBlock')) off.push('fence', 'code');
  if (!has('image')) off.push('image');
  if (!has('horizontalRule')) off.push('hr');
  md.disable(off, true);

  const types = new Set(blockTypes);
  md.core.ruler.push('bui_editor', (state) => {
    const T = state.Token as unknown as TokenClass;
    let tokens: Token[] = state.tokens;
    if (has(BLOCK_NODE)) tokens = liftBlocks(tokens, types, T);
    if (has('image')) tokens = liftImages(tokens, T);
    state.tokens = tokens;
  });

  const mark = (name: string): ParseSpec => (has(name) ? { mark: name } : { ignore: true });
  const list = (name: string, other: string) => (has(name) ? name : other);
  const specs: Record<string, ParseSpec> = {
    paragraph: { block: 'paragraph' },
    hardbreak: { node: 'hardBreak' },
    em: mark('italic'),
    strong: mark('bold'),
    s: mark('strike'),
    code_inline: has('code') ? { mark: 'code', noCloseToken: true } : { ignore: true },
    link: has('link')
      ? {
          mark: 'link',
          getAttrs: (t) => ({ href: t.attrGet('href'), title: t.attrGet('title') }),
        }
      : { ignore: true },
  };
  if (has('heading'))
    specs.heading = { block: 'heading', getAttrs: (t) => ({ level: Number(t.tag.slice(1)) }) };
  if (has('blockquote')) specs.blockquote = { block: 'blockquote' };
  if (has('listItem')) {
    specs.list_item = { block: 'listItem' };
    specs.bullet_list = { block: list('bulletList', 'orderedList') };
    specs.ordered_list = has('orderedList')
      ? { block: 'orderedList', getAttrs: (t) => ({ start: Number(t.attrGet('start') ?? 1) }) }
      : { block: 'bulletList' };
  }
  if (has('codeBlock')) {
    specs.code_block = { block: 'codeBlock', noCloseToken: true };
    specs.fence = {
      block: 'codeBlock',
      noCloseToken: true,
      getAttrs: (t) => ({ language: t.info.trim() || null }),
    };
  }
  if (has('image'))
    specs.image = {
      node: 'image',
      getAttrs: (t) => ({
        src: t.attrGet('src'),
        title: t.attrGet('title'),
        alt: plainText(t.children ?? []) || null,
      }),
    };
  if (has('horizontalRule')) specs.hr = { node: 'horizontalRule' };
  if (has(BLOCK_NODE))
    specs[BLOCK_TOKEN] = { node: BLOCK_NODE, getAttrs: (t) => t.meta as Record<string, unknown> };
  return new MarkdownParser(schema, md, specs);
}

const marks = defaultMarkdownSerializer.marks;
const nodes = defaultMarkdownSerializer.nodes;

/** The place of `parent.child(index)` in a run of lists of one kind, which Markdown would join. */
function runOf(parent: PmNode, index: number): number {
  let n = 0;
  while (index - n > 0 && parent.child(index - n - 1).type === parent.child(index).type) n++;
  return n;
}

function longestTicks(s: string): number {
  return Math.max(0, ...(s.match(/`+/g) ?? []).map((r) => r.length));
}

function fence(state: MarkdownSerializerState, node: PmNode, info: string, body: string) {
  const ticks = '`'.repeat(Math.max(2, longestTicks(body)) + 1);
  state.write(`${ticks}${info}\n`);
  if (body !== '') {
    state.text(body, false);
    state.ensureNewLine();
  }
  state.write(ticks);
  state.closeBlock(node);
}

/** An address inside `(…)`: with spaces or unbalanced brackets it needs `<…>`. */
function target(url: string): string {
  return /[\s()<>]/.test(url) ? `<${url.replace(/[<>]/g, '\\$&').replace(/\n/g, '')}>` : url;
}

function titled(title: unknown): string {
  return typeof title === 'string' && title !== '' ? ` "${title.replace(/["\\]/g, '\\$&')}"` : '';
}

const serializer = new MarkdownSerializer(
  {
    paragraph(state, node, parent, index) {
      // An empty line is not in Markdown; an empty list item still needs its marker.
      if (node.content.size > 0) nodes.paragraph?.(state, node, parent, index);
    },
    heading(state, node) {
      if (node.content.size === 0) return;
      state.write(`${'#'.repeat(node.attrs.level as number)} `);
      state.renderInline(node, false);
      state.closeBlock(node);
    },
    blockquote(state, node) {
      state.wrapBlock('> ', null, node, () => {
        state.renderContent(node);
      });
    },
    bulletList(state, node, parent, index) {
      const bullet = runOf(parent, index) % 2 === 0 ? '- ' : '* ';
      state.renderList(node, '  ', () => bullet);
    },
    orderedList(state, node, parent, index) {
      const start = (node.attrs.start as number | null) ?? 1;
      const width = String(start + node.childCount - 1).length;
      const end = runOf(parent, index) % 2 === 0 ? '. ' : ') ';
      state.renderList(node, ' '.repeat(width + 2), (i) => {
        const n = String(start + i);
        return ' '.repeat(width - n.length) + n + end;
      });
    },
    listItem(state, node) {
      state.renderContent(node);
    },
    codeBlock(state, node) {
      fence(state, node, (node.attrs.language as string | null) ?? '', node.textContent);
    },
    horizontalRule(state, node) {
      state.write('---');
      state.closeBlock(node);
    },
    hardBreak(state, _node, parent, index) {
      // At the end it means nothing, and a heading is one line.
      for (let i = index + 1; i < parent.childCount; i++) {
        if (parent.child(i).type.name !== 'hardBreak') {
          state.write(parent.type.name === 'heading' ? ' ' : '\\\n');
          return;
        }
      }
    },
    image(state, node) {
      const src = (node.attrs.src as string | null) ?? '';
      // Still on its way up: it is written once it has an address.
      if (src === '' || node.attrs.pending) return;
      const alt = state.esc(((node.attrs.alt as string | null) ?? '').replace(/\s+/g, ' '));
      state.write(`![${alt}](${target(src)}${titled(node.attrs.title)})`);
      state.closeBlock(node);
    },
    text(state, node, parent, index) {
      const text = node.text ?? '';
      const lineStart = index === 0 || parent.child(index - 1).type.name === 'hardBreak';
      let out = state.esc(text, lineStart);
      if (lineStart) out = out.replace(/^(\s*\d+)\)(\s|$)/, '$1\\)$2').replace(/^=/, '\\=');
      state.text(out, false);
    },
    [BLOCK_NODE](state, node) {
      const data = canonicalData(node.attrs.data);
      fence(state, node, node.attrs.type as string, JSON.stringify(data));
    },
  },
  {
    italic: marks.em ?? { open: '*', close: '*' },
    bold: marks.strong ?? { open: '**', close: '**' },
    strike: { open: '~~', close: '~~', mixable: true, expelEnclosingWhitespace: true },
    code: marks.code ?? { open: '`', close: '`', escape: false },
    link: {
      open: '[',
      close: (_state, mark) =>
        `](${target((mark.attrs.href as string | null) ?? '')}${titled(mark.attrs.title)})`,
      mixable: true,
    },
  },
  {
    hardBreakNodeName: 'hardBreak',
    // Raw HTML is dropped when a text is shown, so a typed `<b>` or `&amp;` has to say it is text.
    escapeExtraCharacters: /<(?=[A-Za-z/!?])|&(?=#?\w+;)/g,
  },
);

/** The document as Markdown, without a line end. */
export function toMarkdown(doc: PmNode): string {
  return serializer.serialize(doc, { tightLists: true }).trim();
}
