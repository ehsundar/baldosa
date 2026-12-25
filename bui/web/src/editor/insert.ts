/** What can be put in the text: the entries of the `/` menu and of the toolbar's Insert menu. */
import type { Editor } from '@tiptap/react';
import {
  Heading1,
  Heading2,
  List,
  ListOrdered,
  Minus,
  Pilcrow,
  Quote,
  SquareCode,
} from 'lucide-react';
import type { EditorBlock, EditorTool } from './types';
import { ImageIcon, type IconType } from './ui';

export interface InsertItem {
  readonly id: string;
  readonly label: string;
  readonly description: string;
  /** Other words people look for. */
  readonly words: string;
  readonly icon: IconType | null;
  /** The app's icon, for a block of its own. */
  readonly appIcon?: string | null | undefined;
  /** New things go in the Insert menu; the rest changes the line at the cursor. */
  readonly adds: boolean;
  run(editor: Editor): void;
}

export interface InsertHandlers {
  addBlock(block: EditorBlock): void;
  /** Asks for a picture: a file, or an address. */
  addPicture(): void;
}

export function insertItems(
  tools: ReadonlySet<EditorTool>,
  blocks: readonly EditorBlock[],
  on: InsertHandlers,
): InsertItem[] {
  const items: (InsertItem & { tool?: EditorTool })[] = [
    {
      id: 'text',
      label: 'Text',
      description: 'A plain paragraph',
      words: 'paragraph normal',
      icon: Pilcrow,
      adds: false,
      run: (e) => void e.chain().focus().clearNodes().run(),
    },
    {
      id: 'heading',
      tool: 'heading',
      label: 'Heading',
      description: 'A large heading',
      words: 'title h1',
      icon: Heading1,
      adds: false,
      run: (e) => void e.chain().focus().setHeading({ level: 1 }).run(),
    },
    {
      id: 'subheading',
      tool: 'heading',
      label: 'Subheading',
      description: 'A heading for a section',
      words: 'title h2 section',
      icon: Heading2,
      adds: false,
      run: (e) => void e.chain().focus().setHeading({ level: 2 }).run(),
    },
    {
      id: 'bullet_list',
      tool: 'bullet_list',
      label: 'Bulleted list',
      description: 'A simple list',
      words: 'ul unordered points',
      icon: List,
      adds: false,
      run: (e) => void e.chain().focus().toggleBulletList().run(),
    },
    {
      id: 'ordered_list',
      tool: 'ordered_list',
      label: 'Numbered list',
      description: 'Steps in order',
      words: 'ol ordered steps',
      icon: ListOrdered,
      adds: false,
      run: (e) => void e.chain().focus().toggleOrderedList().run(),
    },
    {
      id: 'quote',
      tool: 'quote',
      label: 'Quote',
      description: 'Words that stand out',
      words: 'blockquote callout',
      icon: Quote,
      adds: false,
      run: (e) => void e.chain().focus().toggleBlockquote().run(),
    },
    {
      id: 'code_block',
      tool: 'code_block',
      label: 'Code',
      description: 'Lines of code, as typed',
      words: 'pre monospace snippet',
      icon: SquareCode,
      adds: false,
      run: (e) => void e.chain().focus().toggleCodeBlock().run(),
    },
    {
      id: 'image',
      tool: 'image',
      label: 'Picture',
      description: 'Upload one, or paste its address',
      words: 'image photo upload',
      icon: ImageIcon,
      adds: true,
      run: () => {
        on.addPicture();
      },
    },
    {
      id: 'divider',
      tool: 'divider',
      label: 'Divider',
      description: 'A line between two parts',
      words: 'hr rule separator',
      icon: Minus,
      adds: true,
      run: (e) => void e.chain().focus().setHorizontalRule().run(),
    },
  ];
  return [
    ...items.filter((i) => i.tool === undefined || tools.has(i.tool)),
    ...blocks.map((b): InsertItem => ({
      id: `block:${b.type}`,
      label: b.label,
      description: b.description ?? '',
      words: b.type,
      icon: null,
      appIcon: b.icon,
      adds: true,
      run: () => {
        on.addBlock(b);
      },
    })),
  ];
}

/** The items for what follows the `/`: those starting with it first. */
export function matching(items: readonly InsertItem[], query: string): InsertItem[] {
  const q = query.trim().toLowerCase();
  if (q === '') return [...items];
  const rank = (i: InsertItem) => {
    const label = i.label.toLowerCase();
    if (label.startsWith(q)) return 0;
    if (label.includes(q)) return 1;
    return `${i.words} ${i.description}`
      .toLowerCase()
      .split(/\s+/)
      .some((w) => w.startsWith(q))
      ? 2
      : 3;
  };
  return items
    .map((i) => ({ i, r: rank(i) }))
    .filter((x) => x.r < 3)
    .sort((a, b) => a.r - b.r)
    .map((x) => x.i);
}
