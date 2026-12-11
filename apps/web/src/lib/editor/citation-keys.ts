/**
 * The inline citations (`[@key]`, citations.ts) of a body that is only read, each
 * a place the keyboard reaches. Such a body has no caret to put in a citation, so
 * each is drawn as a button of its own: Tab reaches it, and Enter, Space, ArrowDown
 * or a click opens its preview and moves into it
 * (features/library/CitationPreviewHost.svelte). Where the body is written, the
 * caret in a citation opens it and Alt+ArrowDown moves in. Only decorations:
 * nothing of it is in the document. Drawn only while the previews are
 * (`PREVIEWS_ATTRIBUTE`): a shared link, a course or a journal has none, and a
 * button there would open nothing.
 *
 * A citation is read in one run of text of one style, as the preview reads it
 * under the pointer: one written across a change of style is not drawn so.
 */
import { Extension } from '@tiptap/core';
import type { Node as DocNode } from '@tiptap/pm/model';
import { Plugin, PluginKey } from '@tiptap/pm/state';
import { Decoration, DecorationSet } from '@tiptap/pm/view';

import {
  CITATION_ATTRIBUTE,
  findCitations,
  PREVIEWS_ATTRIBUTE,
  PREVIEWS_EVENT,
} from './citations.ts';

/** The marks under which text is no citation: code, and a link's text. */
const NOT_CITING = new Set(['code', 'link']);

const AS_BUTTON = {
  nodeName: 'span',
  class: 'doc-citation',
  tabindex: '0',
  role: 'button',
  'aria-haspopup': 'dialog',
  // The host of the previews tells which is open (CitationPreviewHost.svelte).
  'aria-expanded': 'false',
  [CITATION_ATTRIBUTE]: '',
};

/** The decorations of the citations of `doc`: one over each group of each run of text. */
function citationsOf(doc: DocNode): DecorationSet {
  const found: Decoration[] = [];
  doc.descendants((node, pos) => {
    if (!node.isText) return !node.type.spec.code;
    const text = node.text ?? '';
    if (!text.includes('[@') || node.marks.some((mark) => NOT_CITING.has(mark.type.name))) {
      return false;
    }
    for (const group of findCitations(text)) {
      found.push(Decoration.inline(pos + group.start, pos + group.end, AS_BUTTON));
    }
    return false;
  });
  return DecorationSet.create(doc, found);
}

/** Whether the citations' previews are drawn on the page. */
function previewsDrawn(): boolean {
  return (
    typeof document !== 'undefined' && document.documentElement.hasAttribute(PREVIEWS_ATTRIBUTE)
  );
}

export const CitationKeys = Extension.create({
  name: 'citationKeys',

  addProseMirrorPlugins() {
    const { editor } = this;
    let drawn: { doc: DocNode; set: DecorationSet } | undefined;
    return [
      new Plugin({
        key: new PluginKey('citationKeys'),
        props: {
          decorations: (state) => {
            // A body being written has a caret for it, and a Tab of its own.
            if (editor.isEditable || !previewsDrawn()) return null;
            if (drawn?.doc !== state.doc) drawn = { doc: state.doc, set: citationsOf(state.doc) };
            return drawn.set;
          },
        },
        view: (view) => {
          const redraw = (): void => {
            if (!view.isDestroyed) view.setProps({});
          };
          document.addEventListener(PREVIEWS_EVENT, redraw);
          return {
            destroy: () => {
              document.removeEventListener(PREVIEWS_EVENT, redraw);
            },
          };
        },
      }),
    ];
  },
});
