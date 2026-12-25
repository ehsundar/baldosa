/** The `/` menu: type a slash in a line and pick what goes there. */
import { Extension } from '@tiptap/core';
import Suggestion, { type SuggestionProps } from '@tiptap/suggestion';
import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react';
import { cn } from '../lib/utils';
import { BuiIcon } from '../render/icons';
import { matching, type InsertItem } from './insert';

interface OpenMenu {
  readonly items: readonly InsertItem[];
  readonly pick: (item: InsertItem) => void;
  readonly rect: () => DOMRect | null;
}

/** Where the menu (React) and the suggestion plugin (ProseMirror) meet. */
export class SlashStore {
  menu: OpenMenu | null = null;
  index = 0;
  private items: readonly InsertItem[] = [];

  /** What the menu offers from now on. */
  offer(items: readonly InsertItem[]): void {
    this.items = items;
  }

  find(query: string): InsertItem[] {
    return matching(this.items, query);
  }

  private listener: (() => void) | null = null;

  subscribe(listener: () => void): () => void {
    this.listener = listener;
    return () => {
      this.listener = null;
    };
  }

  open(props: SuggestionProps<InsertItem, InsertItem>): void {
    this.menu = {
      items: props.items,
      pick: (item) => {
        props.command(item);
      },
      rect: () => props.clientRect?.() ?? null,
    };
    this.index = Math.min(this.index, Math.max(0, props.items.length - 1));
    this.listener?.();
  }

  close(): void {
    this.menu = null;
    this.index = 0;
    this.listener?.();
  }

  move(to: number): void {
    const n = this.menu?.items.length ?? 0;
    if (n === 0) return;
    this.index = (to + n) % n;
    this.listener?.();
  }

  /** Keys while the menu is open; `true` when it took the key. */
  key(e: KeyboardEvent): boolean {
    if (!this.menu || this.menu.items.length === 0) return false;
    if (e.key === 'ArrowDown') this.move(this.index + 1);
    else if (e.key === 'ArrowUp') this.move(this.index - 1);
    else if (e.key === 'Enter' || e.key === 'Tab') {
      const item = this.menu.items[this.index];
      if (item) this.menu.pick(item);
    } else return false;
    return true;
  }
}

export function slashExtension(store: SlashStore) {
  return Extension.create({
    name: 'slashMenu',
    addProseMirrorPlugins() {
      return [
        Suggestion<InsertItem, InsertItem>({
          editor: this.editor,
          char: '/',
          allow: ({ state, range }) => {
            const $from = state.doc.resolve(range.from);
            return !$from.parent.type.spec.code && $from.parent.type.name === 'paragraph';
          },
          items: ({ query }) => store.find(query),
          command: ({ editor, range, props: item }) => {
            editor.chain().focus().deleteRange(range).run();
            item.run(editor);
          },
          render: () => ({
            onStart: (p) => {
              store.index = 0;
              store.open(p);
            },
            onUpdate: (p) => {
              store.open(p);
            },
            onKeyDown: ({ event }) => {
              if (event.key === 'Escape') {
                store.close();
                // Only the menu closes, not the sheet around the editor.
                event.stopPropagation();
                return true;
              }
              return store.key(event);
            },
            onExit: () => {
              store.close();
            },
          }),
        }),
      ];
    },
  });
}

export function SlashMenu({
  store,
  container,
}: {
  store: SlashStore;
  container: RefObject<HTMLElement | null>;
}) {
  const [, redraw] = useState(0);
  const box = useRef<HTMLDivElement>(null);
  useEffect(
    () =>
      store.subscribe(() => {
        redraw((n) => n + 1);
      }),
    [store],
  );
  const { menu, index } = store;

  // Under the slash, or over it when the window ends there.
  useLayoutEffect(() => {
    const el = box.current;
    const around = container.current?.getBoundingClientRect();
    const at = menu?.rect();
    if (!el || !around || !at) return;
    const { offsetWidth: w, offsetHeight: h } = el;
    const below = window.innerHeight - at.bottom;
    const top = below < h + 12 && at.top > below ? at.top - h - 6 : at.bottom + 6;
    el.style.top = `${top - around.top}px`;
    el.style.left = `${Math.max(0, Math.min(at.left - around.left, around.width - w))}px`;
    el.querySelector('[aria-selected=true]')?.scrollIntoView({ block: 'nearest' });
  });

  if (!menu || menu.items.length === 0) return null;
  return (
    <div
      ref={box}
      role="listbox"
      aria-label="Insert"
      className="absolute z-50 max-h-72 w-72 max-w-full overflow-y-auto rounded-md border bg-popover p-1 text-popover-foreground shadow-md"
    >
      {menu.items.map((item, i) => (
        <InsertRow
          key={item.id}
          item={item}
          selected={i === index}
          onHover={() => {
            if (store.index !== i) store.move(i);
          }}
          onPick={() => {
            menu.pick(item);
          }}
        />
      ))}
    </div>
  );
}

export function InsertIcon({ item }: { item: InsertItem }) {
  return item.icon ? (
    <item.icon className="size-4" />
  ) : (
    <BuiIcon icon={item.appIcon ?? 'grid'} className="size-4" aria-hidden />
  );
}

function InsertRow({
  item,
  selected,
  onHover,
  onPick,
}: {
  item: InsertItem;
  selected: boolean;
  onHover: () => void;
  onPick: () => void;
}) {
  return (
    <div
      role="option"
      aria-selected={selected}
      className={cn(
        'flex items-center gap-3 rounded-sm px-2 py-1.5',
        selected && 'bg-accent text-accent-foreground',
      )}
      onMouseMove={onHover}
      onMouseDown={(e) => {
        // The text keeps the cursor.
        e.preventDefault();
        onPick();
      }}
    >
      <span className="grid size-8 shrink-0 place-items-center rounded-md border bg-background text-muted-foreground">
        <InsertIcon item={item} />
      </span>
      <span className="min-w-0">
        <span className="block truncate text-sm font-medium">{item.label}</span>
        {item.description && (
          <span className="block truncate text-xs text-muted-foreground">{item.description}</span>
        )}
      </span>
    </div>
  );
}
