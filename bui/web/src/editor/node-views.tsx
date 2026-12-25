/** How a block of the app's own and a picture are drawn in the text. */
import { useId, useState } from 'react';
import { NodeViewWrapper, type NodeViewProps } from '@tiptap/react';
import { GripVertical } from 'lucide-react';
import { Badge } from '../components/ui/badge';
import { Input } from '../components/ui/input';
import { Spinner } from '../components/ui/spinner';
import { cn } from '../lib/utils';
import { safeMediaUrl } from '../protocol/media';
import { isObject, str } from '../protocol/types';
import { BuiIcon } from '../render/icons';
import { BuiNode } from '../render/node';
import type { BlockData, EditorBlock } from './types';
import { DeleteIcon, EditIcon, ToolButton, useEditorUi } from './ui';

const texts = (v: unknown): string[] =>
  Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : [];

/** The standard card's inside: the first field as its title, the other short ones after it. */
function Summary({ block, data }: { block: EditorBlock; data: BlockData }) {
  const [first, ...rest] = block.fields;
  const component = block.fields.find((f) => f.kind === 'component');
  if (component && isObject(data[component.name])) {
    // A live picture of the component; it is not for clicking here.
    return (
      <div inert className="pt-1">
        <BuiNode node={data[component.name]} />
      </div>
    );
  }
  const short = rest
    .filter((f) => f.kind === 'text' || f.kind === undefined)
    .map((f) => str(data[f.name]))
    .filter(Boolean);
  const title = first?.kind === 'list' ? '' : str(first && data[first.name]);
  return (
    <div className="flex min-w-0 flex-col gap-1">
      {(title || short.length > 0) && (
        <p className="text-sm break-words">
          <span className="font-medium">{title}</span>
          {short.length > 0 && (
            <span className="text-muted-foreground">
              {title && ' · '}
              {short.join(' · ')}
            </span>
          )}
        </p>
      )}
      {block.fields.map((f) =>
        f.kind === 'list' ? (
          <div key={f.name} className="flex flex-wrap gap-1">
            {texts(data[f.name]).map((t, i) => (
              <Badge key={i} variant="secondary">
                {t}
              </Badge>
            ))}
          </div>
        ) : f !== first && (f.kind === 'markdown' || f.kind === 'long_text') && data[f.name] ? (
          <p
            key={f.name}
            className="line-clamp-3 text-sm whitespace-pre-line text-muted-foreground"
          >
            {str(data[f.name])}
          </p>
        ) : null,
      )}
    </div>
  );
}

export function BlockCard({ node, selected, updateAttributes, deleteNode }: NodeViewProps) {
  const ui = useEditorUi();
  const type = str(node.attrs.type);
  const data = (isObject(node.attrs.data) ? node.attrs.data : {}) as BlockData;
  const block = ui.blocks.find((b) => b.type === type);
  const edit = () => {
    if (block && !ui.disabled)
      ui.editBlock(block, data, (next) => {
        updateAttributes({ data: next });
      });
  };
  const custom = ui.renderBlock?.(type, data);
  return (
    <NodeViewWrapper
      className={cn(
        'group/block my-3 rounded-lg border bg-card p-3 shadow-xs transition-shadow',
        selected && 'border-ring ring-[3px] ring-ring/40',
      )}
      data-editor-block={type}
      onDoubleClick={edit}
    >
      <div className="flex items-center gap-1" contentEditable={false}>
        <span
          data-drag-handle=""
          className="-ml-1 cursor-grab text-muted-foreground/60"
          title="Drag to move"
        >
          <GripVertical className="size-4" aria-hidden />
        </span>
        {block?.icon && <BuiIcon icon={block.icon} className="size-3.5 text-muted-foreground" />}
        <span className="flex-1 truncate text-xs font-medium text-muted-foreground">
          {block?.label ?? type}
        </span>
        {!ui.disabled && (
          <span className="-my-1 flex">
            {block && (
              <ToolButton
                icon={EditIcon}
                label={`Edit ${block.label.toLowerCase()}`}
                onClick={edit}
              />
            )}
            <ToolButton
              icon={DeleteIcon}
              label={`Delete ${(block?.label ?? 'block').toLowerCase()}`}
              onClick={deleteNode}
            />
          </span>
        )}
      </div>
      <div contentEditable={false} className="pt-1">
        {custom ?? (block ? <Summary block={block} data={data} /> : null)}
      </div>
    </NodeViewWrapper>
  );
}

export function Picture({ node, selected, updateAttributes, deleteNode }: NodeViewProps) {
  const ui = useEditorUi();
  const id = useId();
  const pending = str(node.attrs.pending);
  const src = pending ? ui.previewOf(pending) : safeMediaUrl(node.attrs.src);
  const alt = str(node.attrs.alt);
  // Typed here first: writing each letter to the text would move the cursor out of the field.
  const [typed, setTyped] = useState<string | null>(null);
  const keep = () => {
    if (typed !== null && typed !== alt) updateAttributes({ alt: typed.trim() || null });
    setTyped(null);
  };
  return (
    <NodeViewWrapper className="my-3" data-editor-picture="">
      <figure
        contentEditable={false}
        className={cn('relative rounded-md', selected && 'ring-[3px] ring-ring/50')}
      >
        {src ? (
          <img
            src={src}
            alt={alt}
            data-drag-handle=""
            className={cn('w-full rounded-md', pending && 'opacity-50')}
          />
        ) : (
          <p className="rounded-md border border-dashed p-4 text-sm text-muted-foreground">
            This picture cannot be shown: {str(node.attrs.src) || 'it has no address'}
          </p>
        )}
        {pending && (
          <span className="absolute inset-0 grid place-items-center" role="status">
            <Spinner className="size-6" aria-label="Uploading the picture" />
          </span>
        )}
        {!pending && !ui.disabled && (
          <ToolButton
            icon={DeleteIcon}
            label="Delete picture"
            onClick={deleteNode}
            className="absolute top-2 right-2 bg-background/90 shadow-xs"
          />
        )}
      </figure>
      {!pending && !ui.disabled && (selected || typed !== null || alt === '') && (
        <Input
          id={id}
          contentEditable={false}
          aria-label="Describe the picture"
          placeholder="Describe the picture for people who cannot see it"
          value={typed ?? alt}
          className="mt-2 h-8 text-xs"
          onChange={(e) => {
            setTyped(e.target.value);
          }}
          onBlur={keep}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === 'Enter') {
              e.preventDefault();
              keep();
            }
          }}
        />
      )}
    </NodeViewWrapper>
  );
}
