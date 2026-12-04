/**
 * Inputs (only inside a `form`): `text_field`, `text_area`, `choice`, `toggle`, `stepper`, `hidden`,
 * and `form` itself (docs/12-server-driven-ui.md §4.2, §5).
 *
 * Each input keeps its value as client-local state (§8), validates with the declarative rules
 * (`validate.ts`) and shows its error inline, linked with `aria-describedby`.
 */
import { html, nothing, type PropertyValues, type TemplateResult } from 'lit';
import { live } from 'lit/directives/live.js';
import { BuiElement, emitAction } from '../base';
import type { FormScope } from '../host';
import { renderBanner } from './content';
import { renderChildren } from '../render';
import { checkChoice, checkStepper, checkText } from '../validate';
import { buttonVariants } from '../../ui';
import { enumOr, isObject, type Banner, type ComponentOf, type FormValue } from '../types';

/** The − and + buttons of a stepper. */
const STEP_BUTTON = buttonVariants({ variant: 'outline', size: 'icon' });

let nextId = 0;
const uid = (prefix: string): string => `${prefix}-${++nextId}`;

/** Marker attribute of input elements, so a form can find them in its light DOM. */
export const INPUT_ATTR = 'data-bui-input';

export abstract class InputElement<
  T extends { name: string; label: string },
> extends BuiElement<T> {
  static override properties = {
    ...BuiElement.properties,
    error: { state: true },
  };

  declare error: string | null;
  protected readonly controlId = uid('bui-input');
  protected readonly errorId = uid('bui-error');
  protected readonly helpId = uid('bui-help');

  get inputName(): string {
    return this.node.name;
  }

  override connectedCallback(): void {
    super.connectedCallback();
    this.setAttribute(INPUT_ATTR, '');
  }

  protected override willUpdate(changed: PropertyValues): void {
    if (changed.has('node')) {
      this.error = null;
      this.resetValue();
    }
  }

  protected abstract resetValue(): void;
  /** The value to submit, or `undefined` to omit the name. */
  abstract formValue(): FormValue | undefined;
  /** Client-side check; `null` when valid. */
  abstract check(): string | null;

  setError(message: string | null): void {
    this.error = message;
  }

  focusControl(): void {
    this.querySelector<HTMLElement>(`#${this.controlId}, [data-focus]`)?.focus();
  }

  protected describedBy(help: unknown): string | typeof nothing {
    const ids = [typeof help === 'string' ? this.helpId : '', this.error ? this.errorId : '']
      .filter(Boolean)
      .join(' ');
    return ids === '' ? nothing : ids;
  }

  protected messages(help: unknown): TemplateResult {
    return html`${
      typeof help === 'string'
        ? html`<p class="field-description" id=${this.helpId}>${help}</p>`
        : nothing
    }${this.error ? html`<p class="field-error" id=${this.errorId}>${this.error}</p>` : nothing}`;
  }
}

type TextNode = ComponentOf<'text_field'> | ComponentOf<'text_area'>;

const KEYBOARDS = ['text', 'email', 'url', 'number'] as const;
const CAPITALISE = ['none', 'words', 'sentences', 'characters'] as const;

abstract class TextInput<T extends TextNode> extends InputElement<T> {
  static override properties = {
    ...InputElement.properties,
    value: { state: true },
  };

  declare value: string;

  protected resetValue(): void {
    this.value = typeof this.node.value === 'string' ? this.node.value : '';
  }

  formValue(): FormValue {
    return this.value;
  }

  check(): string | null {
    return checkText(this.node, this.node.label, this.value);
  }

  protected readonly onInput = (e: Event): void => {
    this.value = (e.target as HTMLInputElement | HTMLTextAreaElement).value;
    if (this.error) this.error = null;
  };

  protected common() {
    const n = this.node;
    const keyboard = enumOr(n.keyboard, KEYBOARDS, 'text');
    return {
      keyboard,
      autocapitalize: enumOr(n.autocapitalise, CAPITALISE, 'sentences'),
      inputmode: keyboard === 'number' ? 'numeric' : keyboard === 'text' ? 'text' : keyboard,
    };
  }

