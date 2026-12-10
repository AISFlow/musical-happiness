/**
 * A transclusion in a body: a card, a page or a unit of the workspace shown
 * whole, or the part of it below one of its headings, as wide as the page
 * (`schema.ts`). The document holds the identifier and the heading's words
 * and nothing else: the title and what is shown are read where it is shown,
 * for whoever reads, as a reference's title is (reference.ts), so that a
 * renamed page shows under its new name, and a reader who may not see it is
 * shown that it cannot be seen, without its title or which heading.
 *
 * This module draws only the place of one, in the editor (a node view);
 * where a body is only read, transclusion-read.ts draws it, with nothing of
 * the editor. What is drawn into the place comes from
 * `TransclusionHost.mount`, which the app gives.
 *
 * A transclusion stands where a board view does: in the document and in
 * what a toggle hides. It is written in the body of a card, a page or a unit;
 * the server refuses one in a comment and keeps one in a diary's entry as it
 * keeps a reference there, but the editor of either is given no host
 * (`allowed: false`): it offers none, makes none of what is pasted, and draws
 * one it holds as what cannot be seen. In the editor the place is reached
 * with the arrow keys, which select the block, and its frame is the block's
 * to press, select and drag; what is drawn inside is its own.
 */
import { mergeAttributes, Node } from '@tiptap/core';
import type { Node as ProseMirrorNode, Slice } from '@tiptap/pm/model';
import { NodeSelection, Plugin, type EditorState, type Transaction } from '@tiptap/pm/state';

import { boardViewPlace, HOLDERS } from './board-view-place.ts';
import type { SuggestionRenderer } from './extensions.ts';
import {
  drawTransclusion,
  HEADING_ATTRIBUTE,
  TARGET_ID_ATTRIBUTE,
  targetOf,
  TRANSCLUSION_ATTRIBUTE,
  type TranscludedTarget,
  type TransclusionHost,
} from './transclusion-read.ts';
import { isBlockId, MAX_TRANSCLUSIONS } from './schema-rules.ts';
import { fromShared } from './shared-place.ts';
import { DOCUMENT_ONLY } from './table.ts';
import { transclusionSuggestion } from './transclusion-suggest.ts';

import './transclusion.css';

export const TRANSCLUSION = 'transclusion';

/** How many transclusions `doc` holds, wherever they stand (document or toggles). */
export function transclusionCount(doc: ProseMirrorNode): number {
  let count = 0;
  doc.descendants((node) => {
    if (node.type.name === TRANSCLUSION) count += 1;
    return !node.isTextblock;
  });
  return count;
}

/** Whether a step of `tr` brings a transclusion in. */
function bringsTransclusion(tr: Transaction): boolean {
  return tr.steps.some((step) => {
    const { slice } = step as { slice?: Slice };
    let found = false;
    slice?.content.descendants((node) => {
      if (node.type.name === TRANSCLUSION) found = true;
      return !found && !node.isTextblock;
    });
    return found;
  });
}

/**
 * No change of the reader's takes a body past `MAX_TRANSCLUSIONS` (one past it
 * already is the server's to refuse); another's, or the shared undo, is the
 * shared document's.
 */
const withinTransclusions = (): Plugin =>
  new Plugin({
    filterTransaction(tr: Transaction, state: EditorState) {
      if (!tr.docChanged || fromShared(tr) || !bringsTransclusion(tr)) return true;
      const count = transclusionCount(tr.doc);
      return count <= MAX_TRANSCLUSIONS || count <= transclusionCount(state.doc);
    },
  });

export interface TransclusionOptions extends Partial<TransclusionHost> {
  /** Draws the list of what `![[` offers (`choices`, transclusion-suggest.ts). */
  render?: SuggestionRenderer;
  /**
   * Whether a transclusion may be written here; true unless given, and false
   * where the body's editor is given no options. The editor of a comment and
   * of a diary's entry is given false: one pasted there is no block, and none
   * is offered.
   */
  allowed?: boolean;
}

