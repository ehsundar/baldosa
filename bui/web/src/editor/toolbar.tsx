/** The editor's toolbar: formatting for the cursor's line and selection, things to insert, and more. */
import { useEditorState, type Editor } from '@tiptap/react';
import {
  ArrowDown,
  ArrowUp,
  Bold,
  ChevronDown,
  Code,
  FileCode2,
  Italic,
  List,
  ListOrdered,
  Quote,
  Redo2,
  SquareCode,
  Strikethrough,
  Unlink,
} from 'lucide-react';
import { useId, useState, type KeyboardEvent } from 'react';
import { Button } from '../components/ui/button';
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuShortcut,
  DropdownMenuTrigger,
} from '../components/ui/dropdown-menu';
import { Input } from '../components/ui/input';
import { Popover, PopoverContent, PopoverTrigger } from '../components/ui/popover';
import type { InsertItem } from './insert';
import { completeAddress, isLinkAddress } from './schema';
import { InsertIcon } from './slash-menu';
import type { EditorTool } from './types';
import {
  AddIcon,
  CopyIcon,
  DeleteIcon,
  LinkIcon,
  MoreIcon,
  ToolButton,
  UndoIcon,
  shortcut,
  type IconType,
} from './ui';

interface Format {
  readonly tool: EditorTool;
  readonly icon: IconType;
  readonly label: string;
  readonly keys: string;
  readonly name: string;
  readonly toggle: (e: Editor) => void;
}

const FORMATS: readonly Format[] = [
  {
    tool: 'bold',
    icon: Bold,
    label: 'Bold',
    keys: 'Mod-b',
    name: 'bold',
    toggle: (e) => void e.chain().focus().toggleBold().run(),
  },
  {
    tool: 'italic',
    icon: Italic,
    label: 'Italic',
    keys: 'Mod-i',
    name: 'italic',
    toggle: (e) => void e.chain().focus().toggleItalic().run(),
  },
  {
    tool: 'strike',
    icon: Strikethrough,
    label: 'Strikethrough',
    keys: 'Mod-Shift-s',
    name: 'strike',
    toggle: (e) => void e.chain().focus().toggleStrike().run(),
  },
  {
    tool: 'code',
    icon: Code,
    label: 'Code in the line',
    keys: 'Mod-e',
    name: 'code',
    toggle: (e) => void e.chain().focus().toggleCode().run(),
  },
  {
    tool: 'bullet_list',
    icon: List,
    label: 'Bulleted list',
    keys: 'Mod-Shift-8',
    name: 'bulletList',
    toggle: (e) => void e.chain().focus().toggleBulletList().run(),
  },
  {
    tool: 'ordered_list',
    icon: ListOrdered,
    label: 'Numbered list',
    keys: 'Mod-Shift-7',
    name: 'orderedList',
    toggle: (e) => void e.chain().focus().toggleOrderedList().run(),
  },
  {
    tool: 'quote',
    icon: Quote,
    label: 'Quote',
    keys: 'Mod-Shift-b',
    name: 'blockquote',
    toggle: (e) => void e.chain().focus().toggleBlockquote().run(),
  },
  {
    tool: 'code_block',
    icon: SquareCode,
    label: 'Code',
    keys: 'Mod-Alt-c',
    name: 'codeBlock',
    toggle: (e) => void e.chain().focus().toggleCodeBlock().run(),
  },
];

const STYLES = [
  { level: 0, label: 'Text', className: '', keys: 'Mod-Alt-0' },
  { level: 1, label: 'Heading', className: 'text-lg font-semibold', keys: 'Mod-Alt-1' },
  { level: 2, label: 'Subheading', className: 'font-semibold', keys: 'Mod-Alt-2' },
] as const;

export interface ToolbarProps {
  readonly editor: Editor;
  /** The tools offered, in order. */
  readonly tools: readonly EditorTool[];
  readonly items: readonly InsertItem[];
  readonly linkOpen: boolean;
  readonly onLinkOpen: (open: boolean) => void;
  readonly source: boolean;
  readonly onSource: (on: boolean) => void;
}

