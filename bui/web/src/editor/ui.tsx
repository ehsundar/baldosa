/** What the editor's parts share: the app's blocks and the ways to open their forms. */
import { createContext, useContext, type ComponentType, type ReactNode } from 'react';
import { Button } from '../components/ui/button';
import { Tooltip, TooltipContent, TooltipTrigger } from '../components/ui/tooltip';
import { cn } from '../lib/utils';
import { BuiIcon } from '../render/icons';
import type { BaldosaIconName } from '../render/baldosa-icons';
import type { BlockData, EditorBlock } from './types';

export interface EditorUi {
  readonly blocks: readonly EditorBlock[];
  readonly disabled: boolean;
  /** Opens a block's form; `save` gets the data when people are done. */
  editBlock(block: EditorBlock, data: BlockData, save: (data: BlockData) => void): void;
  /** Draws a block in the text; nothing: the standard card. */
  renderBlock?: ((type: string, data: BlockData) => ReactNode) | undefined;
  /** The local picture shown while an upload is on its way. */
  previewOf(id: string): string | undefined;
}

const UiContext = createContext<EditorUi | null>(null);
export const EditorUiProvider = UiContext.Provider;

export function useEditorUi(): EditorUi {
  const ui = useContext(UiContext);
  if (!ui) throw new Error('Editor parts must be rendered inside the editor.');
  return ui;
}

export type IconType = ComponentType<{ className?: string }>;

/** Baldosa's own drawing; Lucide is only for what it does not have (bui/docs/design-system.md). */
export function appIcon(name: BaldosaIconName): IconType {
  return function AppIcon(props) {
    return <BuiIcon icon={name} aria-hidden {...props} />;
  };
}
export const AddIcon = appIcon('add');
export const CopyIcon = appIcon('copy');
export const DeleteIcon = appIcon('delete');
export const EditIcon = appIcon('edit');
export const ImageIcon = appIcon('image');
export const LinkIcon = appIcon('link');
export const MoreIcon = appIcon('more');
export const UndoIcon = appIcon('undo');

const MAC = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.userAgent);

/** `Mod-Shift-8` as people read it: `⌘⇧8` or `Ctrl+Shift+8`. */
export function shortcut(keys: string): string {
  const names: Readonly<Record<string, string>> = MAC
    ? { Mod: '⌘', Shift: '⇧', Alt: '⌥', ArrowUp: '↑', ArrowDown: '↓' }
    : { Mod: 'Ctrl', ArrowUp: '↑', ArrowDown: '↓' };
  return keys
    .split('-')
    .map((k) => names[k] ?? k.toUpperCase())
    .join(MAC ? '' : '+');
}

/** A small icon button that leaves the cursor where it is in the text. */
export function ToolButton({
  icon: Icon,
  label,
  keys,
  active,
  className,
  ...props
}: {
  icon: IconType;
  label: string;
  keys?: string | undefined;
  active?: boolean;
} & React.ComponentProps<'button'>) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          aria-label={label}
          aria-pressed={active}
          onMouseDown={(e) => {
            e.preventDefault();
          }}
          className={cn(
            'text-muted-foreground pointer-coarse:size-10',
            active && 'bg-accent text-accent-foreground',
            className,
          )}
          {...props}
        >
          <Icon />
        </Button>
      </TooltipTrigger>
      <TooltipContent side="top" sideOffset={4}>
        {label}
        {keys && <span className="ml-2 opacity-60">{shortcut(keys)}</span>}
      </TooltipContent>
    </Tooltip>
  );
}