declare module '@tiptap/core' {
  interface Commands<ReturnType> {
    transclusion: {
      /**
       * Puts a transclusion of `target` where a block as wide as the page may
       * stand: in place of the empty line the selection is on, or after its
       * block. False where none may stand.
       */
      setTransclusion: (target: TranscludedTarget) => ReturnType;
    };
  }
}

/** Puts a transclusion into `tr` where its selection says; false where none may go. */
function putTransclusion(tr: Transaction, target: TranscludedTarget, dispatch: boolean): boolean {
  const type = tr.doc.type.schema.nodes[TRANSCLUSION];
  const place = boardViewPlace(tr.selection, HOLDERS);
  const attrs = targetOf(target.id, target.heading);
  if (!type || !place || !attrs || transclusionCount(tr.doc) >= MAX_TRANSCLUSIONS) return false;
  if (dispatch) {
    tr.replaceWith(place.from, place.to, type.create(attrs));
    tr.setSelection(NodeSelection.create(tr.doc, place.from)).scrollIntoView();
  }
  return true;
}

export const Transclusion = Node.create<TransclusionOptions>({
  name: TRANSCLUSION,
  group: DOCUMENT_ONLY,
  atom: true,
  draggable: true,
  selectable: true,

  addOptions() {
    return { allowed: true };
  },

  addAttributes() {
    return {
      id: {
        default: null,
        parseHTML: (element: HTMLElement) => element.getAttribute(TARGET_ID_ATTRIBUTE),
        renderHTML: (attrs: { id?: string | null }) => ({ [TARGET_ID_ATTRIBUTE]: attrs.id }),
      },
      heading: {
        default: null,
        parseHTML: (element: HTMLElement) => element.getAttribute(HEADING_ATTRIBUTE),
        renderHTML: (attrs: { heading?: string | null }) =>
          attrs.heading ? { [HEADING_ATTRIBUTE]: attrs.heading } : {},
      },
    };
  },

  parseHTML() {
    if (this.options.allowed === false) return [];
    return [
      {
        tag: `div[${TRANSCLUSION_ATTRIBUTE}][${TARGET_ID_ATTRIBUTE}]`,
        getAttrs: (element: HTMLElement) =>
          isBlockId(element.getAttribute(TARGET_ID_ATTRIBUTE)) ? null : false,
      },
    ];
  },

  renderHTML({ HTMLAttributes }) {
    return [
      'div',
      mergeAttributes(HTMLAttributes, { [TRANSCLUSION_ATTRIBUTE]: '', class: 'doc-transclusion' }),
    ];
  },

  // What it shows is not the document's: copied as text, a transclusion is nothing.
  renderText() {
    return '';
  },

  addNodeView() {
    const mount = this.options.mount;
    return ({ node, HTMLAttributes }) => {
      const dom = document.createElement('div');
      const attributes = mergeAttributes(HTMLAttributes, {
        [TRANSCLUSION_ATTRIBUTE]: '',
        class: 'doc-transclusion',
      });
      for (const [name, value] of Object.entries(attributes)) {
        if (value !== null && value !== undefined) dom.setAttribute(name, String(value));
      }
      dom.contentEditable = 'false';
      const place = document.createElement('div');
      place.className = 'doc-transclusion-place';
      dom.append(place);
      const stop = drawTransclusion(place, targetOf(node.attrs.id, node.attrs.heading), mount);
      return {
        dom,
        // What is drawn inside is its own: its presses, keys and typing are not the editor's.
        stopEvent: (event) => event.target instanceof Element && place.contains(event.target),
        // What is drawn into the place is no change of the document.
        ignoreMutation: () => true,
        // Another target or heading is another block, drawn anew.
        update: (updated) =>
          updated.type === node.type &&
          updated.attrs.id === node.attrs.id &&
          updated.attrs.heading === node.attrs.heading,
        destroy: stop,
      };
    };
  },

  addProseMirrorPlugins() {
    const { allowed, choices, render } = this.options;
    return allowed === false || !choices
      ? [withinTransclusions()]
      : [withinTransclusions(), transclusionSuggestion(this.editor, choices, render)];
  },

  addCommands() {
    return {
      setTransclusion:
        (target) =>
        ({ tr, dispatch }) =>
          putTransclusion(tr, target, dispatch !== undefined),
    };
  },
});
