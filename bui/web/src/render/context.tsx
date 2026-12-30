/**
 * React context for rendering BUI: the host, the theme, the app's islands, and the screen and form
 * scopes actions run in.
 */
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ComponentType,
  type ReactNode,
} from 'react';
import { DEFAULT_THEME, type Banner, type FormValue, type Theme } from '../protocol/types';
import type { NativeComponent } from '../protocol/types';
import { runAction } from './actions';
import type { BuiHost, FormScope, ScreenScope } from './host';

/** Props an island component receives; it writes form values through `useField` like any input. */
export interface IslandProps<P = Record<string, unknown>> {
  readonly props: P;
  readonly node: NativeComponent;
}

/** An app's islands by name (`tile_preview`, `image_upload`…). Unlisted islands render their fallback. */
export type IslandRegistry = Readonly<Record<string, ComponentType<IslandProps<never>>>>;

export interface BuiEnv {
  readonly host: BuiHost;
  readonly theme: Theme;
  readonly islands: IslandRegistry;
}

const EnvContext = createContext<BuiEnv | null>(null);
const ScopeContext = createContext<ScreenScope | null>(null);
const FormContext = createContext<FormStore | null>(null);
const FormBusyContext = createContext(false);
const MarksOptionalContext = createContext(false);

export function BuiEnvProvider({ env, children }: { env: BuiEnv; children: ReactNode }) {
  return <EnvContext.Provider value={env}>{children}</EnvContext.Provider>;
}

export function useBuiEnv(): BuiEnv {
  const env = useContext(EnvContext);
  if (!env) throw new Error('BUI components must be rendered inside <BuiEnvProvider>.');
  return env;
}

/** The theme, or the default outside a provider (tests of single components). */
export function useTheme(): Theme {
  return useContext(EnvContext)?.theme ?? DEFAULT_THEME;
}

export function useScope(): ScreenScope | null {
  return useContext(ScopeContext);
}

export function useForm(): FormStore | null {
  return useContext(FormContext);
}

/**
 * Runs actions from one element: `const [run, busy] = useAction(); run(action)`. The element is the
 * idempotency source, so retries of the same intent reuse their key.
 */
export function useAction(): [(action: unknown) => Promise<void>, boolean] {
  const { host } = useBuiEnv();
  const scope = useScope();
  const form = useForm();
  const source = useRef({}).current;
  const [busy, setBusy] = useState(false);
  const run = useCallback(
    async (action: unknown) => {
      setBusy(true);
      try {
        await runAction(action, { host, scope, form, source });
      } finally {
        setBusy(false);
      }
    },
    [host, scope, form, source],
  );
  return [run, busy];
}

// Screen scope -------------------------------------------------------------------------------------

export class ScreenScopeImpl implements ScreenScope {
  private readonly forms = new Map<string, FormStore>();

  constructor(
    readonly screen: ScreenScope['screen'],
    private readonly setBanner: (b: Banner | null) => void,
  ) {}

  findForm(id: string): FormScope | null {
    return this.forms.get(id) ?? null;
  }

  registerForm(id: string, form: FormStore): () => void {
    this.forms.set(id, form);
    return () => {
      if (this.forms.get(id) === form) this.forms.delete(id);
    };
  }

  unsettledForms(): readonly FormScope[] {
    return [...new Set(this.forms.values())].filter((f) => f.unsettled);
  }

  showBanner(banner: Banner | null): void {
    this.setBanner(banner);
  }
}

export function ScopeProvider({ scope, children }: { scope: ScreenScope; children: ReactNode }) {
  return <ScopeContext.Provider value={scope}>{children}</ScopeContext.Provider>;
}

// Forms --------------------------------------------------------------------------------------------

export interface FieldHandle {
  value(): FormValue | undefined;
  /** Runs the field's declarative rules; `null` when valid. */
  check(): string | null;
  setError(message: string | null): void;
  focus(): void;
  /** A new value from the server (an `ok` result's `values`). */
  set?(value: FormValue): void;
  /** Finishes what the input has under way; `false` when something is not saved. */
  settle?(): Promise<boolean>;
}

/** A form's inputs by `name`, in the order they were registered (document order). */
export class FormStore implements FormScope {
  private readonly fields = new Map<string, FieldHandle>();

  constructor(
    readonly id: string | null,
    private readonly ui: {
      setBusy(b: boolean): void;
      setBanner(b: Banner | null): void;
      reset(): void;
    },
  ) {}

  register(name: string, field: FieldHandle): () => void {
    this.fields.set(name, field);
    return () => {
      if (this.fields.get(name) === field) this.fields.delete(name);
    };
  }

  values(): Record<string, FormValue> {
    const out: Record<string, FormValue> = {};
    for (const [name, f] of this.fields) {
      const v = f.value();
      if (v !== undefined) out[name] = v;
    }
    return out;
  }

