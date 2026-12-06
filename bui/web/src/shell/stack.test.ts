import { describe, expect, it } from 'vitest';
import type { Screen } from '../protocol/types';
import { canGoBack, dependents, entry, place, visible } from './stack';
import { stripBase, withBase, normaliseBase } from './base-path';
import { activeNavRoute } from './app';

const doc = (route: string, keys: string[] = []): Screen => ({
  bui: '1.0',
  id: route,
  route,
  presentation: 'push',
  ...(keys.length ? { refresh: { keys } } : {}),
});

describe('stack', () => {
  const root = [entry('/', 0, 'page', doc('/'))];

  it('pushes onto the top layer and opens sheets as new layers', () => {
    let s = place(root, '/a', doc('/a'), null, 'push');
    s = place(s, '/sheet', doc('/sheet'), null, 'sheet');
    s = place(s, '/in-sheet', doc('/in-sheet'), null, 'push');
    expect(s.map((e) => [e.route, e.layer, e.kind])).toEqual([
      ['/', 0, 'page'],
      ['/a', 0, 'page'],
      ['/sheet', 1, 'sheet'],
      ['/in-sheet', 1, 'sheet'],
    ]);
    expect(visible(s).map((e) => e.route)).toEqual(['/a', '/in-sheet']);
    expect(canGoBack(s, s[3]!)).toBe(true);
    expect(canGoBack(s, s[2]!)).toBe(false);
  });

  it('replaces the top entry and restarts on root', () => {
    const s = place(place(root, '/a', doc('/a'), null, 'push'), '/b', doc('/b'), null, 'replace');
    expect(s.map((e) => e.route)).toEqual(['/', '/b']);
    expect(place(s, '/c', doc('/c'), null, 'root').map((e) => e.route)).toEqual(['/c']);
  });

  it('finds screens by invalidation key, exactly', () => {
    const s = [
      entry('/w', 0, 'page', doc('/w', ['wallet'])),
      entry('/m', 0, 'page', doc('/m', ['me'])),
    ];
    expect(dependents(s, new Set(['wallet'])).map((e) => e.route)).toEqual(['/w']);
    expect(dependents(s, new Set(['wall']))).toEqual([]);
  });
});

describe('base path', () => {
  it('maps routes to URLs and back', () => {
    const base = normaliseBase('/finexito/');
    expect(base).toBe('/finexito');
    expect(stripBase('/finexito', base)).toBe('/');
    expect(stripBase('/finexito/todos/1', base)).toBe('/todos/1');
    expect(withBase('/', base)).toBe('/finexito/');
    expect(withBase('/todos?x=1', base)).toBe('/finexito/todos?x=1');
    expect(withBase('https://example.org', base)).toBe('https://example.org');
  });
});

describe('nav', () => {
  it('highlights the longest matching item', () => {
    const nav = [
      { label: 'Inbox', route: '/todos' },
      { label: 'New task', route: '/todos/add', opens: 'sheet' as const },
      { label: 'Browse', route: '/todos/browse' },
    ];
    expect(activeNavRoute(nav, '/todos/add')).toBe('/todos');
    expect(activeNavRoute(nav, '/todos')).toBe('/todos');
    expect(activeNavRoute(nav, '/todos/browse?q=x')).toBe('/todos/browse');
    expect(activeNavRoute(nav, '/todos/tasks/3')).toBe('/todos');
    expect(activeNavRoute(nav, '/elsewhere')).toBeNull();
  });
});