  protected label(): TemplateResult {
    return html`<label class="label" for=${this.controlId}
      >${this.node.label}${
        this.node.required ? html`<span class="required" aria-hidden="true"> *</span>` : nothing
      }</label
    >`;
  }
}

export class BuiTextField extends TextInput<ComponentOf<'text_field'>> {
  override render() {
    const n = this.node;
    const c = this.common();
    const type = c.keyboard === 'email' || c.keyboard === 'url' ? c.keyboard : 'text';
    return html`<div class="field">
      ${this.label()}
      <input
        class="input"
        id=${this.controlId}
        name=${n.name}
        type=${type}
        inputmode=${c.inputmode}
        autocapitalize=${c.autocapitalize}
        autocomplete="off"
        spellcheck=${c.keyboard === 'text' ? 'true' : 'false'}
        placeholder=${n.placeholder ?? nothing}
        .value=${live(this.value)}
        ?disabled=${n.disabled === true}
        aria-required=${n.required ? 'true' : nothing}
        aria-invalid=${this.error ? 'true' : nothing}
        aria-describedby=${this.describedBy(n.help)}
        @input=${this.onInput}
      />
      ${this.messages(n.help)}
    </div>`;
  }
}

export class BuiTextArea extends TextInput<ComponentOf<'text_area'>> {
  override render() {
    const n = this.node;
    const c = this.common();
    return html`<div class="field">
      ${this.label()}
      <textarea
        class="input"
        id=${this.controlId}
        name=${n.name}
        rows=${typeof n.lines === 'number' && n.lines > 0 ? n.lines : 3}
        inputmode=${c.inputmode}
        autocapitalize=${c.autocapitalize}
        placeholder=${n.placeholder ?? nothing}
        .value=${live(this.value)}
        ?disabled=${n.disabled === true}
        aria-required=${n.required ? 'true' : nothing}
        aria-invalid=${this.error ? 'true' : nothing}
        aria-describedby=${this.describedBy(n.help)}
        @input=${this.onInput}
      ></textarea>
      ${this.messages(n.help)}
    </div>`;
  }
}

export class BuiChoice extends InputElement<ComponentOf<'choice'>> {
  static override properties = {
    ...InputElement.properties,
    value: { state: true },
  };

  declare value: string | null;
  private readonly legendId = uid('bui-legend');

  protected resetValue(): void {
    this.value = typeof this.node.value === 'string' ? this.node.value : null;
  }

  formValue(): FormValue | undefined {
    return this.value ?? undefined;
  }

  check(): string | null {
    return checkChoice(this.node.required === true, this.node.label, this.node.options, this.value);
  }

  private select(value: string): void {
    this.value = value;
    if (this.error) this.error = null;
  }

  override render() {
    const n = this.node;
    const style = enumOr(n.style, ['segmented', 'list', 'menu'] as const, 'list');
    const options = Array.isArray(n.options) ? n.options : [];
    const disabled = n.disabled === true;
    if (style === 'menu') {
      return html`<div class="field">
        <label class="label" for=${this.controlId}>${n.label}</label>
        <select
          class="input"
          id=${this.controlId}
          name=${n.name}
          ?disabled=${disabled}
          aria-required=${n.required ? 'true' : nothing}
          aria-invalid=${this.error ? 'true' : nothing}
          aria-describedby=${this.describedBy(null)}
          @change=${(e: Event) => {
            this.select((e.target as HTMLSelectElement).value);
          }}
        >
          ${this.value === null ? html`<option value="" selected disabled>Choose…</option>` : nothing}
          ${options.map(
            (o) =>
              html`<option value=${o.value} ?selected=${o.value === this.value}>
                ${o.label}${typeof o.detail === 'string' ? ` · ${o.detail}` : ''}
              </option>`,
          )}
        </select>
        ${this.messages(null)}
      </div>`;
    }
    return html`<fieldset
      class="field choice choice-${style} ${style === 'segmented' ? 'segmented' : ''}"
      ?disabled=${disabled}
      aria-describedby=${this.describedBy(null)}
    >
      <legend id=${this.legendId}>${n.label}</legend>
      <div
        class="options"
        role="radiogroup"
        aria-labelledby=${this.legendId}
        aria-required=${n.required ? 'true' : nothing}
        aria-invalid=${this.error ? 'true' : nothing}
      >
        ${options.map((o, i) => {
          const id = `${this.controlId}-${i}`;
          return html`<label class="option" for=${id}>
            <input
              type="radio"
              id=${id}
              name=${this.controlId}
              value=${o.value}
              .checked=${live(o.value === this.value)}
              ?data-focus=${i === 0}
              ?disabled=${disabled}
              @change=${() => {
                this.select(o.value);
              }}
            />
            <span class="option-label">${o.label}</span>
            ${typeof o.detail === 'string' ? html`<span class="option-detail">${o.detail}</span>` : nothing}
          </label>`;
        })}
      </div>
      ${this.messages(null)}
    </fieldset>`;
  }
}

