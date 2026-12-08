/**
 * Track-changes (`Suggest Edits` / 제안 모드) marks (`suggestionInsert`,
 * `suggestionDelete`), ProseMirror interception plugin, and atomic Accept/Reject
 * transactions synced live over Yjs.
 *
 * Each mark stores its `(suggestionId, authorId, createdAt)` in a single `meta`
 * attribute (`<suggestionId>|<authorId>|<createdAt>`) so `yrs` Yjs binary updates
 * remain 100% byte-for-byte deterministic across runs while rendering standard
 * `data-suggestion-id`, `data-author-id`, and `data-created-at` DOM attributes.
 */
import { Extension, Mark, mergeAttributes } from '@tiptap/core';
import type { Node as ProseMirrorNode, Slice } from '@tiptap/pm/model';
import {
  Plugin,
  PluginKey,
  TextSelection,
  type EditorState,
  type Transaction,
} from '@tiptap/pm/state';
import type { EditorView } from '@tiptap/pm/view';

import {
  formatSuggestionMeta,
  isUserId,
  parseSuggestionMeta,
  type ParsedSuggestionMeta,
} from './schema-rules.ts';
import { metaOfSuggestionMark, SUGGEST_META } from './suggestion-actions.ts';

export {
  acceptAllSuggestions,
  acceptSuggestion,
  listSuggestions,
  rejectAllSuggestions,
  rejectSuggestion,
  SUGGEST_META,
  type DocumentSuggestion,
} from './suggestion-actions.ts';

export type EditorReviewMode = 'edit' | 'suggest';

export type SuggestionMarkAttrs = ParsedSuggestionMeta;

export interface SuggestEditsOptions {
  /** Current mode: `'suggest'` intercepts edits into tracked marks. */
  getMode: () => EditorReviewMode;
  /** Current signed-in user ID attributed to new suggestion marks. */
  getAuthorId: () => string | undefined;
  /** Optional UUID generator override for deterministic tests. */
  newId?: () => string;
  /** Optional ISO-8601 timestamp override for deterministic tests. */
  nowIso?: () => string;
}

const SUGGEST_PLUGIN_KEY = new PluginKey('fvociSuggestEdits');

function generateId(): string {
  if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
    return crypto.randomUUID();
  }
  return '01930000-0000-7000-8000-000000000001';
}

function readMetaFromElement(element: HTMLElement): string | null {
  const suggestionId = element.getAttribute('data-suggestion-id');
  const authorId = element.getAttribute('data-author-id');
  const createdAt = element.getAttribute('data-created-at');
  if (!suggestionId || !authorId || !createdAt) return null;
  const encoded = formatSuggestionMeta({ suggestionId, authorId, createdAt });
  return parseSuggestionMeta(encoded, false) ? encoded : null;
}

function suggestionAttributes() {
  return {
    meta: {
      default: null,
      parseHTML: (element: HTMLElement) => readMetaFromElement(element),
      renderHTML: (attrs: { meta?: string | null }) => {
        const parsed = parseSuggestionMeta(attrs.meta, true);
        if (!parsed) return {};
        return {
          'data-author-id': parsed.authorId,
          'data-created-at': parsed.createdAt,
          'data-suggestion-id': parsed.suggestionId,
        };
      },
    },
  };
}

export const SuggestionInsert = Mark.create({
  name: 'suggestionInsert',
  inclusive: false,
  excludes: 'suggestionInsert suggestionDelete',

  addAttributes() {
    return suggestionAttributes();
  },

  parseHTML() {
    return [
      {
        tag: 'ins[data-suggestion-insert][data-suggestion-id]',
        getAttrs: (element: HTMLElement) => (readMetaFromElement(element) ? null : false),
      },
    ];
  },

  renderHTML({ HTMLAttributes }) {
    return [
      'ins',
      mergeAttributes(HTMLAttributes, { 'data-suggestion-insert': '', class: 'suggestion-insert' }),
      0,
    ];
  },
});

export const SuggestionDelete = Mark.create({
  name: 'suggestionDelete',
  inclusive: false,
  excludes: 'suggestionDelete suggestionInsert',

  addAttributes() {
    return suggestionAttributes();
  },

  parseHTML() {
    return [
      {
        tag: 'del[data-suggestion-delete][data-suggestion-id]',
        getAttrs: (element: HTMLElement) => (readMetaFromElement(element) ? null : false),
      },
    ];
  },

  renderHTML({ HTMLAttributes }) {
    return [
      'del',
      mergeAttributes(HTMLAttributes, { 'data-suggestion-delete': '', class: 'suggestion-delete' }),
      0,
    ];
  },
});

