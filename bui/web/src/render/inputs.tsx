/**
 * Inputs (bui/docs/server-driven-ui.md §4.2, §5): `text_field`, `text_area`, `choice`, `toggle`,
 * `stepper`, `hidden`. Each registers with its form under `name`; the declarative rules run on submit,
 * the server's answer is authoritative.
 */
import { useId } from 'react';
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
import { checkChoice, checkStepper, checkText } from '../protocol/validate';
import { enumOr, num, str, type ComponentOf, type FormValue } from '../protocol/types';
import { useField } from './context';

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
      {error !== null && <FieldError id={`${id}-error`}>{error}</FieldError>}
    </>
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
  const { value, setValue, error, bindInput } = useField<string>(
    str(node.name),
    str(node.value),
    (v) => checkText(node, label, v),
  );
  const keyboard = enumOr(node.keyboard, ['text', 'email', 'url', 'number'] as const, 'text');
  const autocap =
    AUTOCAP[
      enumOr(
        node.autocapitalise,
        ['none', 'words', 'sentences', 'characters'] as const,
        'sentences',
      )
    ];
  const common = {
    id,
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
      <FieldLabel htmlFor={id}>{label}</FieldLabel>
      {node.type === 'text_area' ? (
        <Textarea
          {...common}
          ref={bindInput}
          rows={typeof node.lines === 'number' ? node.lines : 4}
          onChange={(e) => {
            setValue(e.target.value);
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
            setValue(e.target.value);
          }}
        />
      )}
      <Described id={id} help={node.help} error={error} />
    </Field>
  );
}

export function ChoiceNode({ node }: { node: ComponentOf<'choice'> }) {
  const id = useId();
  const label = str(node.label);
  const options = Array.isArray(node.options) ? node.options : [];
  const initial = typeof node.value === 'string' ? node.value : '';
  const { value, setValue, error, bindInput } = useField<string>(str(node.name), initial, (v) =>
    checkChoice(node.required === true, label, options, v === '' ? null : v),
  );
  const style = enumOr(node.style, ['segmented', 'list', 'menu'] as const, 'list');
  const disabled = node.disabled === true;
  let control: React.ReactNode;
  if (style === 'segmented') {
    control = (
      <ToggleGroup
        type="single"
        variant="outline"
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
          <ToggleGroupItem key={o.value} value={o.value} className="flex-1">
            {o.label}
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
      >
        {options.map((o) => (
          <FieldLabel key={o.value} htmlFor={`${id}-${o.value}`}>
            <Field orientation="horizontal">
              <FieldContent>
                <span className="font-medium">{o.label}</span>
                {typeof o.detail === 'string' && <FieldDescription>{o.detail}</FieldDescription>}
              </FieldContent>
              <RadioGroupItem value={o.value} id={`${id}-${o.value}`} />
            </Field>
          </FieldLabel>
        ))}
      </RadioGroup>
    );
  }
  return (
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
}

export function ToggleNode({ node }: { node: ComponentOf<'toggle'> }) {
  const id = useId();
  const { value, setValue, bindInput } = useField<boolean>(str(node.name), node.value === true);
  return (
    <Field orientation="horizontal" data-disabled={node.disabled === true ? true : undefined}>
      <FieldLabel htmlFor={id} className="flex-1">
        {str(node.label)}
      </FieldLabel>
      <Switch
        id={id}
        checked={value}
        disabled={node.disabled === true}
        onCheckedChange={setValue}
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
          variant="outline"
          size="icon"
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
          variant="outline"
          size="icon"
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
