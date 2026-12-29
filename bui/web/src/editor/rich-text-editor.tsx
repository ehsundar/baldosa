/**
 * The editor: rich text people type in, Markdown in and out. The `editor` island draws it from a
 * server's document (island.tsx); a React app can use it by itself:
 *
 *     <RichTextEditor label="Comment" value={text} onChange={setText} tools={COMPACT_TOOLS} />
 *
 * What can be changed: the tools, blocks of the app's own and how they are drawn (`renderBlock`), uploads
 * (`uploadPicture`), the look, and every colour through the design tokens (bui/docs/editor.md).
 */
import { getSchema } from '@tiptap/core';
import { EditorContent, useEditor, type Editor, type JSONContent } from '@tiptap/react';
import { NodeSelection } from '@tiptap/pm/state';
import type { EditorView } from '@tiptap/pm/view';
import {
  useCallback,
  useEffect,
  useId,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
  type ReactNode,
  type Ref,
} from 'react';
import { Textarea } from '../components/ui/textarea';
import { TooltipProvider } from '../components/ui/tooltip';
import { cn } from '../lib/utils';
import { formatInteger } from '../protocol/format';
import { codePointLength } from '../protocol/validate';
import { BlockForm } from './block-form';
import { insertItems } from './insert';
import { BLOCK_NODE, markdownParser, toMarkdown, toolsIn } from './markdown';
import { PictureForm } from './picture-form';
import { extensions } from './schema';
import { SlashMenu, SlashStore, slashExtension } from './slash-menu';
import { Toolbar } from './toolbar';
import { knownTools, type BlockData, type EditorBlock, type EditorTool } from './types';
import { EditorUiProvider, type EditorUi } from './ui';

export interface PictureUploads {
  readonly accept: readonly string[];
  readonly maxBytes?: number | undefined;
  /** Uploads a file and answers with its address. */
  upload(file: File): Promise<string>;
}

export interface RichTextEditorHandle {
  focus(): void;
  /** The text as it is now, as Markdown. */
  markdown(): string;
  /** Shows another text; undo starts again. */
  replace(markdown: string): void;
  /** Waits for the pictures on their way up. */
  uploaded(): Promise<void>;
}

export interface RichTextEditorProps {
  readonly ref?: Ref<RichTextEditorHandle>;
  readonly id?: string | undefined;
  /** The accessible name. */
  readonly label: string;
  /** The Markdown to start with (`replace` changes it later). */
  readonly value: string;
  readonly onChange?: ((markdown: string) => void) | undefined;
  readonly placeholder?: string | undefined;
  readonly tools?: readonly EditorTool[] | undefined;
  readonly blocks?: readonly EditorBlock[] | undefined;
  readonly renderBlock?: ((type: string, data: BlockData) => ReactNode) | undefined;
  readonly pictures?: PictureUploads | null | undefined;
  /** `field`: a framed input. `page`: the page itself, with a toolbar that stays in view. */
  readonly look?: 'field' | 'page' | undefined;
  readonly lines?: number | undefined;
  readonly maxLength?: number | undefined;
  readonly disabled?: boolean | undefined;
  readonly invalid?: boolean | undefined;
  readonly describedBy?: string | undefined;
  /** Shown at the end of the line under the text ("Saved"). */
  readonly status?: ReactNode;
  /** Told what went wrong with a picture. */
  readonly onProblem?: ((message: string) => void) | undefined;
  readonly className?: string | undefined;
}

const NO_BLOCKS: readonly EditorBlock[] = [];

export function RichTextEditor(props: RichTextEditorProps) {
  // The text may use tools that are not offered: its editor has them all the same. Another text can need
  // others, and then the editor is made again.
  const [text, setText] = useState({ value: props.value, version: 0 });
  const replace = useCallback((value: string) => {
    setText((t) => ({ value, version: t.version + 1 }));
  }, []);
  return <EditorBody key={text.version} {...props} value={text.value} onReplace={replace} />;
}

