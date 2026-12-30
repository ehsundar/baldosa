/**
 * Inputs (bui/docs/server-driven-ui.md §4.2, §5): `text_field`, `text_area`, `choice`, `toggle`,
 * `stepper`, `hidden`. Each registers with its form under `name`; the declarative rules run on submit,
 * the server's answer is authoritative.
 */
import { useId, useRef, type ReactNode } from 'react';
import { BuiIcon } from './icons';
import { Button } from '../components/ui/button';
import {
  Field,
  FieldContent,
  FieldDescription,
  FieldError,
  FieldLabel,
} from '../components/ui/field';
import { Input } from '../components/ui/input';
import { RadioGroup, RadioGroupItem } from '../components/ui/radio-group';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '../components/ui/select';
import { Switch } from '../components/ui/switch';
import { Textarea } from '../components/ui/textarea';
import { ToggleGroup, ToggleGroupItem } from '../components/ui/toggle-group';
import { checkChoice, checkStepper, checkText, codePointLength } from '../protocol/validate';
import { enumOr, isObject, num, str, type ComponentOf, type FormValue } from '../protocol/types';
import { useAction, useField, useForm, useFormMarksOptional } from './context';
import { Square } from './pictures';
import { afterPress } from './press';

const AUTOCAP = {
  none: 'off',
  words: 'words',
  sentences: 'sentences',
  characters: 'characters',
} as const;

function Described({
  id,
  help,
  error,
}: {
  id: string;
  help: string | null | undefined;
  error: string | null;
}) {
  return (
    <>
      {typeof help === 'string' && <FieldDescription id={`${id}-help`}>{help}</FieldDescription>}
      {error !== null && (
        <FieldError id={`${id}-error`} className="flex items-start gap-2">
          <BuiIcon icon="warning" className="size-4.5 shrink-0" aria-hidden="true" />
          {error}
        </FieldError>
      )}
    </>
  );
}

/** Up to here a person writes for the count ("Name"); a link or a text never comes near its cap. */
const COUNTED_UP_TO = 120;

function FieldHead({
  id,
  label,
  optional,
  count,
}: {
  id: string;
  label: string;
  optional: boolean;
  /** Characters so far and at most. */
  count: readonly [number, number] | null;
}) {
  return (
    <div className="flex items-baseline justify-between gap-3">
      <FieldLabel htmlFor={id} className="block">
        {label}
        {optional && <span className="font-normal text-muted-foreground"> · optional</span>}
      </FieldLabel>
      {count && (
        <span aria-hidden="true" className="text-[0.8125rem] text-muted-foreground tabular-nums">
          {count[0]} / {count[1]}
        </span>
      )}
    </div>
  );
}

function describedBy(id: string, help: unknown, error: string | null): string | undefined {
  const ids = [typeof help === 'string' ? `${id}-help` : '', error !== null ? `${id}-error` : ''];
  const joined = ids.filter(Boolean).join(' ');
  return joined === '' ? undefined : joined;
}

export function TextInputNode({
  node,
}: {
  node: ComponentOf<'text_field'> | ComponentOf<'text_area'>;
}) {
  const id = useId();
  const label = str(node.label);
  const check = (v: string) => checkText(node, label, v);
  const { value, setValue, error, setError, bindInput } = useField<string>(
    str(node.name),
    str(node.value),
    check,
  );
  const marksOptional = useFormMarksOptional();
  /** Written in since it was last checked: an untouched field is not told off for being empty. */
  const written = useRef(false);
  const write = (v: string) => {
    written.current = true;
    setValue(v);
  };
  /** Checked when the person leaves the field, never while they type. */
  const onBlur = () => {
    if (!written.current) return;
    written.current = false;
    const message = check(value);
    if (message !== null) {
      afterPress(() => {
        // They may be writing again.
        if (!written.current) setError(message);
      });
    }
  };
  const keyboard = enumOr(node.keyboard, ['text', 'email', 'url', 'number'] as const, 'text');
  const autocap =
    AUTOCAP[
      enumOr(
        node.autocapitalise,
        ['none', 'words', 'sentences', 'characters'] as const,
        'sentences',
      )
    ];
  const cap = node.max_len;
  const counted =
    node.type === 'text_field' &&
    keyboard === 'text' &&
    (autocap === 'words' || autocap === 'sentences') &&
    typeof cap === 'number' &&
    cap <= COUNTED_UP_TO;
  const common = {
    id,
    onBlur,
    name: str(node.name),
    value: value,
    placeholder: node.placeholder ?? undefined,
    disabled: node.disabled === true,
    required: node.required === true,
    autoCapitalize: autocap,
    'aria-invalid': error !== null || undefined,
    'aria-describedby': describedBy(id, node.help, error),
  };
  return (
    <Field
      data-invalid={error !== null ? true : undefined}
      data-disabled={node.disabled === true ? true : undefined}
    >
      <FieldHead
        id={id}
        label={label}
        optional={marksOptional && node.required !== true}
        count={counted ? [codePointLength(value), cap] : null}
      />
      {node.type === 'text_area' ? (
        <Textarea
          {...common}
          ref={bindInput}
          // It grows with the text (`field-sizing`), which leaves `rows` out: the lines are its least height.
          rows={typeof node.lines === 'number' ? node.lines : 4}
          style={{
            minHeight: `calc(${typeof node.lines === 'number' ? node.lines : 4}lh + 1.625rem)`,
          }}
          onChange={(e) => {
            write(e.target.value);
          }}
        />
      ) : (
        <Input
          {...common}
          ref={bindInput}
          type={keyboard === 'email' ? 'email' : keyboard === 'url' ? 'url' : 'text'}
          inputMode={keyboard === 'number' ? 'numeric' : keyboard === 'text' ? undefined : keyboard}
          autoComplete={keyboard === 'email' ? 'email' : undefined}
          onChange={(e) => {
            write(e.target.value);
          }}
        />
      )}
      <Described id={id} help={node.help} error={error} />
    </Field>
  );
}