function adjacentSameAuthorMeta(
  doc: ProseMirrorNode,
  pos: number,
  markName: 'suggestionInsert' | 'suggestionDelete',
  authorId: string,
  side: 'before' | 'after',
): { suggestionId: string; createdAt: string } | undefined {
  const $pos = doc.resolve(pos);
  const probe = side === 'before' ? $pos.nodeBefore : $pos.nodeAfter;
  if (!probe?.isText) return undefined;
  for (const mark of probe.marks) {
    if (mark.type.name !== markName) continue;
    const parsed = metaOfSuggestionMark(mark);
    if (parsed?.authorId === authorId) {
      return { suggestionId: parsed.suggestionId, createdAt: parsed.createdAt };
    }
  }
  return undefined;
}

function isInCodeBlock(doc: ProseMirrorNode, from: number, to: number): boolean {
  return Boolean(doc.resolve(from).parent.type.spec.code || doc.resolve(to).parent.type.spec.code);
}

function applyTrackedDeletion(
  tr: Transaction,
  from: number,
  to: number,
  authorId: string,
  suggestionId: string,
  createdAt: string,
): number {
  const delMark = tr.doc.type.schema.marks.suggestionDelete?.create({
    meta: formatSuggestionMeta({ suggestionId, authorId, createdAt }),
  });
  if (!delMark) return from;
  const segments: { from: number; to: number; ownInsert: boolean; alreadyDeleted: boolean }[] = [];
  tr.doc.nodesBetween(from, to, (node, pos) => {
    if (!node.isText) return;
    const segFrom = Math.max(from, pos);
    const segTo = Math.min(to, pos + node.nodeSize);
    if (segFrom >= segTo) return;
    const ownInsert = node.marks.some((m) => {
      if (m.type.name !== 'suggestionInsert') return false;
      return metaOfSuggestionMark(m)?.authorId === authorId;
    });
    const alreadyDeleted = node.marks.some((m) => m.type.name === 'suggestionDelete');
    segments.push({ from: segFrom, to: segTo, ownInsert, alreadyDeleted });
  });
  let shift = 0;
  for (let i = segments.length - 1; i >= 0; i -= 1) {
    const seg = segments[i];
    if (!seg) continue;
    if (seg.ownInsert) {
      tr.delete(seg.from, seg.to);
      shift += seg.to - seg.from;
    } else if (!seg.alreadyDeleted) {
      tr.addMark(seg.from, seg.to, delMark);
    }
  }
  return to - shift;
}

function insertTrackedText(
  view: EditorView,
  from: number,
  to: number,
  text: string,
  options: SuggestEditsOptions,
): boolean {
  if (!text || isInCodeBlock(view.state.doc, from, to)) return false;
  const authorId = options.getAuthorId();
  if (!authorId || !isUserId(authorId)) return false;
  const insType = view.state.schema.marks.suggestionInsert;
  if (!insType) return false;

  let createdAt = (options.nowIso ?? (() => new Date().toISOString()))();
  const makeId = options.newId ?? generateId;
  const tr = view.state.tr;
  let insertAt = from;
  let suggestionId: string;

  if (from < to) {
    suggestionId = makeId();
    insertAt = applyTrackedDeletion(tr, from, to, authorId, suggestionId, createdAt);
  } else {
    const adjacent = adjacentSameAuthorMeta(tr.doc, from, 'suggestionInsert', authorId, 'before');
    if (adjacent) {
      suggestionId = adjacent.suggestionId;
      createdAt = adjacent.createdAt;
    } else {
      suggestionId = makeId();
    }
  }

  const baseMarks = tr.doc
    .resolve(insertAt)
    .marks()
    .filter((m) => m.type.name !== 'suggestionInsert' && m.type.name !== 'suggestionDelete');
  const insMark = insType.create({
    meta: formatSuggestionMeta({ suggestionId, authorId, createdAt }),
  });
  const textNode = view.state.schema.text(text, insMark.addToSet(baseMarks));
  tr.insert(insertAt, textNode);
  const caret = insertAt + text.length;
  tr.setSelection(TextSelection.create(tr.doc, caret));
  tr.setMeta(SUGGEST_META, true);
  view.dispatch(tr);
  return true;
}

function handleSuggestDeleteKey(
  view: EditorView,
  direction: 'backward' | 'forward',
  options: SuggestEditsOptions,
): boolean {
  const { selection, doc } = view.state;
  if (!(selection instanceof TextSelection)) return false;
  if (isInCodeBlock(doc, selection.from, selection.to)) return false;
  const authorId = options.getAuthorId();
  if (!authorId || !isUserId(authorId)) return false;

  let from = selection.from;
  let to = selection.to;
  if (selection.empty) {
    const $pos = selection.$from;
    if (direction === 'backward') {
      if ($pos.parentOffset === 0) return true;
      from = selection.from - 1;
      to = selection.from;
    } else {
      if ($pos.parentOffset >= $pos.parent.content.size) return true;
      from = selection.from;
      to = selection.from + 1;
    }
  }

  const side = direction === 'backward' ? 'after' : 'before';
  const anchor = direction === 'backward' ? to : from;
  const adjacent = adjacentSameAuthorMeta(doc, anchor, 'suggestionDelete', authorId, side);
  const createdAt = adjacent?.createdAt ?? (options.nowIso ?? (() => new Date().toISOString()))();
  const suggestionId = adjacent?.suggestionId ?? (options.newId ?? generateId)();

  const tr = view.state.tr;
  const endPos = applyTrackedDeletion(tr, from, to, authorId, suggestionId, createdAt);
  const nextCaret = direction === 'backward' ? from : endPos;
  tr.setSelection(TextSelection.create(tr.doc, Math.min(nextCaret, tr.doc.content.size)));
  tr.setMeta(SUGGEST_META, true);
  view.dispatch(tr);
  return true;
}

