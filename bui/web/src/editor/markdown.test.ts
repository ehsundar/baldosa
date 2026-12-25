import { getSchema } from '@tiptap/core';
import { describe, expect, it } from 'vitest';
import cases from '../../../contracts/editor-markdown.json';
import { canonicalData, markdownParser, toMarkdown, toolsIn } from './markdown';
import { extensions } from './schema';
import { EDITOR_TOOLS, type EditorTool } from './types';

const BLOCKS = ['tags', 'entry'];

/** What a text is saved as after it was opened in an editor with `tools`. */
function through(markdown: string, tools: readonly EditorTool[] = EDITOR_TOOLS, blocks = BLOCKS) {
  const schema = getSchema(extensions({ tools: new Set(tools), hasBlocks: blocks.length > 0 }));
  const doc = markdownParser(schema, blocks).parse(markdown);
  doc.check();
  return toMarkdown(doc);
}

// The server's converter is tested against the same file (`bui_server::markdown`): both columns show the
// same page there.
describe('bui/contracts/editor-markdown.json', () => {
  it.each(cases.map((c) => [c.name, c] as const))('%s', (_name, c) => {
    expect(through(c.markdown)).toBe(c.saved);
    // Opening and saving again changes nothing.
    expect(through(c.saved)).toBe(c.saved);
  });
});

describe('markdown', () => {
  it('keeps the formatting a text has, and makes text of what the editor does not know', () => {
    expect(toolsIn('# A\n\n**b** `c`')).toEqual(new Set(['heading', 'bold', 'code']));
    expect(through('# A **b**\n\n- c', ['bold'], [])).toBe('\\# A **b**\n\n\\- c');
  });

  it('writes block data in one form', () => {
    expect(canonicalData({ b: '', a: [], d: { y: 1, x: null }, c: 'z' })).toEqual({
      c: 'z',
      d: { x: null, y: 1 },
    });
  });

  it('leaves a block that is not an object as code', () => {
    expect(through('```tags\nnot json\n```')).toBe('```tags\nnot json\n```');
  });
});
