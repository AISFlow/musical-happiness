/**
 * Links by title that wait for their page (`[[Title]]`, logic/title-links.ts),
 * drawn underlined with dashes where the body is a wiki's page, and made a
 * page when pressed: `createPageFromStub` makes the page of the title (or
 * finds the one there is), and the server writes each waiting link of the
 * wiki, this one too, as a reference to it. They are text of the document,
 * typed or kept from a vault: only the drawing is here. Not in code, nor in a
 * text that is code or a link.
 */
import type { Node as ProseMirrorNode } from '@tiptap/pm/model';
import { Plugin, PluginKey } from '@tiptap/pm/state';
import { Decoration, DecorationSet } from '@tiptap/pm/view';

import { titleLinksIn } from '$lib/logic/title-links.ts';

/** The class of a waiting link's text, and the attribute that holds its title. */
export const STUB_CLASS = 'doc-stub-link';
export const STUB_TITLE_ATTRIBUTE = 'data-stub-title';

/** Drawn without a style sheet of its own: dashed, as a link that leads nowhere yet. */
const STUB_STYLE =
  'text-decoration-line: underline; text-decoration-style: dashed; text-underline-offset: 3px; cursor: pointer;';

/** What a suggestion's value is when it puts a waiting link, followed by the title. */
export const STUB_VALUE_PREFIX = 'stub:';

export interface StubLinkOptions {
  /**
   * What makes the page of a title, or opens the one there is, as it is now;
   * none where no link waits for a page (a body that is no wiki's page),
   * where nothing is drawn either.
   */
  maker: () => ((title: string) => void) | undefined;
  /** What pressing one says it does. */
  hint: string;
}

const key = new PluginKey<DecorationSet>('stubLinks');

function held(node: ProseMirrorNode): boolean {
  return node.marks.some((mark) => mark.type.spec.code || mark.type.name === 'link');
}

/** The waiting links of the document, as decorations. */
function decorations(doc: ProseMirrorNode, options: StubLinkOptions): DecorationSet {
  if (!options.maker()) return DecorationSet.empty;
  const { hint } = options;
  const found: Decoration[] = [];
  doc.descendants((node, pos, parent) => {
    if (node.type.spec.code) return false;
    if (!node.isText || held(node) || parent?.type.spec.code) return true;
    for (const link of titleLinksIn(node.text ?? '')) {
      found.push(
        Decoration.inline(
          pos + link.from,
          pos + link.to,
          { class: STUB_CLASS, style: STUB_STYLE, title: hint, [STUB_TITLE_ATTRIBUTE]: link.title },
          { stub: link.title },
        ),
      );
    }
    return false;
  });
  return DecorationSet.create(doc, found);
}

export function stubLinks(options: StubLinkOptions): Plugin<DecorationSet> {
  return new Plugin<DecorationSet>({
    key,
    state: {
      init: (_, state) => decorations(state.doc, options),
      apply: (tr, set) => (tr.docChanged ? decorations(tr.doc, options) : set),
    },
    props: {
      decorations: (state) => key.getState(state),
      handleClick: (view, pos, event) => {
        // Making a page writes the wiki: a body that is only read leaves the press to the link's text.
        if (!view.editable || event.button !== 0 || event.shiftKey || event.altKey) return false;
        const pressed = key
          .getState(view.state)
          ?.find(pos, pos)
          .find((each) => each.from <= pos && pos < each.to);
        const title = (pressed?.spec as { stub?: unknown } | undefined)?.stub;
        const make = options.maker();
        if (typeof title !== 'string' || !make) return false;
        make(title);
        return true;
      },
    },
  });
}
