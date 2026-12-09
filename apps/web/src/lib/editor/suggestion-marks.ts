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
import { Plugin, PluginKey, TextSelection } from '@tiptap/pm/state';
import { Mapping } from '@tiptap/pm/transform';
import type { EditorView } from '@tiptap/pm/view';

import {
  formatSuggestionMeta,
  isUserId,
  parseSuggestionMeta,
  type ParsedSuggestionMeta,
} from './schema-rules.ts';
import { SUGGEST_META } from './suggestion-actions.ts';
import {
  adjacentSameAuthorMeta,
  applyTrackedDeletion,
  changesUnmarked,
  generateId,
  graphemeRange,
  holdsUnmarked,
  isInCodeBlock,
  localChanges,
  trackLocalChanges,
  type Removal,
} from './suggestion-tracking.ts';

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
  /**
   * Told when an edit is refused while suggesting: it would take out or put in what takes
   * no suggestion mark (an image, a file, a formula, a divider, code; suggestion-tracking.ts).
   */
  onRefused?: () => void;
}

const SUGGEST_PLUGIN_KEY = new PluginKey('fvociSuggestEdits');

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

function insertTrackedText(
  view: EditorView,
  from: number,
  to: number,
  text: string,
  options: SuggestEditsOptions,
): boolean {
  if (!text || isInCodeBlock(view.state.doc, from, to)) return false;
  if (from < to && holdsUnmarked(view.state.doc.slice(from, to).content)) {
    options.onRefused?.();
    return true;
  }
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
  if (holdsUnmarked(doc.slice(from, to).content)) {
    options.onRefused?.();
    return true;
  }
  if (selection.empty) {
    // A whole grapheme: half of an emoji's pair of UTF-16 units would corrupt the text.
    // At the start or the end of a line nothing is joined: that would not be a suggestion.
    const grapheme = graphemeRange(doc, selection.from, direction);
    if (!grapheme) return true;
    ({ from, to } = grapheme);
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

/** Whether a paste or a drop of files is refused, as it is while suggesting; then said. */
function refusesFiles(
  options: SuggestEditsOptions,
  event: Event,
  data: DataTransfer | null,
): boolean {
  if (options.getMode() !== 'suggest' || !data || data.files.length === 0) return false;
  event.preventDefault();
  options.onRefused?.();
  return true;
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
    let editorView: EditorView | undefined;
    // What a composition (Hangul, an IME) took out, put back once it ends: putting text
    // back next to what is being composed would break the composition.
    let deferred: Removal[] = [];
    return [
      new Plugin({
        key: SUGGEST_PLUGIN_KEY,
        view: (view) => {
          editorView = view;
          return {
            destroy: () => {
              editorView = undefined;
            },
          };
        },
        props: {
          handleTextInput: (view, from, to, text) => {
            if (opts.getMode() !== 'suggest' || view.composing) return false;
            return insertTrackedText(view, from, to, text, opts);
          },
          // A file goes in as an image or a file block, which takes no mark: not uploaded.
          handlePaste: (_view, event) => refusesFiles(opts, event, event.clipboardData),
          handleDrop: (_view, event) => refusesFiles(opts, event, event.dataTransfer),
          handleDOMEvents: {
            compositionend: (view) => {
              // Once the composition's last change is in: a transaction of no change
              // that the tracking above takes the deferred removals back with.
              setTimeout(() => {
                if (deferred.length > 0 && !view.isDestroyed && !view.composing) {
                  view.dispatch(view.state.tr);
                }
              }, 0);
              return false;
            },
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
        },
        // What takes no suggestion mark stays as it is while suggesting, and that is said.
        filterTransaction: (tr) => {
          if (opts.getMode() !== 'suggest' || !changesUnmarked(tr)) return true;
          opts.onRefused?.();
          return false;
        },
        appendTransaction: (transactions, oldState, newState) => {
          const authorId = opts.getAuthorId();
          if (opts.getMode() !== 'suggest' || !authorId || !isUserId(authorId)) {
            deferred = [];
            return null;
          }
          const later = new Mapping(transactions.flatMap((tr) => tr.mapping.maps));
          deferred = deferred.map((removal) => ({ ...removal, at: later.map(removal.at, -1) }));
          const { removals, insertions } = localChanges(transactions, oldState);
          if (editorView?.composing) {
            deferred.push(...removals);
            return trackLocalChanges(newState, [], insertions, opts);
          }
          const due = [...deferred, ...removals];
          deferred = [];
          return trackLocalChanges(newState, due, insertions, opts);
        },
      }),
    ];
  },
});