export function ChoiceNode({
  node,
  shows,
}: {
  node: ComponentOf<'choice'>;
  /** Draws what the chosen option shows (`options[].shows`). */
  shows: (nodes: unknown) => ReactNode;
}) {
  const id = useId();
  const label = str(node.label);
  const options = Array.isArray(node.options) ? node.options : [];
  const initial = typeof node.value === 'string' ? node.value : '';
  const { value, setValue, error, bindInput } = useField<string>(str(node.name), initial, (v) =>
    checkChoice(node.required === true, label, options, v === '' ? null : v),
  );
  const style = enumOr(node.style, ['segmented', 'list', 'menu', 'pictures'] as const, 'list');
  const disabled = node.disabled === true;
  let control: React.ReactNode;
  if (style === 'segmented') {
    control = (
      <ToggleGroup
        type="single"
        variant="choice"
        size="lg"
        spacing={2}
        aria-labelledby={`${id}-label`}
        value={value}
        disabled={disabled}
        onValueChange={(v) => {
          if (v !== '') setValue(v);
        }}
        ref={(el) => {
          bindInput(el?.querySelector('button') ?? null);
        }}
        className="w-full"
      >
        {options.map((o) => (
          <ToggleGroupItem
            key={o.value}
            value={o.value}
            className="flex-1 flex-col gap-0.5 has-[>[data-detail]]:min-h-17"
          >
            {o.label}
            {typeof o.detail === 'string' && (
              <span data-detail="" className="text-small font-normal text-muted-foreground">
                {o.detail}
              </span>
            )}
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
    );
  } else if (style === 'pictures') {
    control = (
      <ToggleGroup
        type="single"
        aria-labelledby={`${id}-label`}
        value={value}
        disabled={disabled}
        onValueChange={(v) => {
          if (v !== '') setValue(v);
        }}
        ref={(el) => {
          bindInput(el?.querySelector('button') ?? null);
        }}
        className="grid w-full grid-cols-3 gap-3.5 p-1.5"
      >
        {options.map((o) => (
          <ToggleGroupItem
            key={o.value}
            value={o.value}
            aria-label={o.label}
            title={o.label}
            className="block h-auto rounded-lg p-0 ring-ring ring-offset-3 ring-offset-background data-[spacing=0]:rounded-lg data-[state=on]:bg-transparent data-[state=on]:ring-3 data-[state=on]:ring-primary"
          >
            <Square url={o.image} />
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
    );
  } else if (style === 'menu') {
    control = (
      <Select value={value} onValueChange={setValue} disabled={disabled}>
        <SelectTrigger
          id={id}
          className="w-full"
          aria-invalid={error !== null || undefined}
          ref={bindInput}
        >
          <SelectValue placeholder="Choose…" />
        </SelectTrigger>
        <SelectContent>
          {options.map((o) => (
            <SelectItem key={o.value} value={o.value}>
              {o.label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    );
  } else {
    control = (
      <RadioGroup
        aria-labelledby={`${id}-label`}
        value={value}
        onValueChange={setValue}
        disabled={disabled}
        ref={(el) => {
          bindInput(el?.querySelector('button') ?? null);
        }}
        className="gap-0 divide-y"
      >
        {options.map((o) => (
          <FieldLabel key={o.value} htmlFor={`${id}-${o.value}`}>
            <Field orientation="horizontal" className="min-h-13.5">
              <RadioGroupItem value={o.value} id={`${id}-${o.value}`} />
              <FieldContent className="gap-0.5">
                <span className="text-body font-normal">{o.label}</span>
                {typeof o.detail === 'string' && <FieldDescription>{o.detail}</FieldDescription>}
              </FieldContent>
            </Field>
          </FieldLabel>
        ))}
      </RadioGroup>
    );
  }
  const chosen = options.find((o) => o.value === value)?.shows ?? [];
  const field = (
    <Field
      data-invalid={error !== null ? true : undefined}
      data-disabled={disabled ? true : undefined}
    >
      <FieldLabel id={`${id}-label`} htmlFor={style === 'menu' ? id : undefined}>
        {label}
      </FieldLabel>
      {control}
      <Described id={id} help={null} error={error} />
    </Field>
  );
  if (chosen.length === 0) return field;
  return (
    <div className="flex flex-col gap-4.5">
      {field}
      {shows(chosen)}
    </div>
  );
}

export function ToggleNode({ node }: { node: ComponentOf<'toggle'> }) {
  const id = useId();
  const name = str(node.name);
  const { value, setValue, bindInput } = useField<boolean>(name, node.value === true);
  const form = useForm();
  const [run] = useAction();
  const change = (on: boolean) => {
    setValue(on);
    if (!isObject(node.on_change)) return;
    // The submission may come before React draws: it must already send this.
    form?.setValues({ [name]: on });
    void run(node.on_change);
  };
  return (
    <Field
      orientation="horizontal"
      className="min-h-11"
      data-disabled={node.disabled === true ? true : undefined}
    >
      <FieldLabel htmlFor={id} className="flex-1 text-body font-normal">
        <span className="flex flex-col">
          {str(node.label)}
          {typeof node.help === 'string' && (
            <span className="text-small text-muted-foreground">{node.help}</span>
          )}
        </span>
      </FieldLabel>
      <Switch
        id={id}
        checked={value}
        disabled={node.disabled === true}
        onCheckedChange={change}
        ref={bindInput}
      />
    </Field>
  );
}

export function StepperNode({ node }: { node: ComponentOf<'stepper'> }) {
  const id = useId();
  const label = str(node.label);
  const min = num(node.min);
  const max = num(node.max);
  const step = typeof node.step === 'number' && node.step > 0 ? node.step : 1;
  const { value, setValue, error, bindInput } = useField<number>(
    str(node.name),
    num(node.value),
    (v) => checkStepper(label, min, max, step, v),
  );
  const disabled = node.disabled === true;
  const set = (v: number) => {
    setValue(Math.min(max, Math.max(min, v)));
  };
  return (
    <Field
      data-invalid={error !== null ? true : undefined}
      data-disabled={disabled ? true : undefined}
    >
      <FieldLabel htmlFor={id}>{label}</FieldLabel>
      <div className="flex items-center gap-2">
        <Button
          type="button"
          variant="secondary"
          size="icon"
          className="size-13"
          aria-label={`Decrease ${label}`}
          disabled={disabled || value - step < min}
          onClick={() => {
            set(value - step);
          }}
        >
          <BuiIcon icon="minus" />
        </Button>
        <Input
          id={id}
          ref={bindInput}
          className="w-24 text-center tabular-nums"
          inputMode="numeric"
          value={String(value)}
          disabled={disabled}
          aria-invalid={error !== null || undefined}
          aria-describedby={describedBy(id, null, error)}
          onChange={(e) => {
            const n = Number.parseInt(e.target.value, 10);
            setValue(Number.isNaN(n) ? min : n);
          }}
        />
        <Button
          type="button"
          variant="secondary"
          size="icon"
          className="size-13"
          aria-label={`Increase ${label}`}
          disabled={disabled || value + step > max}
          onClick={() => {
            set(value + step);
          }}
        >
          <BuiIcon icon="add" />
        </Button>
      </div>
      <Described id={id} help={null} error={error} />
    </Field>
  );
}

export function HiddenNode({ node }: { node: ComponentOf<'hidden'> }) {
  useField<FormValue>(str(node.name), node.value);
  return null;
}