function slicePlainText(slice: Slice): string {
  const parts: string[] = [];
  slice.content.descendants((node) => {
    if (node.isText && node.text) parts.push(node.text);
  });
  return parts.join('');
}

function appendTrackedImeMarks(
  transactions: readonly Transaction[],
  newState: EditorState,
  opts: SuggestEditsOptions,
): Transaction | null {
  if (opts.getMode() !== 'suggest') return null;
  const authorId = opts.getAuthorId();
  if (!authorId || !isUserId(authorId)) return null;
  const insType = newState.schema.marks.suggestionInsert;
  if (!insType) return null;

  // Catch IME composition commits (Hangul/CJK) that bypass handleTextInput.
  const localInsertion = transactions.some(
    (tr) =>
      tr.docChanged &&
      !tr.getMeta(SUGGEST_META) &&
      !tr.getMeta('y-sync$') &&
      !tr.getMeta('y-undo$') &&
      !tr.getMeta('history$') &&
      tr.getMeta('addToHistory') !== false,
  );
  if (!localInsertion) return null;

  const tr = newState.tr;
  const createdAt = (opts.nowIso ?? (() => new Date().toISOString()))();
  const makeId = opts.newId ?? generateId;

  for (const src of transactions) {
    if (
      !src.docChanged ||
      src.getMeta(SUGGEST_META) ||
      src.getMeta('y-sync$') ||
      src.getMeta('y-undo$')
    ) {
      continue;
    }
    for (const stepMap of src.mapping.maps) {
      stepMap.forEach((_oldStart, _oldEnd, newStart, newEnd) => {
        if (newEnd <= newStart || isInCodeBlock(tr.doc, newStart, newEnd)) return;
        const adjacent = adjacentSameAuthorMeta(
          tr.doc,
          newStart,
          'suggestionInsert',
          authorId,
          'before',
        );
        const mark = insType.create({
          meta: formatSuggestionMeta({
            suggestionId: adjacent?.suggestionId ?? makeId(),
            authorId,
            createdAt: adjacent?.createdAt ?? createdAt,
          }),
        });
        tr.doc.nodesBetween(newStart, newEnd, (node, pos) => {
          if (!node.isText) return;
          const segFrom = Math.max(newStart, pos);
          const segTo = Math.min(newEnd, pos + node.nodeSize);
          if (segFrom >= segTo) return;
          const hasSug = node.marks.some(
            (m) => m.type.name === 'suggestionInsert' || m.type.name === 'suggestionDelete',
          );
          if (!hasSug) tr.addMark(segFrom, segTo, mark);
        });
      });
    }
  }

  if (tr.steps.length === 0) return null;
  tr.setMeta(SUGGEST_META, true);
  return tr;
}

/** ProseMirror plugin extension that tracks insertions & deletions while `getMode() === 'suggest'`. */
export const SuggestEdits = Extension.create<SuggestEditsOptions>({
  name: 'suggestEdits',

  addOptions() {
    return {
      getMode: (): EditorReviewMode => 'edit',
      getAuthorId: () => undefined,
    };
  },

  addProseMirrorPlugins() {
    const opts = this.options;
    return [
      new Plugin({
        key: SUGGEST_PLUGIN_KEY,
        props: {
          handleTextInput: (view, from, to, text) => {
            if (opts.getMode() !== 'suggest' || view.composing) return false;
            return insertTrackedText(view, from, to, text, opts);
          },
          handleKeyDown: (view, event) => {
            if (opts.getMode() !== 'suggest' || view.composing) return false;
            if (event.ctrlKey || event.metaKey || event.altKey) return false;
            if (event.key === 'Backspace') {
              return handleSuggestDeleteKey(view, 'backward', opts);
            }
            if (event.key === 'Delete') {
              return handleSuggestDeleteKey(view, 'forward', opts);
            }
            return false;
          },
          handlePaste: (view, _event, slice) => {
            if (opts.getMode() !== 'suggest' || view.composing) return false;
            const text = slicePlainText(slice);
            if (!text) return false;
            const { from, to } = view.state.selection;
            return insertTrackedText(view, from, to, text, opts);
          },
        },
        appendTransaction: (transactions, _oldState, newState) =>
          appendTrackedImeMarks(transactions, newState, opts),
      }),
    ];
  },
});
