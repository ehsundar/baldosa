/**
 * Client-side form validation (bui/docs/server-driven-ui.md §5): only the declarative rules, for
 * instant feedback. The server (`bui::validate`, `Form::check`) is authoritative; messages and
 * order of checks mirror it so users see the same text either way.
 */

export interface TextRules {
  readonly required?: boolean | undefined;
  readonly min_len?: number | null | undefined;
  readonly max_len?: number | null | undefined;
  readonly pattern?: string | null | undefined;
  readonly pattern_message?: string | null | undefined;
}

/** Length in Unicode code points, as on every platform (`[...s].length`). */
export function codePointLength(value: string): number {
  // String iteration yields code points (not UTF-16 units, not grapheme clusters).
  return Array.from(value).length;
}

const patternCache = new Map<string, RegExp | null>();

/**
 * Compiles an anchored BUI pattern. Returns `null` when it is not anchored or does not compile in
 * JavaScript; the client then leaves the check to the server rather than blocking the user.
 */
export function compilePattern(pattern: string): RegExp | null {
  const cached = patternCache.get(pattern);
  if (cached !== undefined) return cached;
  let re: RegExp | null = null;
  const anchored = pattern.length >= 2 && pattern.startsWith('^') && pattern.endsWith('$');
  if (anchored && !pattern.endsWith('\\$')) {
    try {
      // `u`: `.` and classes work on code points, as in Rust `regex`.
      re = new RegExp(pattern, 'u');
    } catch {
      re = null;
    }
  }
  patternCache.set(pattern, re);
  return re;
}

/** What an empty input says. A label that is a question ("What's wrong with it?") is answered. */
function missing(label: string): string {
  return label.endsWith('?') ? 'Please answer this one.' : `${label} is required.`;
}

/** `null` when valid, else the message to show under the input. */
export function checkText(rules: TextRules, label: string, value: string): string | null {
  if (value === '') return rules.required ? missing(label) : null;
  const len = codePointLength(value);
  if (rules.min_len != null && len < rules.min_len) {
    return `${label} must be at least ${rules.min_len} characters.`;
  }
  if (rules.max_len != null && len > rules.max_len) {
    return `${label} must be ${rules.max_len} characters or fewer.`;
  }
  if (rules.pattern != null) {
    const re = compilePattern(rules.pattern);
    if (re && !re.test(value)) {
      return rules.pattern_message ?? `${label} is not in the expected format.`;
    }
  }
  return null;
}

export function checkChoice(
  required: boolean,
  label: string,
  options: readonly { value: string }[],
  value: string | null,
): string | null {
  if (value === null || value === '') return required ? missing(label) : null;
  return options.some((o) => o.value === value) ? null : `Choose one of the options for ${label}.`;
}

export function checkStepper(
  label: string,
  min: number,
  max: number,
  step: number,
  value: number,
): string | null {
  if (!Number.isInteger(value)) return `${label} has the wrong type.`;
  if (value < min || value > max) return `${label} must be between ${min} and ${max}.`;
  if (step > 0 && (value - min) % step !== 0) return `${label} must be in steps of ${step}.`;
  return null;
}