/** Whether pasted plain text reads as Markdown: then it is taken as such. */
function looksLikeMarkdown(text: string): boolean {
  return /^(#{1,6} |[-*+] |\d+[.)] |> |```)|\*\*[^*\n]+\*\*|\[[^\]\n]+\]\([^)\n]+\)/m.test(text);
}

function EditorBody({
  ref,
  id,
  label,
  value,
  onChange,
  onReplace,
  placeholder,
  tools: offered,
  blocks = NO_BLOCKS,
  renderBlock,
  pictures = null,
  look = 'field',
  lines,
  maxLength,
  disabled = false,
  invalid = false,
  describedBy,
  status,
  onProblem,
  className,
}: RichTextEditorProps & { onReplace: (markdown: string) => void }) {
  const ownId = useId();
  const frame = useRef<HTMLDivElement>(null);
  const [linkOpen, setLinkOpen] = useState(false);
  const [source, setSource] = useState<string | null>(null);
  const [form, setForm] = useState<{
    block: EditorBlock;
    data: BlockData;
    isNew: boolean;
    save: (data: BlockData) => void;
  } | null>(null);
  const [addingPicture, setAddingPicture] = useState(false);

  const toolList = useMemo(() => knownTools(offered), [offered]);
  const toolSet = useMemo(() => new Set(toolList), [toolList]);
  // What the editor is made of does not change while it lives.
  const [made] = useState(() => {
    const slash = new SlashStore();
    const all = [
      ...extensions({
        tools: new Set([...toolSet, ...toolsIn(value)]),
        hasBlocks: blocks.length > 0,
        placeholder,
      }),
      slashExtension(slash),
    ];
    const types = blocks.map((b) => b.type);
    return {
      slash,
      uploads: new Map<string, { preview: string; done: Promise<void> }>(),
      extensions: all,
      content: markdownParser(getSchema(all), types).parse(value).toJSON() as JSONContent,
    };
  });
  const { slash, uploads } = made;
  const editorRef = useRef<Editor | null>(null);

  const read = useCallback(
    (e: Editor, markdown: string) =>
      markdownParser(
        e.schema,
        blocks.map((b) => b.type),
      ).parse(markdown),
    [blocks],
  );

  const upload = useCallback(
    (files: readonly File[], at?: number): boolean => {
      const e = editorRef.current;
      if (!e || !pictures || !('image' in e.schema.nodes)) return false;
      const wanted = files.filter((f) => f.type.startsWith('image/'));
      let pos = at;
      for (const file of wanted) {
        if (!pictures.accept.includes(file.type)) {
          onProblem?.(`${file.name || 'This picture'} is not a kind of picture we can show.`);
          continue;
        }
        if (pictures.maxBytes !== undefined && file.size > pictures.maxBytes) {
          const mb = Math.floor(pictures.maxBytes / (1024 * 1024));
          onProblem?.(`${file.name || 'This picture'} is too large: at most ${mb} MB.`);
          continue;
        }
        const pending = crypto.randomUUID();
        const preview = URL.createObjectURL(file);
        const settle = (src: string | null) => {
          uploads.delete(pending);
          const now = editorRef.current;
          if (now && !now.isDestroyed) {
            now.state.doc.descendants((node, p) => {
              if (node.attrs.pending !== pending) return true;
              // Undo takes the picture away; it never brings back the one still uploading.
              const tr = now.state.tr.setMeta('addToHistory', false);
              if (src) tr.setNodeMarkup(p, undefined, { ...node.attrs, src, pending: null });
              else tr.delete(p, p + node.nodeSize);
              now.view.dispatch(tr);
              return false;
            });
          }
          // The picture itself may still be loading: the preview is let go a little later.
          setTimeout(() => {
            URL.revokeObjectURL(preview);
          }, 10_000);
        };
        uploads.set(pending, {
          preview,
          done: pictures.upload(file).then(settle, (err: unknown) => {
            settle(null);
            onProblem?.(err instanceof Error ? err.message : 'The picture could not be uploaded.');
          }),
        });
        const node = { type: 'image', attrs: { src: '', pending } };
        const chain = e.chain();
        if (pos === undefined) chain.focus().insertContent(node).run();
        else chain.insertContentAt(pos, node).run();
        pos = undefined;
      }
      return wanted.length > 0;
    },
    [pictures, uploads, onProblem],
  );
  const uploadRef = useRef(upload);
  const changeRef = useRef(onChange);
  useEffect(() => {
    uploadRef.current = upload;
    changeRef.current = onChange;
  });

  const editor = useEditor({
    extensions: made.extensions,
    content: made.content,
    editable: !disabled,
    // Styles come with the app's (styles.css), not as an element added to the page.
    injectCSS: false,
    immediatelyRender: true,
    shouldRerenderOnTransaction: false,
    onBeforeCreate: ({ editor: e }) => {
      editorRef.current = e;
    },
    onUpdate: ({ editor: e }) => {
      changeRef.current?.(toMarkdown(e.state.doc));
    },
    editorProps: {
      attributes: {
        id: id ?? ownId,
        role: 'textbox',
        'aria-multiline': 'true',
        'aria-label': label,
        class: 'bui-editor-text',
        ...(invalid ? { 'aria-invalid': 'true' } : {}),
        ...(describedBy ? { 'aria-describedby': describedBy } : {}),
      },
      handleKeyDown: (view, event) => {
        if ((event.metaKey || event.ctrlKey) && !event.shiftKey && event.key === 'k') {
          if (!editorRef.current?.schema.marks.link) return false;
          event.preventDefault();
          setLinkOpen(true);
          return true;
        }
        const { selection } = view.state;
        if (
          event.key === 'Enter' &&
          selection instanceof NodeSelection &&
          selection.node.type.name === BLOCK_NODE
        ) {
          const dom = view.nodeDOM(selection.from);
          if (dom instanceof HTMLElement) {
            dom.querySelector<HTMLElement>('button[aria-label^="Edit"]')?.click();
            return true;
          }
        }
        return false;
      },
      handlePaste: (view, event) => {
        const data = event.clipboardData;
        if (!data) return false;
        if (data.files.length > 0 && uploadRef.current([...data.files])) return true;
        return pasteMarkdown(view, data);
      },
      handleDrop: (view, event, _slice, moved) => {
        if (moved || !event.dataTransfer?.files.length) return false;
        const at = view.posAtCoords({ left: event.clientX, top: event.clientY })?.pos;
        const taken = uploadRef.current([...event.dataTransfer.files], at);
        if (taken) event.preventDefault();
        return taken;
      },
      clipboardTextSerializer: (slice) => {
        const { schema } = slice.content.firstChild?.type ?? {};
        const doc = schema?.topNodeType.createAndFill(null, slice.content);
        return doc ? toMarkdown(doc) : slice.content.textBetween(0, slice.content.size, '\n\n');
      },
    },
  });
  useEffect(() => {
    editorRef.current = editor;
  }, [editor]);

  function pasteMarkdown(view: EditorView, data: DataTransfer): boolean {
    const text = data.getData('text/plain');
    const e = editorRef.current;
    if (!e || data.getData('text/html') !== '' || !looksLikeMarkdown(text)) return false;
    if (view.state.selection.$from.parent.type.spec.code) return false;
    const doc = read(e, text);
    const slice = doc.slice(0, doc.content.size);
    view.dispatch(view.state.tr.replaceSelection(slice).scrollIntoView());
    return true;
  }

  const markdown = () => source ?? toMarkdown(editor.state.doc);
  useImperativeHandle(ref, () => ({
    focus() {
      if (source === null) editor.commands.focus();
      else document.getElementById(`${ownId}-source`)?.focus();
    },
    markdown,
    replace: onReplace,
    async uploaded() {
      while (uploads.size > 0) await Promise.all([...uploads.values()].map((u) => u.done));
    },
  }));

  const items = useMemo(
    () =>
      insertItems(toolSet, blocks, {
        addBlock(block) {
          setForm({
            block,
            data: {},
            isNew: true,
            save(data) {
              editor
                .chain()
                .focus()
                .insertContent({ type: BLOCK_NODE, attrs: { type: block.type, data } })
                .run();
            },
          });
        },
        addPicture() {
          setAddingPicture(true);
        },
      }),
    [toolSet, blocks, editor],
  );
  useEffect(() => {
    slash.offer(items);
  }, [slash, items]);

  const ui = useMemo<EditorUi>(
    () => ({
      blocks,
      disabled,
      renderBlock,
      editBlock(block, data, save) {
        setForm({ block, data, isNew: false, save });
      },
      previewOf: (key) => uploads.get(key)?.preview,
    }),
    [blocks, disabled, renderBlock, uploads],
  );

  const showSource = (on: boolean) => {
    if (on) setSource(toMarkdown(editor.state.doc));
    // Its own editor again: the text may use other tools now.
    else if (source !== null) onReplace(source);
  };

  return (
    <EditorUiProvider value={ui}>
      <TooltipProvider delayDuration={400}>
        <div
          ref={frame}
          data-slot="editor"
          data-look={look}
          data-disabled={disabled || undefined}
          className={cn(
            'relative flex flex-col',
            look === 'field' &&
              'rounded-md border border-input bg-transparent shadow-xs transition-[color,box-shadow] focus-within:border-ring focus-within:ring-[3px] focus-within:ring-ring/50 dark:bg-input/30',
            look === 'field' &&
              invalid &&
              'border-destructive focus-within:border-destructive focus-within:ring-destructive/20',
            className,
          )}
          style={{ '--editor-lines': lines ?? (look === 'page' ? 12 : 6) } as React.CSSProperties}
        >
          {!disabled && (
            <div
              className={cn(
                'z-20 bg-background',
                look === 'page'
                  ? 'sticky top-[env(safe-area-inset-top)] -mx-1 border-b'
                  : 'rounded-t-md border-b',
              )}
            >
              <Toolbar
                editor={editor}
                tools={toolList}
                items={items}
                linkOpen={linkOpen}
                onLinkOpen={setLinkOpen}
                source={source !== null}
                onSource={showSource}
              />
            </div>
          )}
          {source === null ? (
            <EditorContent
              editor={editor}
              className={cn('bui-editor', look === 'field' ? 'px-3 py-2' : 'py-4')}
            />
          ) : (
            <Textarea
              id={`${ownId}-source`}
              aria-label={`${label}, as Markdown`}
              value={source}
              spellCheck={false}
              className="min-h-[calc(var(--editor-lines)*1.5rem)] rounded-none border-0 font-mono text-xs shadow-none focus-visible:ring-0"
              onChange={(e) => {
                setSource(e.target.value);
                onChange?.(e.target.value.trimEnd());
              }}
            />
          )}
          <SlashMenu store={slash} container={frame} />
          <Footer editor={editor} look={look} maxLength={maxLength} status={status} />
        </div>
        {form && (
          <BlockForm
            block={form.block}
            data={form.data}
            isNew={form.isNew}
            onClose={() => {
              setForm(null);
            }}
            onSave={(data) => {
              setForm(null);
              form.save(data);
            }}
          />
        )}
        {addingPicture && (
          <PictureForm
            accept={pictures?.accept ?? null}
            onClose={() => {
              setAddingPicture(false);
            }}
            onFiles={(files) => {
              setAddingPicture(false);
              upload(files);
            }}
            onAddress={(src) => {
              setAddingPicture(false);
              editor.chain().focus().insertContent({ type: 'image', attrs: { src } }).run();
            }}
          />
        )}
      </TooltipProvider>
    </EditorUiProvider>
  );
}

/** Words (on a page), how much room is left (once it matters) and the app's status. */
function Footer({
  editor,
  look,
  maxLength,
  status,
}: {
  editor: Editor;
  look: 'field' | 'page';
  maxLength: number | undefined;
  status: ReactNode;
}) {
  const [count, setCount] = useState(() => measure(editor));
  useEffect(() => {
    const update = () => {
      setCount(measure(editor));
    };
    editor.on('update', update);
    return () => {
      editor.off('update', update);
    };
  }, [editor]);
  const near = maxLength !== undefined && count.length > maxLength * 0.8;
  if (look === 'field' && !near && !status) return null;
  return (
    <div
      className={cn(
        'flex items-center gap-3 text-xs text-muted-foreground',
        look === 'field' ? 'border-t px-3 py-1.5' : 'border-t py-2',
      )}
    >
      {look === 'page' && (
        <span>
          {formatInteger(count.words)} {count.words === 1 ? 'word' : 'words'}
        </span>
      )}
      {near && (
        <span className={count.length > maxLength ? 'text-destructive' : undefined}>
          {formatInteger(count.length)} of {formatInteger(maxLength)} characters
        </span>
      )}
      <span className="flex-1" />
      {status}
    </div>
  );
}

function measure(editor: Editor): { words: number; length: number } {
  const { doc } = editor.state;
  const words = doc.textBetween(0, doc.content.size, ' ', ' ').split(/\s+/).filter(Boolean).length;
  return { words, length: codePointLength(toMarkdown(doc)) };
}
