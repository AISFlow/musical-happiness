/**
 * An address pasted over chosen text: the text stays and becomes a link to
 * it, as `[text](address)` says, in one step of the body's undo.
 *
 * Only an address with its scheme does this (`linkedAddress`): `README.md`
 * looks like a domain, and pasted over a word it replaces the word. What the
 * clipboard says as text decides, and not its HTML: a browser may copy the
 * address of a page as a link with the page's title for its words.
 *
 * Chosen text that is an address itself is replaced by the one pasted, or it
 * would say one address and open another. Code takes no link: over code alone an address
 * is pasted as text, and of a choice that is partly code the rest is linked.
 */
import { Extension } from '@tiptap/core';
import { Plugin, PluginKey, TextSelection, type EditorState } from '@tiptap/pm/state';

import { dispatchIsolatedHistory } from './body-tidy.ts';
import { linkedAddress } from './link-address.ts';

/** The stretches of chosen text a link can be put on: text, and not code. */
function linkable({ doc, schema, selection }: EditorState): { from: number; to: number }[] {
  const link = schema.marks.link;
  const stretches: { from: number; to: number }[] = [];
  if (!link) return stretches;
  doc.nodesBetween(selection.from, selection.to, (node, pos, parent) => {
    if (!node.isText || !parent?.type.allowsMarkType(link)) return;
    if (node.marks.some((mark) => mark.type.spec.code)) return;
    stretches.push({
      from: Math.max(selection.from, pos),
      to: Math.min(selection.to, pos + node.nodeSize),
    });
  });
  return stretches;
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
            const { selection, doc, schema } = view.state;
            const link = schema.marks.link;
            if (!link || !(selection instanceof TextSelection) || selection.empty) return false;
            const clipboard = event.clipboardData;
            if (clipboard && clipboard.files.length > 0) return false;
            // Text pasted by the editor itself (`view.pasteText`) comes with no clipboard.
            const text =
              clipboard?.getData('text/plain') ||
              slice.content.textBetween(0, slice.content.size, '\n');
            const href = linkedAddress(text);
            if (href === undefined || linkable(view.state).length === 0) return false;
            const chosen = doc.textBetween(selection.from, selection.to, '\n');
            const anew = linkedAddress(chosen) !== undefined;
            if (anew && suggesting()) return false;
            // Where all of it opens that address already nothing changes, and the paste is taken.
            dispatchIsolatedHistory(view, (state) => {
              const tr = state.tr.setMeta('preventAutolink', true);
              const mark = link.create({ href });
              if (anew) {
                const { $from, $to } = state.selection;
                const marks = mark.addToSet($from.marksAcross($to) ?? []);
                return tr.replaceSelectionWith(schema.text(href, marks), false);
              }
              for (const { from, to } of linkable(state)) tr.addMark(from, to, mark);
              return tr;
            });
            return true;
          },
        },
      }),
    ];
  },
});
