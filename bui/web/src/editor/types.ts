/**
 * The editor's vocabulary: what an app may offer in it. The same shapes as the `editor` island's props
 * (bui/docs/editor.md), so a server's document and a React app configure it alike.
 */
import type { EditorBlock, EditorField, EditorTool } from '../gen/bui';

export type { EditorBlock, EditorField, EditorTool };

/** What a block of the app's own holds: its fields by name. */
export type BlockData = Readonly<Record<string, unknown>>;

/** Every tool, in the toolbar's order. */
export const EDITOR_TOOLS = [
  'heading',
  'bold',
  'italic',
  'strike',
  'code',
  'link',
  'bullet_list',
  'ordered_list',
  'quote',
  'code_block',
  'image',
  'divider',
] as const satisfies readonly EditorTool[];

/** The tools this client knows among `tools`; every tool when there are none. */
export function knownTools(tools: readonly string[] | null | undefined): EditorTool[] {
  const known = (tools ?? []).filter((t): t is EditorTool =>
    (EDITOR_TOOLS as readonly string[]).includes(t),
  );
  return known.length > 0 ? [...new Set(known)] : [...EDITOR_TOOLS];
}

/** Tools for a short comment or a description: no pictures, no rules, no headings. */
export const COMPACT_TOOLS: readonly EditorTool[] = [
  'bold',
  'italic',
  'strike',
  'code',
  'link',
  'bullet_list',
  'ordered_list',
  'quote',
];
