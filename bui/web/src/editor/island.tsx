/**
 * The `editor` island (bui/docs/editor.md): the editor as an input of a BUI form. It writes its Markdown
 * under `name`, uploads pictures to the app's media API and, with `autosave`, saves the form while people
 * write.
 *
 * With autosave the text on the screen is people's own: a refetched screen never replaces what they are
 * typing. It carries either a text this editor saved (nothing to do), or someone else's; that one is
 * shown when there is nothing unsaved here, and otherwise people choose.
 */
import { CircleAlert, CloudOff } from 'lucide-react';
import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import { Button } from '../components/ui/button';
import { Field, FieldDescription, FieldError, FieldLabel } from '../components/ui/field';
import { Spinner } from '../components/ui/spinner';
import type { EditorProps } from '../gen/bui';
import { HttpError, randomId } from '../protocol/api';
import { isObject, str, type FormValue } from '../protocol/types';
import { checkText } from '../protocol/validate';
import { useBuiEnv, useForm, useScope, type IslandProps } from '../render/context';
import { Autosaver, type SaveOutcome, type SaveState } from './autosave';
import { canonicalData } from './markdown';
import { RichTextEditor, type PictureUploads, type RichTextEditorHandle } from './rich-text-editor';
import type { EditorBlock } from './types';

/** Saved texts to recognise when the screen comes back with one. */
const REMEMBERED = 8;