export class BuiToggle extends InputElement<ComponentOf<'toggle'>> {
  static override properties = {
    ...InputElement.properties,
    value: { state: true },
  };

  declare value: boolean;

  protected resetValue(): void {
    this.value = this.node.value === true;
  }

  formValue(): FormValue {
    return this.value;
  }

  check(): string | null {
    return null;
  }

  override render() {
    const n = this.node;
    return html`<div class="field toggle">
      <label class="label" for=${this.controlId}>${n.label}</label>
      <input
        class="switch"
        id=${this.controlId}
        type="checkbox"
        role="switch"
        name=${n.name}
        .checked=${live(this.value)}
        aria-checked=${this.value ? 'true' : 'false'}
        ?disabled=${n.disabled === true}
        @change=${(e: Event) => {
          this.value = (e.target as HTMLInputElement).checked;
        }}
      />
    </div>`;
  }
}

export class BuiStepper extends InputElement<ComponentOf<'stepper'>> {
  static override properties = {
    ...InputElement.properties,
    value: { state: true },
  };

  declare value: number;

  private get step(): number {
    const s = this.node.step;
    return typeof s === 'number' && Number.isInteger(s) && s > 0 ? s : 1;
  }

  protected resetValue(): void {
    this.value = Number.isInteger(this.node.value) ? this.node.value : this.node.min;
  }

  formValue(): FormValue {
    return this.value;
  }

  check(): string | null {
    return checkStepper(this.node.label, this.node.min, this.node.max, this.step, this.value);
  }

  private set(v: number): void {
    this.value = Math.min(this.node.max, Math.max(this.node.min, v));
    if (this.error) this.error = null;
  }

  override render() {
    const n = this.node;
    const disabled = n.disabled === true;
    return html`<div class="field stepper">
      <label class="label" for=${this.controlId}>${n.label}</label>
      <div class="stepper-controls">
        <button
          type="button"
          class=${STEP_BUTTON}
          aria-label=${`Decrease ${n.label}`}
          ?disabled=${disabled || this.value <= n.min}
          @click=${() => {
            this.set(this.value - this.step);
          }}
        >
          −
        </button>
        <input
          class="input"
          id=${this.controlId}
          type="number"
          inputmode="numeric"
          name=${n.name}
          min=${n.min}
          max=${n.max}
          step=${this.step}
          .value=${live(String(this.value))}
          ?disabled=${disabled}
          aria-invalid=${this.error ? 'true' : nothing}
          aria-describedby=${this.describedBy(null)}
          @change=${(e: Event) => {
            const v = Number((e.target as HTMLInputElement).value);
            if (Number.isInteger(v)) this.set(v);
            else this.requestUpdate();
          }}
        />
        <button
          type="button"
          class=${STEP_BUTTON}
          aria-label=${`Increase ${n.label}`}
          ?disabled=${disabled || this.value >= n.max}
          @click=${() => {
            this.set(this.value + this.step);
          }}
        >
          +
        </button>
      </div>
      ${this.messages(null)}
    </div>`;
  }
}

