import { clsx, type ClassValue } from 'clsx';
import { extendTailwindMerge } from 'tailwind-merge';

/** The names that styles.css adds to Tailwind's: without them `text-body` would pass for a colour. */
const twMerge = extendTailwindMerge({
  extend: {
    theme: {
      text: ['moment', 'title', 'body', 'small', 'count'],
      radius: ['tile', 'square', 'field', 'button', 'message', 'card', 'sheet'],
      shadow: ['lit'],
    },
  },
});

/** shadcn's class joiner: later Tailwind classes win over earlier ones. */
export function cn(...inputs: ClassValue[]): string {
  return twMerge(clsx(inputs));
}