  validate(): boolean {
    let first: FieldHandle | null = null;
    for (const f of this.fields.values()) {
      const error = f.check();
      f.setError(error);
      if (error !== null && first === null) first = f;
    }
    first?.focus();
    return first === null;
  }

  clearErrors(): void {
    for (const f of this.fields.values()) f.setError(null);
  }

  showFieldErrors(errors: Readonly<Record<string, string>>): string[] {
    const unmatched: string[] = [];
    let first: FieldHandle | null = null;
    for (const [name, message] of Object.entries(errors)) {
      const f = this.fields.get(name);
      if (f) {
        f.setError(message);
        first ??= f;
      } else {
        unmatched.push(message);
      }
    }
    first?.focus();
    return unmatched;
  }

  setValues(values: Readonly<Record<string, FormValue>>): void {
    for (const [name, v] of Object.entries(values)) this.fields.get(name)?.set?.(v);
  }

  get unsettled(): boolean {
    return [...this.fields.values()].some((f) => f.settle !== undefined);
  }

  async settle(): Promise<boolean> {
    const waits = [...this.fields.values()].map((f) => f.settle?.() ?? Promise.resolve(true));
    return (await Promise.all(waits)).every(Boolean);
  }

  setBusy(busy: boolean): void {
    this.ui.setBusy(busy);
  }

  showBanner(banner: Banner | null): void {
    this.ui.setBanner(banner);
  }

  reset(): void {
    this.ui.reset();
  }
}

/** Provides a form scope to its inputs and registers it with the screen under its `id`. */
export function useFormStore(id: string | null): {
  store: FormStore;
  busy: boolean;
  banner: Banner | null;
  /** Bumped by `reset()`: the form's inputs remount with the document's values. */
  generation: number;
} {
  const scope = useScope();
  const [busy, setBusy] = useState(false);
  const [banner, setBanner] = useState<Banner | null>(null);
  const [generation, setGeneration] = useState(0);
  const store = useMemo(
    () =>
      new FormStore(id, {
        setBusy,
        setBanner,
        reset: () => {
          setGeneration((g) => g + 1);
        },
      }),
    [id],
  );
  useEffect(() => {
    if (id !== null && scope instanceof ScreenScopeImpl) return scope.registerForm(id, store);
    return undefined;
  }, [id, scope, store]);
  return { store, busy, banner, generation };
}

export function FormProvider({
  store,
  busy,
  marksOptional = false,
  children,
}: {
  store: FormStore;
  busy: boolean;
  /** The form has an input that is required, so those that are not say so. */
  marksOptional?: boolean;
  children: ReactNode;
}) {
  return (
    <FormContext.Provider value={store}>
      <FormBusyContext.Provider value={busy}>
        <MarksOptionalContext.Provider value={marksOptional}>
          {children}
        </MarksOptionalContext.Provider>
      </FormBusyContext.Provider>
    </FormContext.Provider>
  );
}

/** Whether the enclosing form marks what is optional. Without a required input (a filter) nothing is. */
export function useFormMarksOptional(): boolean {
  return useContext(MarksOptionalContext);
}

/** Whether the enclosing form is submitting. */
export function useFormBusy(): boolean {
  return useContext(FormBusyContext);
}

/**
 * One form input: its value, its error, and its registration with the enclosing form under `name`.
 * `check` runs the declarative rules on submit.
 */
export function useField<T extends FormValue>(
  name: string,
  initial: T,
  check: (value: T) => string | null = () => null,
): {
  value: T;
  setValue: (v: T) => void;
  error: string | null;
  setError: (e: string | null) => void;
  /** Ref callback for the element that takes focus when the field has an error. */
  bindInput: (el: HTMLElement | null) => void;
} {
  const form = useForm();
  const [value, setValue] = useState<T>(initial);
  const [error, setError] = useState<string | null>(null);
  // A refetched document with a new value for this input shows it.
  const [seen, setSeen] = useState(initial);
  if (JSON.stringify(seen) !== JSON.stringify(initial)) {
    setSeen(initial);
    setValue(initial);
    setError(null);
  }
  const input = useRef<HTMLElement | null>(null);
  const bindInput = useCallback((el: HTMLElement | null) => {
    input.current = el;
  }, []);
  const latest = useRef({ value, check });
  useLayoutEffect(() => {
    latest.current = { value, check };
  });
  useEffect(() => {
    if (!form || name === '') return undefined;
    return form.register(name, {
      value: () => latest.current.value,
      check: () => latest.current.check(latest.current.value),
      setError,
      focus: () => input.current?.focus(),
      set: (v) => {
        // The next submission may come before React draws: it must already send this.
        latest.current = { ...latest.current, value: v as T };
        setValue(v as T);
      },
    });
  }, [form, name]);
  return {
    value,
    setValue: (v: T) => {
      setValue(v);
      setError(null);
    },
    error,
    setError,
    bindInput,
  };
}