export class BuiHidden extends InputElement<ComponentOf<'hidden'> & { label: string }> {
  protected resetValue(): void {
    // The value is the node's; nothing to keep.
  }

  formValue(): FormValue {
    return this.node.value;
  }

  check(): string | null {
    return null;
  }

  override render() {
    return nothing;
  }
}

/** The input elements of `form` (not those of a nested form). */
function inputsOf(form: BuiForm): InputElement<{ name: string; label: string }>[] {
  return [...form.querySelectorAll<HTMLElement>(`[${INPUT_ATTR}]`)].filter(
    (el): el is InputElement<{ name: string; label: string }> =>
      el instanceof InputElement && el.closest('bui-form') === form,
  );
}

export class BuiForm extends BuiElement<ComponentOf<'form'>> implements FormScope {
  static override properties = {
    ...BuiElement.properties,
    banner: { state: true },
    busy: { state: true },
  };

  declare banner: Banner | null;
  declare busy: boolean;

  constructor() {
    super();
    this.banner = null;
    this.busy = false;
  }

  get formId(): string {
    return this.node.id;
  }

  validate(): boolean {
    let first: InputElement<{ name: string; label: string }> | null = null;
    for (const input of inputsOf(this)) {
      const message = input.check();
      input.setError(message);
      if (message && !first) first = input;
    }
    if (first) {
      const target = first;
      void target.updateComplete.then(() => {
        target.focusControl();
      });
      return false;
    }
    return true;
  }

  values(): Record<string, FormValue> {
    const out: Record<string, FormValue> = {};
    for (const input of inputsOf(this)) {
      const v = input.formValue();
      if (v !== undefined) out[input.inputName] = v;
    }
    return out;
  }

  showFieldErrors(errors: Readonly<Record<string, string>>): string[] {
    const inputs = inputsOf(this).filter((i) => !(i instanceof BuiHidden));
    const unmatched: string[] = [];
    let first: InputElement<{ name: string; label: string }> | null = null;
    for (const [name, message] of Object.entries(errors)) {
      const input = inputs.find((i) => i.inputName === name);
      if (input) {
        input.setError(message);
        first ??= input;
      } else {
        unmatched.push(message);
      }
    }
    // Focus moves to the first errored field in document order (§5).
    const target = inputs.find((i) => i.error) ?? first;
    if (target) {
      void target.updateComplete.then(() => {
        target.focusControl();
      });
    }
    return unmatched;
  }

  clearErrors(): void {
    for (const input of inputsOf(this)) input.setError(null);
    this.banner = null;
  }

  setBusy(busy: boolean): void {
    this.busy = busy;
  }

  setBanner(banner: Banner | null): void {
    this.banner = banner;
    if (banner) {
      void this.updateComplete.then(() => {
        this.querySelector('.form-banner')?.scrollIntoView({ block: 'nearest' });
      });
    }
  }

  private readonly onKeydown = (e: KeyboardEvent): void => {
    // Implicit submission: Return in a single-line field runs `form.submit` (§4.2).
    const target = e.target as HTMLElement;
    if (e.key !== 'Enter' || !(target instanceof HTMLInputElement)) return;
    if (['checkbox', 'radio', 'button'].includes(target.type)) return;
    e.preventDefault();
    if (isObject(this.node.submit) && !this.busy) void emitAction(target, this.node.submit);
  };

  override render() {
    return html`<form
      class="form"
      novalidate
      aria-busy=${this.busy ? 'true' : 'false'}
      @submit=${(e: Event) => {
        e.preventDefault();
      }}
      @keydown=${this.onKeydown}
    >
      ${
        this.banner
          ? html`<div class="form-banner">
              ${renderBanner(this.banner as unknown as Record<string, unknown>, this.ctx)}
            </div>`
          : nothing
      }
      ${renderChildren(this.node.children, this.ctx)}
    </form>`;
  }
}
