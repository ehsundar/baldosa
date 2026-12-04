/**
 * Class-name helpers, the Lit equivalents of shadcn's `cn()` and `cva()`.
 *
 * `variants()` turns a component's variant table into a function from props to a class string, so
 * markup reads like shadcn: `class=${buttonVariants({ variant: 'outline', size: 'sm' })}`.
 */

/** Joins truthy class names. */
export function cn(...parts: (string | false | null | undefined)[]): string {
  return parts.filter(Boolean).join(' ');
}

type VariantTable = Readonly<Record<string, Readonly<Record<string, string>>>>;

export type VariantProps<T extends VariantTable> = {
  [K in keyof T]?: keyof T[K];
};

/** A tiny `cva`: `base` plus one class per chosen (or default) variant. */
export function variants<T extends VariantTable>(config: {
  base: string;
  variants: T;
  defaults: { [K in keyof T]: keyof T[K] };
}): (props?: VariantProps<T> & { class?: string }) => string {
  return (props = {}) => {
    const out = [config.base];
    for (const key of Object.keys(config.variants) as (keyof T)[]) {
      const chosen = props[key] ?? config.defaults[key];
      const cls = config.variants[key]?.[chosen as string];
      if (cls) out.push(cls);
    }
    return cn(...out, props.class);
  };
}