export function Toolbar({
  editor,
  tools,
  items,
  linkOpen,
  onLinkOpen,
  source,
  onSource,
}: ToolbarProps) {
  const s = useEditorState({
    editor,
    selector: ({ editor: e }) => ({
      active: FORMATS.filter((f) => e.isActive(f.name)).map((f) => f.name),
      level: e.isActive('heading') ? Number(e.getAttributes('heading').level) : 0,
      link: e.isActive('link'),
      canUndo: e.can().undo(),
      canRedo: e.can().redo(),
      top: e.state.selection.$from.index(0),
      count: e.state.doc.childCount,
    }),
  });
  const adds = items.filter((i) => i.adds);
  const style = STYLES[Math.min(s.level, 2)] ?? STYLES[0];

  // One stop for Tab, arrows inside (the toolbar pattern).
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
    const all = [...e.currentTarget.querySelectorAll<HTMLElement>('button:not(:disabled)')];
    const at = all.indexOf(document.activeElement as HTMLElement);
    if (at < 0) return;
    e.preventDefault();
    all[(at + (e.key === 'ArrowRight' ? 1 : -1) + all.length) % all.length]?.focus();
  };

  return (
    <div
      role="toolbar"
      aria-label="Formatting"
      className="flex items-center gap-0.5 overflow-x-auto p-1 [scrollbar-width:none]"
      onKeyDown={onKeyDown}
    >
      {!source && (
        <>
          {tools.includes('heading') && (
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="w-28 justify-between px-2"
                  aria-label={`Style: ${style.label}`}
                >
                  {style.label}
                  <ChevronDown className="opacity-60" />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="start" className="w-52">
                {STYLES.map((o) => (
                  <DropdownMenuItem
                    key={o.level}
                    className={o.className}
                    onSelect={() => {
                      const c = editor.chain().focus();
                      if (o.level === 0) c.setParagraph().run();
                      else c.setHeading({ level: o.level }).run();
                    }}
                  >
                    {o.label}
                    <DropdownMenuShortcut>{shortcut(o.keys)}</DropdownMenuShortcut>
                  </DropdownMenuItem>
                ))}
              </DropdownMenuContent>
            </DropdownMenu>
          )}
          {tools.map((tool) => {
            if (tool === 'link')
              return (
                <LinkTool
                  key={tool}
                  editor={editor}
                  active={s.link}
                  open={linkOpen}
                  onOpen={onLinkOpen}
                />
              );
            const f = FORMATS.find((x) => x.tool === tool);
            return f ? (
              <ToolButton
                key={tool}
                icon={f.icon}
                label={f.label}
                keys={f.keys}
                active={s.active.includes(f.name)}
                onClick={() => {
                  f.toggle(editor);
                }}
              />
            ) : null;
          })}
          {adds.length > 0 && (
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button type="button" variant="ghost" size="sm" className="px-2">
                  <AddIcon />
                  Insert
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="start" className="w-60">
                {adds.map((i) => (
                  <DropdownMenuItem
                    key={i.id}
                    onSelect={() => {
                      i.run(editor);
                    }}
                  >
                    <InsertIcon item={i} />
                    {i.label}
                  </DropdownMenuItem>
                ))}
              </DropdownMenuContent>
            </DropdownMenu>
          )}
        </>
      )}
      <span className="min-w-2 flex-1" />
      {!source && (
        <>
          <ToolButton
            icon={UndoIcon}
            label="Undo"
            keys="Mod-z"
            disabled={!s.canUndo}
            onClick={() => void editor.chain().focus().undo().run()}
          />
          <ToolButton
            icon={Redo2}
            label="Redo"
            keys="Mod-Shift-z"
            disabled={!s.canRedo}
            onClick={() => void editor.chain().focus().redo().run()}
          />
        </>
      )}
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label="More"
            className="text-muted-foreground"
          >
            <MoreIcon />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="w-64">
          {!source && (
            <>
              <DropdownMenuItem
                disabled={s.top <= 0}
                onSelect={() => void editor.chain().focus().moveBlock(-1).run()}
              >
                <ArrowUp /> Move up
                <DropdownMenuShortcut>{shortcut('Alt-Shift-ArrowUp')}</DropdownMenuShortcut>
              </DropdownMenuItem>
              <DropdownMenuItem
                disabled={s.top >= s.count - 1}
                onSelect={() => void editor.chain().focus().moveBlock(1).run()}
              >
                <ArrowDown /> Move down
                <DropdownMenuShortcut>{shortcut('Alt-Shift-ArrowDown')}</DropdownMenuShortcut>
              </DropdownMenuItem>
              <DropdownMenuItem onSelect={() => void editor.chain().focus().duplicateBlock().run()}>
                <CopyIcon /> Duplicate
                <DropdownMenuShortcut>{shortcut('Mod-Shift-d')}</DropdownMenuShortcut>
              </DropdownMenuItem>
              <DropdownMenuItem onSelect={() => void editor.chain().focus().deleteBlock().run()}>
                <DeleteIcon /> Delete
              </DropdownMenuItem>
              <DropdownMenuSeparator />
            </>
          )}
          <DropdownMenuCheckboxItem checked={source} onCheckedChange={onSource}>
            <FileCode2 /> Edit as Markdown
          </DropdownMenuCheckboxItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  );
}

