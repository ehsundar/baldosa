/**
 * Everything clickable shows the pointer cursor, in every app (docs/15-design-system.md). The rule lives
 * once in styles.css (base layer); this test keeps it there and stops the two ways it gets lost:
 * a component saying `cursor-default`, and a click handler on an element that is not a button or link.
 */
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { describe, expect, it } from 'vitest';

const repo = join(__dirname, '..', '..', '..');
const roots = [
  'bui/web/src',
  'baldosa/clients/web/src',
  'finexito/web/src',
  'cms/web/src',
  'admin/web/src',
];

function sources(dir: string): string[] {
  let out: string[] = [];
  let entries: string[];
  try {
    entries = readdirSync(dir);
  } catch {
    return out;
  }
  for (const name of entries) {
    const path = join(dir, name);
    if (name === 'gen' || name === 'node_modules') continue;
    if (statSync(path).isDirectory()) out = out.concat(sources(path));
    else if (name.endsWith('.tsx') && !name.endsWith('.test.tsx')) out.push(path);
  }
  return out;
}

const files = roots.flatMap((r) => sources(join(repo, r)));

/** The opening tags of `tags` in `src` (JSX braces may hold `>`, as in `() =>`). */
function openingTags(src: string, tags: readonly string[]): string[] {
  const found: string[] = [];
  const start = new RegExp(`<(${tags.join('|')})\\b`, 'g');
  for (let m = start.exec(src); m; m = start.exec(src)) {
    let depth = 0;
    let i = m.index;
    for (; i < src.length; i++) {
      const c = src[i];
      if (c === '{') depth++;
      else if (c === '}') depth--;
      else if (c === '>' && depth === 0) break;
    }
    found.push(src.slice(m.index, i + 1));
  }
  return found;
}

describe('pointer cursor', () => {
  it('is set once for every clickable element in the shared styles', () => {
    const css = readFileSync(join(repo, 'bui/web/src/styles.css'), 'utf8');
    expect(css).toMatch(/:where\(\s*button,[\s\S]*?\)\s*\{\s*cursor: pointer;/);
  });

  it('is not overridden with cursor-default anywhere', () => {
    expect(files.length).toBeGreaterThan(20);
    const offenders = files.filter((f) => readFileSync(f, 'utf8').includes('cursor-default'));
    expect(offenders.map((f) => relative(repo, f))).toEqual([]);
  });

  it('is reached: click handlers sit on buttons and links, not on plain elements', () => {
    const plain = ['div', 'span', 'li', 'p', 'section', 'article', 'img', 'td', 'tr'] as const;
    const offenders = files.flatMap((f) =>
      openingTags(readFileSync(f, 'utf8'), plain)
        .filter((tag) => /\bonClick=/.test(tag) && !/\brole=/.test(tag))
        .map((tag) => `${relative(repo, f)}: ${tag.slice(0, 60)}`),
    );
    expect(offenders).toEqual([]);
  });
});
