/**
 * A screen's `document` (BUI 1.3, bui/docs/server-driven-ui.md §4.1): while such a screen is shown,
 * `<html>` carries `data-bui-document` (the paper) and `data-bui-look`, which styles.css uses to print
 * only the document (no shell, light colours, A4 margins) and, for `look: paper`, to draw it as the
 * sheet on screen. While printing, the page title becomes the `file_name`, which browsers offer as
 * the name of a saved PDF.
 */
import { useEffect } from 'react';
import { isObject } from '../protocol/types';

export interface ScreenDocument {
  readonly paper: 'a4';
  readonly look: 'screen' | 'paper';
  readonly fileName: string | null;
}

/** The screen's `document`, or `null` when it has none (or one this client cannot print). */
export function screenDocument(raw: unknown): ScreenDocument | null {
  if (!isObject(raw) || raw.paper !== 'a4') return null;
  const name = typeof raw.file_name === 'string' ? raw.file_name.trim() : '';
  return {
    paper: 'a4',
    look: raw.look === 'paper' ? 'paper' : 'screen',
    fileName: name === '' ? null : name,
  };
}

/** The document shown last owns `<html>`'s attributes; an older one unmounting leaves them alone. */
let owner: symbol | null = null;

/** Applies `doc` to the page while mounted (nothing when `null`). */
export function useScreenDocument(doc: ScreenDocument | null): void {
  const paper = doc?.paper ?? null;
  const look = doc?.look ?? null;
  const fileName = doc?.fileName ?? null;
  useEffect(() => {
    if (paper === null || look === null) return undefined;
    const me = Symbol('document');
    owner = me;
    const html = document.documentElement;
    html.dataset.buiDocument = paper;
    html.dataset.buiLook = look;
    let saved: string | null = null;
    const before = () => {
      if (fileName === null || owner !== me) return;
      saved = document.title;
      document.title = fileName;
    };
    const after = () => {
      if (saved !== null) document.title = saved;
      saved = null;
    };
    window.addEventListener('beforeprint', before);
    window.addEventListener('afterprint', after);
    return () => {
      window.removeEventListener('beforeprint', before);
      window.removeEventListener('afterprint', after);
      after();
      if (owner === me) {
        owner = null;
        delete html.dataset.buiDocument;
        delete html.dataset.buiLook;
      }
    };
  }, [paper, look, fileName]);
}