/** A text as two sides can compare it: blocks in one form, no empty lines at the ends. */
function comparable(markdown: string): string {
  return markdown
    .replace(
      /^(`{3,})([\w-]+)\n([^\n]*)\n\1$/gm,
      (whole, ticks: string, type: string, body: string) => {
        try {
          return `${ticks}${type}\n${JSON.stringify(canonicalData(JSON.parse(body)))}\n${ticks}`;
        } catch {
          return whole;
        }
      },
    )
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

export function EditorIsland({ props }: IslandProps<EditorProps>) {
  const id = useId();
  const { host } = useBuiEnv();
  const scope = useScope();
  const form = useForm();
  const editor = useRef<RichTextEditorHandle>(null);
  const name = str(props.name);
  const label = str(props.label);
  const incoming = str(props.value);
  const autosave = props.autosave ?? null;
  const look = props.look === 'page' ? 'page' : 'field';

  const [error, setError] = useState<string | null>(null);
  const [state, setState] = useState<SaveState>('saved');
  /** Someone else's text, while people decide which one stays. */
  const [theirs, setTheirs] = useState<string | null>(null);

  const text = useRef(incoming);
  const known = useRef<string[]>([comparable(incoming)]);
  const remember = (markdown: string) => {
    known.current = [...known.current, comparable(markdown)].slice(-REMEMBERED);
  };
  /** The form's values as of the last change: the form is gone when the last save runs on leaving. */
  const values = useRef<Record<string, FormValue>>({});
  /** The server said this version is old; the screen is on its way. */
  const outdated = useRef(false);
  const gone = useRef(false);

  const save = useCallback(async (): Promise<SaveOutcome> => {
    if (!autosave) return 'saved';
    await editor.current?.uploaded();
    if (!gone.current && form) values.current = form.values();
    const sent = { ...values.current, [name]: text.current };
    remember(text.current);
    let result;
    try {
      result = await host.postAction(
        autosave.action_id,
        sent,
        randomId(),
        scope?.screen.route ?? '/',
      );
    } catch (e) {
      if (e instanceof HttpError && e.status < 500 && e.status !== 429 && e.status !== 408) {
        setError(
          e.status === 401
            ? 'You are signed out. Sign in again in another tab, then write on: it will save.'
            : e.status === 403
              ? 'You do not have permission to change this.'
              : 'This could not be saved.',
        );
        return 'stopped';
      }
      return 'retry';
    }
    switch (result.status) {
      case 'ok': {
        setError(null);
        const next = isObject(result.values) ? (result.values as Record<string, FormValue>) : {};
        values.current = { ...values.current, ...next };
        form?.setValues(next);
        const keys = result.invalidate ?? [];
        if (keys.length > 0) host.invalidate(keys);
        return 'saved';
      }
      case 'invalid':
        setError(Object.values(result.field_errors).join(' ') || str(result.banner?.text));
        return 'stopped';
      case 'error': {
        const keys = result.invalidate ?? [];
        if (keys.length > 0) {
          // Someone changed it meanwhile: the screen comes back with what is there now.
          outdated.current = true;
          host.invalidate(keys);
        } else setError(str(result.banner.text));
        return 'stopped';
      }
      default:
        return 'stopped';
    }
  }, [autosave, form, host, name, scope]);

  const latest = useRef({ save, host, props });
  useEffect(() => {
    latest.current = { save, host, props };
  });
  const [saver] = useState(
    // eslint-disable-next-line react-hooks/refs -- read when it saves, never while drawing
    () =>
      new Autosaver({
        delayMs: autosave?.delay_ms ?? 0,
        save: () => latest.current.save(),
        onState: (s) => {
          if (!gone.current) setState(s);
        },
      }),
  );

  const change = (markdown: string) => {
    text.current = markdown;
    setError(null);
    if (!autosave) return;
    if (form) values.current = form.values();
    saver.touch();
  };

  const show = useCallback(
    (markdown: string) => {
      text.current = markdown;
      known.current = [comparable(markdown)];
      editor.current?.replace(markdown);
      saver.reset();
      setTheirs(null);
      setError(null);
    },
    [saver],
  );

  // A new document came for this screen.
  const seen = useRef(props);
  useEffect(() => {
    if (seen.current === props) return;
    const before = str(seen.current.value);
    seen.current = props;
    const now = str(props.value);
    const wasOutdated = outdated.current;
    outdated.current = false;
    const same = comparable(now);
    const ours = known.current.includes(same) || same === comparable(text.current);
    if (!autosave) {
      // Like any input: a new value from the server is shown.
      if (now !== before) show(now);
    } else if (ours) {
      if (wasOutdated) saver.release();
      // eslint-disable-next-line react-hooks/set-state-in-effect -- the saver and the editor decide
    } else if (!saver.dirty) show(now);
    else {
      saver.hold();
      setTheirs(now);
    }
  }, [props, autosave, saver, show]);

  // The form's input.
  useEffect(() => {
    if (!form || name === '') return undefined;
    return form.register(name, {
      value: () => text.current,
      check: () => {
        const p = latest.current.props;
        return checkText({ required: p.required, max_len: p.max_len }, str(p.label), text.current);
      },
      setError,
      focus: () => editor.current?.focus(),
      // The server's own spelling of what was saved.
      set: (v) => {
        if (typeof v === 'string') remember(v);
      },
      settle: async () => {
        await editor.current?.uploaded();
        return saver.flush();
      },
    });
  }, [form, name, saver]);

  // Leaving: the browser asks first, the network coming back saves at once, and going to another screen
  // saves what is left.
  useEffect(() => {
    gone.current = false;
    const onLeave = (e: BeforeUnloadEvent) => {
      if (saver.dirty && autosave) e.preventDefault();
    };
    const onOnline = () => {
      saver.wake();
    };
    addEventListener('beforeunload', onLeave);
    addEventListener('online', onOnline);
    return () => {
      removeEventListener('beforeunload', onLeave);
      removeEventListener('online', onOnline);
      gone.current = true;
      if (!autosave || !saver.dirty) return;
      const { host: h } = latest.current;
      void saver.flush().then((ok) => {
        saver.dispose();
        if (!ok && gone.current)
          h.toast({ text: 'Your last changes could not be saved.', tone: 'danger' });
      });
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [saver]);

  const images = props.images ?? null;
  const pictures = useMemo<PictureUploads | null>(
    () =>
      images && host.uploadPicture
        ? {
            accept: images.accepted_types,
            maxBytes: images.max_bytes,
            upload: (file) =>
              host.uploadPicture?.(images.endpoint, file) ??
              Promise.reject(new Error('Pictures cannot be uploaded here.')),
          }
        : null,
    [images, host],
  );

  // The offer (tools, blocks) stays the same object while it says the same.
  const blocksJson = JSON.stringify(props.blocks ?? []);
  const [blocks, setBlocks] = useState<{ json: string; list: EditorBlock[] }>(() => ({
    json: blocksJson,
    list: props.blocks ?? [],
  }));
  if (blocks.json !== blocksJson) setBlocks({ json: blocksJson, list: props.blocks ?? [] });

  const describedBy =
    [props.help ? `${id}-help` : '', error !== null ? `${id}-error` : '']
      .filter(Boolean)
      .join(' ') || undefined;
  return (
    <Field data-invalid={error !== null ? true : undefined}>
      <FieldLabel htmlFor={id} className={look === 'page' ? 'sr-only' : undefined}>
        {label}
      </FieldLabel>
      {theirs !== null && (
        <div
          role="alert"
          className="flex flex-wrap items-center gap-2 rounded-md border border-warning/30 bg-warning/5 p-3 text-sm"
        >
          <span className="min-w-48 flex-1">
            Someone else changed this text while you were writing. Which one should stay?
          </span>
          <Button
            type="button"
            size="sm"
            variant="outline"
            onClick={() => {
              show(theirs);
            }}
          >
            Take theirs
          </Button>
          <Button
            type="button"
            size="sm"
            onClick={() => {
              remember(theirs);
              setTheirs(null);
              saver.release();
            }}
          >
            Keep mine
          </Button>
        </div>
      )}
      <RichTextEditor
        ref={editor}
        id={id}
        label={label}
        value={incoming}
        onChange={change}
        placeholder={props.placeholder ?? undefined}
        tools={props.tools}
        blocks={blocks.list}
        pictures={pictures}
        look={look}
        lines={props.lines ?? undefined}
        maxLength={props.max_len ?? undefined}
        invalid={error !== null}
        describedBy={describedBy}
        onProblem={(message) => {
          host.toast({ text: message, tone: 'danger' });
        }}
        status={autosave ? <SaveStatus state={state} /> : undefined}
      />
      {props.help && <FieldDescription id={`${id}-help`}>{props.help}</FieldDescription>}
      {error !== null && <FieldError id={`${id}-error`}>{error}</FieldError>}
    </Field>
  );
}

function SaveStatus({ state }: { state: SaveState }) {
  return (
    <span role="status" className="flex items-center gap-1.5" data-save-state={state}>
      {state === 'saved' ? (
        'Saved'
      ) : state === 'retrying' ? (
        <>
          <CloudOff className="size-3.5" aria-hidden /> Not saved yet, trying again
        </>
      ) : state === 'stopped' ? (
        <span className="flex items-center gap-1.5 text-destructive">
          <CircleAlert className="size-3.5" aria-hidden /> Not saved
        </span>
      ) : (
        <>
          <Spinner className="size-3" aria-hidden /> Saving…
        </>
      )}
    </span>
  );
}
