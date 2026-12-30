/** The form of a block of the app's own, in a dialog over the text. */
import { useId, useState } from 'react';
import { Button } from '../components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '../components/ui/dialog';
import { Field, FieldDescription, FieldError, FieldLabel } from '../components/ui/field';
import { Input } from '../components/ui/input';
import { Textarea } from '../components/ui/textarea';
import { isObject, str } from '../protocol/types';
import { codePointLength } from '../protocol/validate';
import { canonicalData } from './markdown';
import { RichTextEditor } from './rich-text-editor';
import type { BlockData, EditorBlock, EditorField } from './types';

function shown(field: EditorField, value: unknown): string {
  if (field.kind === 'list') return Array.isArray(value) ? value.map(str).join('\n') : '';
  if (field.kind === 'component') return isObject(value) ? JSON.stringify(value, null, 2) : '';
  return str(value);
}

/** What a field's text stands for, or what is wrong with it. */
export function readField(
  field: EditorField,
  text: string,
): { readonly value: unknown } | { readonly error: string } {
  const max = field.max_len;
  const tooLong = (s: string) => typeof max === 'number' && codePointLength(s) > max;
  if (field.kind === 'list') {
    const items = text
      .split(/[\n,]/)
      .map((t) => t.trim())
      .filter(Boolean);
    if (field.required && items.length === 0) return { error: 'Add at least one.' };
    if (typeof field.max_items === 'number' && items.length > field.max_items)
      return { error: `Add at most ${field.max_items}.` };
    if (items.some(tooLong)) return { error: `Use at most ${max} characters for each.` };
    return { value: items };
  }
  const value =
    field.kind === 'markdown' || field.kind === 'long_text' ? text.trimEnd() : text.trim();
  if (field.required && value === '') return { error: `${field.label} is required.` };
  if (tooLong(value)) return { error: `Use at most ${max} characters.` };
  if (field.kind === 'component' && value !== '') {
    try {
      const json: unknown = JSON.parse(value);
      if (isObject(json) && typeof json.type === 'string') return { value: json };
      return { error: 'A component is an object with a "type".' };
    } catch (e) {
      return { error: `This is not JSON: ${e instanceof Error ? e.message : ''}` };
    }
  }
  return { value };
}

export function BlockForm({
  block,
  data,
  isNew,
  onSave,
  onClose,
}: {
  block: EditorBlock;
  data: BlockData;
  isNew: boolean;
  onSave: (data: BlockData) => void;
  onClose: () => void;
}) {
  const id = useId();
  const [values, setValues] = useState<Record<string, string>>(() =>
    Object.fromEntries(block.fields.map((f) => [f.name, shown(f, data[f.name])])),
  );
  const [errors, setErrors] = useState<Record<string, string>>({});
  const save = () => {
    const wrong: Record<string, string> = {};
    // Fields this client was not told about stay as they are.
    const next: Record<string, unknown> = { ...data };
    for (const f of block.fields) {
      const r = readField(f, values[f.name] ?? '');
      if ('error' in r) wrong[f.name] = r.error;
      else next[f.name] = r.value;
    }
    setErrors(wrong);
    const first = block.fields.find((f) => f.name in wrong);
    if (first) document.getElementById(`${id}-${first.name}`)?.focus();
    else onSave(canonicalData(next));
  };
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <DialogContent className="max-h-[90svh] overflow-y-auto *:min-w-0 sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>{isNew ? `Add ${block.label.toLowerCase()}` : block.label}</DialogTitle>
          <DialogDescription className={block.description ? undefined : 'sr-only'}>
            {block.description ?? 'Fill in the block.'}
          </DialogDescription>
        </DialogHeader>
        <form
          noValidate
          className="grid gap-4 *:min-w-0 sm:grid-cols-2"
          onSubmit={(e) => {
            // The dialog is drawn elsewhere, but React would tell the screen's own form too.
            e.preventDefault();
            e.stopPropagation();
            save();
          }}
        >
          {block.fields.map((f, i) => {
            const fieldId = `${id}-${f.name}`;
            const error = errors[f.name];
            const common = {
              id: fieldId,
              value: values[f.name] ?? '',
              placeholder: f.placeholder ?? undefined,
              'aria-invalid': error !== undefined || undefined,
              'aria-describedby': error !== undefined ? `${fieldId}-error` : undefined,
            };
            const set = (v: string) => {
              setValues((all) => ({ ...all, [f.name]: v }));
            };
            // One line of text takes half the width, except the first: the block's title.
            const wide = i === 0 || (f.kind !== 'text' && f.kind !== undefined);
            return (
              <Field
                key={f.name}
                data-invalid={error !== undefined || undefined}
                className={wide ? 'sm:col-span-2' : undefined}
              >
                <FieldLabel htmlFor={fieldId}>{f.label}</FieldLabel>
                {f.kind === 'markdown' ? (
                  <RichTextEditor
                    id={fieldId}
                    label={f.label}
                    value={common.value}
                    onChange={set}
                    placeholder={common.placeholder}
                    invalid={error !== undefined}
                    lines={5}
                  />
                ) : f.kind === 'text' || f.kind === undefined ? (
                  <Input
                    {...common}
                    onChange={(e) => {
                      set(e.target.value);
                    }}
                  />
                ) : (
                  <Textarea
                    {...common}
                    rows={f.kind === 'component' ? 12 : 5}
                    spellCheck={f.kind !== 'component'}
                    className={f.kind === 'component' ? 'font-mono text-xs' : undefined}
                    onChange={(e) => {
                      set(e.target.value);
                    }}
                  />
                )}
                {f.help && <FieldDescription>{f.help}</FieldDescription>}
                {error !== undefined && <FieldError id={`${fieldId}-error`}>{error}</FieldError>}
              </Field>
            );
          })}
          <DialogFooter className="sm:col-span-2">
            <Button type="button" variant="secondary" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit">{isNew ? 'Add' : 'Done'}</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
