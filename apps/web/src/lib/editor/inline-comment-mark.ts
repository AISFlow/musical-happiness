/**
 * Inline text-range comment highlight mark (`inlineComment`), synced over Yjs.
 *
 * Each anchored thread attaches `threadId` to its prose range. When surrounding
 * text is edited or deleted, the thread record on the server keeps its fallback
 * `anchorQuote` so discussion stays readable in the right-margin rail.
 */
import { Mark, mergeAttributes, type Editor } from '@tiptap/core';
import {
  Fragment,
  Slice,
  type Mark as ProseMirrorMark,
  type Node as ProseMirrorNode,
} from '@tiptap/pm/model';
import { Plugin, PluginKey, TextSelection } from '@tiptap/pm/state';

import type { InlineCommentSelection } from './body-editor.ts';
import { isBlockId } from './schema-rules.ts';
import { holdRange, rangeNow } from './shared-place.ts';

/** The longest quote a thread keeps of the text it is anchored to (the server's limit). */
const QUOTE_MAX = 500;

/** The quote of `text`: trimmed, and its first letters only, a whole letter each. */
function quoteOf(text: string): string {
  return Array.from(text.trim()).slice(0, QUOTE_MAX).join('').trim();
}

/**
 * What is chosen in `editor` to comment on, with its quote and the range held in the
 * shared document (`holdRange`), which follows what anybody types until the comment is
 * written: the editor's own selection, or, in a read-only editor, the page's selection
 * inside it. Nothing for a selection with no text.
 */
export function commentSelectionOf(editor: Editor): InlineCommentSelection | undefined {
  const { selection, doc } = editor.state;
  let range: { from: number; to: number } | undefined;
  if (selection instanceof TextSelection && !selection.empty) {
    range = { from: selection.from, to: selection.to };
  } else {
    range = chosenOnPage(editor);
  }
  if (!range) return undefined;
  const quote = quoteOf(doc.textBetween(range.from, range.to, ' '));
  if (quote === '') return undefined;
  return { ...range, quote, held: holdRange(editor.state, range.from, range.to) };
}

/** The page's selection inside a read-only editor, as positions of its document. */
function chosenOnPage(editor: Editor): { from: number; to: number } | undefined {
  const chosen = editor.view.dom.ownerDocument.getSelection();
  if (!chosen || chosen.isCollapsed || !chosen.anchorNode || !chosen.focusNode) return undefined;
  if (!editor.view.dom.contains(chosen.anchorNode) || !editor.view.dom.contains(chosen.focusNode)) {
    return undefined;
  }
  try {
    const anchor = editor.view.posAtDOM(chosen.anchorNode, chosen.anchorOffset);
    const focus = editor.view.posAtDOM(chosen.focusNode, chosen.focusOffset);
    if (anchor === focus) return undefined;
    return { from: Math.min(anchor, focus), to: Math.max(anchor, focus) };
  } catch {
    return undefined;
  }
}

/** The marks of review: each names a thread or a suggestion of the block it was written in. */
const REVIEW_MARKS = new Set(['inlineComment', 'suggestionInsert', 'suggestionDelete']);

/** `fragment` with no mark of review left on its text. */
function unreviewed(fragment: Fragment): Fragment {
  const nodes: ProseMirrorNode[] = [];
  fragment.forEach((node) => {
    nodes.push(
      node.isText
        ? node.mark(node.marks.filter((mark) => !REVIEW_MARKS.has(mark.type.name)))
        : node.copy(unreviewed(node.content)),
    );
  });
  return Fragment.fromArray(nodes);
}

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

  /**
   * What is pasted or dropped from elsewhere comes without the marks of review: a thread
   * or a suggestion of another block (or of this one, copied) would open nothing here, or
   * show the text as someone's pending suggestion. Text dragged within this editor keeps them.
   */
  addProseMirrorPlugins() {
    return [
      new Plugin({
        key: new PluginKey('inlineReviewPaste'),
        props: {
          transformPasted: (slice, view) =>
            view.dragging
              ? slice
              : new Slice(unreviewed(slice.content), slice.openStart, slice.openEnd),
        },
      }),
    ];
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

/**
 * The parts of `from`–`to` that no thread is anchored to yet: a thread's mark takes the
 * place of another's (`excludes`), so a new thread is anchored around the threads there.
 */
export function uncommentedRanges(
  doc: ProseMirrorNode,
  from: number,
  to: number,
): { from: number; to: number }[] {
  const ranges: { from: number; to: number }[] = [];
  doc.nodesBetween(from, to, (node, pos) => {
    if (!node.isText) return;
    const start = Math.max(from, pos);
    const end = Math.min(to, pos + node.nodeSize);
    if (start >= end || node.marks.some((mark) => mark.type.name === 'inlineComment')) return;
    const last = ranges.at(-1);
    if (last?.to === start) last.to = end;
    else ranges.push({ from: start, to: end });
  });
  return ranges;
}

/**
 * Anchors the thread `threadId` to what was chosen for it, `picked`, as it is in the
 * document now: held in the shared document (`rangeNow`), or, in an editor bound to
 * none, followed by its own changes (`InlineReviewBridge.follow`). Only where that still
 * says the quote and some of it is no other thread's. Whether it did.
 */
export function anchorThread(
  editor: Editor,
  threadId: string,
  picked: InlineCommentSelection,
): boolean {
  const { doc } = editor.state;
  const type = editor.schema.marks.inlineComment;
  if (!type || !isBlockId(threadId)) return false;
  const now = picked.held ? rangeNow(editor.state, picked.held) : undefined;
  if (now === null) return false;
  const { from, to } = now ?? picked;
  if (from >= to || to > doc.content.size) return false;
  if (quoteOf(doc.textBetween(from, to, ' ')) !== picked.quote) return false;
  const ranges = uncommentedRanges(doc, from, to);
  if (ranges.length === 0) return false;
  const mark = type.create({ threadId });
  const tr = editor.state.tr;
  for (const range of ranges) tr.addMark(range.from, range.to, mark);
  editor.view.dispatch(tr);
  return true;
}
