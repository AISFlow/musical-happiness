/**
 * Inline text-range comment highlight mark (`inlineComment`), synced over Yjs.
 *
 * Each anchored thread attaches `threadId` to its prose range. When surrounding
 * text is edited or deleted, the thread record on the server keeps its fallback
 * `anchorQuote` so discussion stays readable in the right-margin rail.
 */
import { Mark, mergeAttributes } from '@tiptap/core';
import type { Mark as ProseMirrorMark, Node as ProseMirrorNode } from '@tiptap/pm/model';

import { isBlockId } from './schema-rules.ts';

declare module '@tiptap/core' {
  interface Commands<ReturnType> {
    inlineComment: {
      /** Attaches an inline comment thread highlight mark to the current selection. */
      setInlineComment: (threadId: string) => ReturnType;
      /** Removes every highlight span carrying `threadId` across the document. */
      unsetInlineComment: (threadId: string) => ReturnType;
    };
  }
}

export const INLINE_COMMENT_ATTR = 'data-inline-comment-thread';

export const InlineComment = Mark.create({
  name: 'inlineComment',
  inclusive: false,
  excludes: 'inlineComment',

  addAttributes() {
    return {
      threadId: {
        default: null,
        parseHTML: (element: HTMLElement) => element.getAttribute(INLINE_COMMENT_ATTR),
        renderHTML: (attrs: { threadId?: string | null }) =>
          attrs.threadId ? { [INLINE_COMMENT_ATTR]: attrs.threadId } : {},
      },
    };
  },

  parseHTML() {
    return [
      {
        tag: `span[${INLINE_COMMENT_ATTR}]`,
        getAttrs: (element: HTMLElement) =>
          isBlockId(element.getAttribute(INLINE_COMMENT_ATTR)) ? null : false,
      },
    ];
  },

  renderHTML({ HTMLAttributes }) {
    return ['span', mergeAttributes(HTMLAttributes, { class: 'inline-comment-mark' }), 0];
  },

  addCommands() {
    return {
      setInlineComment:
        (threadId: string) =>
        ({ commands }) => {
          if (!isBlockId(threadId)) return false;
          return commands.setMark(this.name, { threadId });
        },
      unsetInlineComment:
        (threadId: string) =>
        ({ tr, dispatch }) => {
          const markType = tr.doc.type.schema.marks[this.name];
          if (!markType) return false;
          const hits: { from: number; to: number; mark: ProseMirrorMark }[] = [];
          tr.doc.descendants((node, pos) => {
            if (!node.isText) return;
            for (const mark of node.marks) {
              if (mark.type === markType && mark.attrs.threadId === threadId) {
                hits.push({ from: pos, to: pos + node.nodeSize, mark });
              }
            }
          });
          if (hits.length === 0) return false;
          for (const hit of hits) {
            tr.removeMark(hit.from, hit.to, hit.mark);
          }
          if (dispatch) dispatch(tr);
          return true;
        },
    };
  },
});

/** Finds the first ProseMirror `[from, to]` span in `doc` marked with `threadId`. */
export function findInlineCommentRange(
  doc: ProseMirrorNode,
  threadId: string,
): { from: number; to: number } | undefined {
  let from: number | undefined;
  let to: number | undefined;
  doc.descendants((node, pos) => {
    if (!node.isText) return;
    const has = node.marks.some(
      (mark) => mark.type.name === 'inlineComment' && mark.attrs.threadId === threadId,
    );
    if (!has) return;
    from ??= pos;
    to = pos + node.nodeSize;
  });
  return from !== undefined && to !== undefined ? { from, to } : undefined;
}