function LinkTool({
  editor,
  active,
  open,
  onOpen,
}: {
  editor: Editor;
  active: boolean;
  open: boolean;
  onOpen: (open: boolean) => void;
}) {
  return (
    <Popover open={open} onOpenChange={onOpen}>
      <PopoverTrigger asChild>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          aria-label="Link"
          aria-pressed={active}
          title={`Link ${shortcut('Mod-k')}`}
          className={active ? 'bg-accent text-accent-foreground' : 'text-muted-foreground'}
          onMouseDown={(e) => {
            e.preventDefault();
          }}
        >
          <LinkIcon />
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        className="w-80 p-3"
        onCloseAutoFocus={(e) => {
          e.preventDefault();
          editor.commands.focus();
        }}
      >
        <LinkForm
          editor={editor}
          active={active}
          onDone={() => {
            onOpen(false);
          }}
        />
      </PopoverContent>
    </Popover>
  );
}

function LinkForm({
  editor,
  active,
  onDone,
}: {
  editor: Editor;
  active: boolean;
  onDone: () => void;
}) {
  const id = useId();
  const [url, setUrl] = useState(() => (editor.getAttributes('link').href as string | null) ?? '');
  const [wrong, setWrong] = useState(false);
  const save = () => {
    const href = completeAddress(url);
    if (!isLinkAddress(href)) {
      setWrong(true);
      return;
    }
    const c = editor.chain().focus();
    if (active) c.extendMarkRange('link').setLink({ href }).run();
    else if (editor.state.selection.empty)
      c.insertContent({
        type: 'text',
        text: url.trim(),
        marks: [{ type: 'link', attrs: { href } }],
      })
        .unsetMark('link')
        .run();
    else c.setLink({ href }).run();
    onDone();
  };
  return (
    <div className="flex flex-col gap-2">
      <label htmlFor={id} className="text-xs font-medium">
        Address
      </label>
      <div className="flex gap-1">
        <Input
          id={id}
          autoFocus
          value={url}
          placeholder="https://… or /pages/…"
          className="h-8"
          aria-invalid={wrong || undefined}
          aria-describedby={wrong ? `${id}-wrong` : undefined}
          onChange={(e) => {
            setUrl(e.target.value);
            setWrong(false);
          }}
          onKeyDown={(e) => {
            if (e.key !== 'Enter') return;
            // Not a submission of the screen's form.
            e.preventDefault();
            save();
          }}
        />
        <Button type="button" size="sm" onClick={save}>
          {active ? 'Change' : 'Add'}
        </Button>
        {active && (
          <ToolButton
            icon={Unlink}
            label="Remove the link"
            onClick={() => {
              editor.chain().focus().extendMarkRange('link').unsetLink().run();
              onDone();
            }}
          />
        )}
      </div>
      {wrong && (
        <p id={`${id}-wrong`} className="text-xs text-destructive">
          Use an https:// address, an email address or a path like /pages/help.
        </p>
      )}
    </div>
  );
}
