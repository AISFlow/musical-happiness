/**
 * An address pasted over chosen text: the text stays and becomes a link to
 * it, as `[text](address)` says, in one step of the body's undo.
 *
 * Only an address with its scheme does this (`linkedAddress`): `README.md`
 * looks like a domain, and pasted over a word it replaces the word. What the
 * clipboard says as text decides, and not its HTML: a browser may copy the
 * address of a page as a link with the page's title for its words.
 *
 * All text chosen is linked, in several blocks (Ctrl+A) and in several cells
 * of a table too. What is no text stays as it is between the links: a person,
 * a page, a formula, an image take no link. Nor does code: over code alone an
 * address is pasted as text.
 *
 * Text of one line that is an address itself, and nothing else chosen with
 * it, is replaced by the one pasted, or it would say one address and open
 * another.
 */
import { Extension } from '@tiptap/core';
import {
  NodeSelection,
  Plugin,
  PluginKey,
  TextSelection,
  type EditorState,
} from '@tiptap/pm/state';

import { dispatchIsolatedHistory } from './body-tidy.ts';
import { linkedAddress } from './link-address.ts';

interface Stretch {
  from: number;
  to: number;
}

/** What stands for a node that is no text, so that no address is read across one. */
const LEAF = '\uFFFC';

/** The stretches of chosen text a link can be put on: text, and not code. */
function linkable({ doc, schema, selection }: EditorState): Stretch[] {
  const link = schema.marks.link;
  const stretches: Stretch[] = [];
  if (!link) return stretches;
  for (const { $from, $to } of selection.ranges) {
    doc.nodesBetween($from.pos, $to.pos, (node, pos, parent) => {
      if (!node.isText || !parent?.type.allowsMarkType(link)) return;
      if (node.marks.some((mark) => mark.type.spec.code)) return;
      stretches.push({
        from: Math.max($from.pos, pos),
        to: Math.min($to.pos, pos + node.nodeSize),
      });
    });
  }
  return stretches;
}

/** The text chosen where it is an address and all that is chosen: one line of text, no code or other node in it. */
function chosenAddress({ doc, selection }: EditorState, all: readonly Stretch[]): Stretch | null {
  const [first, last] = [all[0], all.at(-1)];
  if (!first || !last || selection.ranges.length !== 1) return null;
  // Whatever else is chosen adds to this: a line break for a block, a letter for a node, code.
  const chosen = doc.textBetween(selection.from, selection.to, '\n', LEAF);
  const linked = all.reduce((sum, { from, to }) => sum + to - from, 0);
  if (linked !== chosen.length || linkedAddress(chosen) === undefined) return null;
  return { from: first.from, to: last.to };
}

export interface LinkPasteOptions {
  /** The writer suggests: text that goes for other text is the suggestion's to put in. */
  suggesting: () => boolean;
}

export const LinkPaste = Extension.create<LinkPasteOptions>({
  name: 'linkPaste',
  // Before the link's own (1000) and all that read a pasted address at the caret.
  priority: 1001,

  addOptions() {
    return { suggesting: () => false };
  },

  addProseMirrorPlugins() {
    const { suggesting } = this.options;
    return [
      new Plugin({
        key: new PluginKey('linkPaste'),
        props: {
          handlePaste: (view, event, slice) => {
            const { selection, schema } = view.state;
            const link = schema.marks.link;
            // A single node chosen (an image, a person) is replaced, as by any paste.
            if (!link || selection.empty || selection instanceof NodeSelection) return false;
            const clipboard = event.clipboardData;
            if (clipboard && clipboard.files.length > 0) return false;
            // Text pasted by the editor itself (`view.pasteText`) comes with no clipboard.
            const text =
              clipboard?.getData('text/plain') ||
              slice.content.textBetween(0, slice.content.size, '\n');
            const href = linkedAddress(text);
            const all = linkable(view.state);
            if (href === undefined || all.length === 0) return false;
            if (suggesting() && chosenAddress(view.state, all)) return false;
            // Where all of it opens that address already nothing changes, and the paste is taken.
            dispatchIsolatedHistory(view, (state) => {
              const tr = state.tr.setMeta('preventAutolink', true);
              const mark = link.create({ href });
              const stretches = linkable(state);
              const address = chosenAddress(state, stretches);
              if (address) {
                const { from, to } = address;
                const $from = state.doc.resolve(from);
                const marks = mark.addToSet($from.marksAcross(state.doc.resolve(to)) ?? []);
                tr.replaceWith(from, to, schema.text(href, marks));
                return tr.setSelection(TextSelection.create(tr.doc, from + href.length));
              }
              for (const { from, to } of stretches) tr.addMark(from, to, mark);
              return tr;
            });
            return true;
          },
        },
      }),
    ];
  },
});
