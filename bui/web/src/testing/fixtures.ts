/**
 * The BUI conformance fixtures (`bui/contracts/bui-fixtures/`, written by the `bui` crate), for the
 * conformance tests and the dev gallery. `index.json` says what each one must show or do.
 */
import type { ActionResult, Screen, Theme } from '../protocol/types';

export interface FixtureInfo {
  readonly name: string;
  readonly file: string;
  readonly kind: 'screen' | 'action_result' | 'theme';
  readonly conforms: boolean;
  readonly description: string;
  /** The BUI version the fixture exercises. */
  readonly since: string;
}

export type Fixture =
  | (FixtureInfo & { readonly kind: 'screen'; readonly doc: Screen })
  | (FixtureInfo & { readonly kind: 'action_result'; readonly doc: ActionResult })
  | (FixtureInfo & { readonly kind: 'theme'; readonly doc: Theme });

const files = import.meta.glob<unknown>('../../../contracts/bui-fixtures/*.json', {
  eager: true,
  import: 'default',
});

function load(): Fixture[] {
  const byFile = new Map<string, unknown>();
  for (const [path, doc] of Object.entries(files)) byFile.set(path.split('/').pop() ?? path, doc);
  const index = byFile.get('index.json') as { fixtures?: FixtureInfo[] } | undefined;
  return (index?.fixtures ?? []).map(
    (info) => ({ ...info, doc: byFile.get(info.file) }) as Fixture,
  );
}

export const FIXTURES: readonly Fixture[] = load();

export function fixture(name: string): Fixture {
  const f = FIXTURES.find((x) => x.name === name);
  if (!f) throw new Error(`no fixture ${name}`);
  return f;
}

export function screenFixture(name: string): Screen {
  const f = fixture(name);
  if (f.kind !== 'screen') throw new Error(`${name} is not a screen`);
  return f.doc;
}
