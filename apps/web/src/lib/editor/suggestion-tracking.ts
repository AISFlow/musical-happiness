/**
 * What 제안 mode (`SuggestEdits`, suggestion-marks.ts) does to an edit: text taken out
 * stays, struck (`suggestionDelete`), and text put in is marked (`suggestionInsert`), both
 * attributed to the writer. The keys it handles itself (typing, Backspace, Delete, a
 * paste) are tracked as they happen; every other local edit of text (a cut, a word or a
 * line deleted with a modifier, Android's `deleteContentBackward`, a correction or an IME
 * replacing chosen text, a drag) is tracked after the fact, from the steps of its
 * transaction (`trackLocalChanges`): what a step took out is put back and struck.
 *
 * Only the writer's own edits are tracked: not another editor's (Yjs), an undo, an
 * accepted or rejected suggestion, nor a transaction kept out of the history. A suggested
 * insertion is really removed: the writer's own, as it was never there, and another's,
 * which removing rejects (striking it would drop its mark, and accept it unseen).
 *
 * Only text carries a suggestion: the shared document keeps a node's attributes and no
 * marks of its own (y-tiptap), and neither the server's schema nor its allowlist has a
 * suggestion for any node but text. So what takes no mark (`takesNoMark`: an image, a
 * file, a formula, a divider, a board view, a transclusion, a bookmark, a synced block,
 * an action button, a code block, and a row of columns or a column) is neither taken
 * out, put in, nor its text changed while suggesting (`changesUnmarked`): such an edit
 * is refused, and said, rather than made unseen by any reviewer. The text inside a
 * column is suggested as any other.
 */
import { Mapping, ReplaceAroundStep, ReplaceStep, type StepMap } from '@tiptap/pm/transform';
import type { Fragment, Node as ProseMirrorNode, Slice } from '@tiptap/pm/model';
import { TextSelection, type EditorState, type Transaction } from '@tiptap/pm/state';

import { formatSuggestionMeta, isUserId } from './schema-rules.ts';
import { metaOfSuggestionMark, SUGGEST_META } from './suggestion-actions.ts';

/** Who writes, and how a new suggestion is named and dated. */
export interface TrackingOptions {
  getAuthorId: () => string | undefined;
  newId?: () => string;
  nowIso?: () => string;
}

/** A random identifier in the form of a block's, also where `crypto.randomUUID` is missing. */
export function generateId(): string {
  if (typeof crypto.randomUUID === 'function') return crypto.randomUUID();
  // An insecure context (plain http) has no randomUUID, and has getRandomValues.
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = ((bytes[6] ?? 0) & 0x0f) | 0x40;
  bytes[8] = ((bytes[8] ?? 0) & 0x3f) | 0x80;
  const hex = Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

export function isInCodeBlock(doc: ProseMirrorNode, from: number, to: number): boolean {
  return Boolean(doc.resolve(from).parent.type.spec.code || doc.resolve(to).parent.type.spec.code);
}

/** The suggestion of the writer's that `pos` is next to, on `side`, if one of `markName` is. */
export function adjacentSameAuthorMeta(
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

/** Whether a text node is a suggested insertion, anybody's: one not taken yet. */
function isPendingInsert(node: ProseMirrorNode): boolean {
  return node.marks.some((mark) => mark.type.name === 'suggestionInsert');
}

/**
 * The containers whose structure is layout alone: a row of columns and a column. Made,
 * unwrapped, or given a column or one fewer while suggesting, a reviewer would find no
 * mark of it, and rejecting what was typed into it would leave the row.
 */
const LAYOUT = new Set(['columnList', 'columnItem']);

/**
 * Whether a node takes no suggestion mark, whole: a block with no text of its own (an
 * image, a file, a formula, a divider, a board view, a transclusion, a bookmark, a
 * synced block, an action button), a code block, whose text takes no mark, or a
 * container of layout (`LAYOUT`).
 */
function takesNoMark(node: ProseMirrorNode): boolean {
  return (
    node.isBlock && (node.isLeaf || Boolean(node.type.spec.code) || LAYOUT.has(node.type.name))
  );
}

/** Whether content holds a node that takes no suggestion mark (`takesNoMark`). */
export function holdsUnmarked(content: Fragment): boolean {
  let found = false;
  content.descendants((node) => {
    found ||= takesNoMark(node);
    return !found;
  });
  return found;
}

/** The attributes that name what a block shows: its file, its view, its page. */
const NAMING = ['fileId', 'viewId', 'id'];

/**
 * Whether a step puts the same block back with other details (`setNodeMarkup`: an image's
 * description, a formula's source), not another block in its place.
 */
function sameBlockAnew(removed: Fragment, inserted: Fragment): boolean {
  const was = removed.firstChild;
  const now = inserted.firstChild;
  if (removed.childCount !== 1 || inserted.childCount !== 1 || !was?.isLeaf || !now) return false;
  return was.type === now.type && NAMING.every((name) => was.attrs[name] === now.attrs[name]);
}

/**
 * Whether a local edit changes what takes no suggestion mark: the text of a code block,
 * or a block of no text, taken out or put in. While suggesting it is refused.
 */
export function changesUnmarked(tr: Transaction): boolean {
  if (!isLocalEdit(tr)) return false;
  return tr.steps.some((step, index) => {
    const before = tr.docs[index];
    if (!before || !(step instanceof ReplaceStep || step instanceof ReplaceAroundStep)) {
      return false;
    }
    let code = isInCodeBlock(before, step.from, step.to);
    before.nodesBetween(step.from, step.to, (node) => {
      code ||= Boolean(node.type.spec.code);
      return !code;
    });
    if (code) return true;
    // What a step that wraps or lifts keeps (its gap) is neither taken out nor put in.
    const removed =
      step instanceof ReplaceAroundStep
        ? [before.slice(step.from, step.gapFrom).content, before.slice(step.gapTo, step.to).content]
        : [before.slice(step.from, step.to).content];
    const inserted = step.slice.content;
    if (removed.length === 1 && removed[0] && sameBlockAnew(removed[0], inserted)) return false;
    return [...removed, inserted].some(holdsUnmarked);
  });
}

/**
 * Strikes the text between `from` and `to` as the writer's suggested deletion, but for
 * a suggested insertion (the writer's own, or another's, which this rejects), which is
 * removed. Returns where `to` is after.
 */
export function applyTrackedDeletion(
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
  const segments: { from: number; to: number; pending: boolean; alreadyDeleted: boolean }[] = [];
  tr.doc.nodesBetween(from, to, (node, pos) => {
    if (!node.isText) return;
    const segFrom = Math.max(from, pos);
    const segTo = Math.min(to, pos + node.nodeSize);
    if (segFrom >= segTo) return;
    const alreadyDeleted = node.marks.some((m) => m.type.name === 'suggestionDelete');
    segments.push({
      from: segFrom,
      to: segTo,
      pending: isPendingInsert(node),
      alreadyDeleted,
    });
  });
  let shift = 0;
  for (let i = segments.length - 1; i >= 0; i -= 1) {
    const seg = segments[i];
    if (!seg) continue;
    if (seg.pending) {
      tr.delete(seg.from, seg.to);
      shift += seg.to - seg.from;
    } else if (!seg.alreadyDeleted) {
      tr.addMark(seg.from, seg.to, delMark);
    }
  }
  return to - shift;
}

/** A grapheme's extent as a range of positions, so that a key never splits an emoji. */
const graphemes =
  typeof Intl.Segmenter === 'function'
    ? new Intl.Segmenter(undefined, { granularity: 'grapheme' })
    : undefined;

/**
 * The range of the grapheme just before (`backward`) or after (`forward`) `pos` in its
 * textblock: a whole emoji, a letter with its accents, never half of a UTF-16 pair.
 * Nothing at the start or the end of the textblock.
 */
export function graphemeRange(
  doc: ProseMirrorNode,
  pos: number,
  direction: 'backward' | 'forward',
): { from: number; to: number } | undefined {
  const $pos = doc.resolve(pos);
  const parent = $pos.parent;
  const start = $pos.start();
  // One character for each position: a node within the line counts as one, as it does in it.
  const text = parent.textBetween(0, parent.content.size, undefined, '￼');
  const offset = pos - start;
  if (direction === 'backward' ? offset <= 0 : offset >= text.length) return undefined;
  if (graphemes) {
    for (const { index, segment } of graphemes.segment(text)) {
      const end = index + segment.length;
      const hit =
        direction === 'backward'
          ? index < offset && offset <= end
          : index <= offset && offset < end;
      if (hit) {
        return direction === 'backward'
          ? { from: start + index, to: pos }
          : { from: pos, to: start + end };
      }
    }
    return undefined;
  }
  const low = (at: number) => /[\udc00-\udfff]/.test(text.charAt(at));
  const high = (at: number) => /[\ud800-\udbff]/.test(text.charAt(at));
  if (direction === 'backward') {
    const size = low(offset - 1) && high(offset - 2) ? 2 : 1;
    return { from: pos - size, to: pos };
  }
  const size = high(offset) && low(offset + 1) ? 2 : 1;
  return { from: pos, to: pos + size };
}

/** Whether a transaction is an edit of the writer's own that 제안 mode tracks. */
function isLocalEdit(tr: Transaction): boolean {
  return (
    tr.docChanged &&
    !tr.getMeta(SUGGEST_META) &&
    !tr.getMeta('y-sync$') &&
    !tr.getMeta('y-undo$') &&
    !tr.getMeta('history$') &&
    tr.getMeta('addToHistory') !== false
  );
}

/**
 * What a step took out, where it goes back in the document now, and whether it was taken
 * from before the caret (a Backspace of any kind): the caret then goes before it, so that
 * the next one goes on through the text.
 */
export interface Removal {
  at: number;
  slice: Slice;
  backward: boolean;
}

/** Whether a slice taken out holds anything to keep struck: text but a suggested insertion, or a node within a line. */
function holdsOthers(slice: Slice): boolean {
  let holds = false;
  slice.content.descendants((node) => {
    if (holds) return false;
    if (node.isText) holds = !isPendingInsert(node);
    else if (node.isInline) holds = true;
    return !holds;
  });
  return holds;
}

/**
 * The text the local edits among `transactions` took out (`removals`, where it goes back
 * in the last document) and put in (`insertions`, ranges of the last document).
 */
export function localChanges(
  transactions: readonly Transaction[],
  started: EditorState,
): { removals: Removal[]; insertions: { from: number; to: number }[] } {
  const maps: StepMap[] = [];
  type Taken = { at: number; local: boolean; step: unknown; before: ProseMirrorNode; head: number };
  const steps: Taken[] = [];
  let head = started.selection.empty ? started.selection.head : -1;
  for (const tr of transactions) {
    const local = isLocalEdit(tr);
    tr.steps.forEach((step, index) => {
      const before = tr.docs[index];
      if (before) steps.push({ at: maps.length, local, step, before, head });
      const map = tr.mapping.maps[index];
      if (map) maps.push(map);
      head = head < 0 || !map ? -1 : map.map(head);
    });
    head = tr.selection.empty ? tr.selection.head : -1;
  }
  const removals: Removal[] = [];
  const insertions: { from: number; to: number }[] = [];
  for (const { at, local, step, before, head: caret } of steps) {
    if (!local || !(step instanceof ReplaceStep)) continue;
    const rest = new Mapping(maps.slice(at + 1));
    if (step.to > step.from) {
      const slice = before.slice(step.from, step.to);
      const backward = caret === step.to;
      if (holdsOthers(slice)) {
        removals.push({ at: rest.map(step.from, -1), slice, backward });
      }
    }
    if (step.slice.size > 0) {
      const inserted = {
        from: rest.map(step.from, 1),
        to: rest.map(step.from + step.slice.size, -1),
      };
      if (inserted.from < inserted.to) insertions.push(inserted);
    }
  }
  return { removals, insertions };
}

/**
 * The transaction that tracks what local edits did after the fact: puts back and strikes
 * `removals`, then marks what was put in. Null when there is nothing to track.
 */
export function trackLocalChanges(
  state: EditorState,
  removals: readonly Removal[],
  insertions: readonly { from: number; to: number }[],
  opts: TrackingOptions,
): Transaction | null {
  const authorId = opts.getAuthorId();
  const insType = state.schema.marks.suggestionInsert;
  if (!authorId || !isUserId(authorId) || !insType) return null;
  const tr = state.tr;
  const createdAt = (opts.nowIso ?? (() => new Date().toISOString()))();
  const makeId = opts.newId ?? generateId;
  // From the end back: what goes back at one place leaves the places before it as they are.
  for (const removal of [...removals].sort((a, b) => b.at - a.at)) {
    if (isInCodeBlock(tr.doc, removal.at, removal.at)) continue;
    const before = tr.mapping.maps.length;
    tr.replace(removal.at, removal.at, removal.slice);
    const map = tr.mapping.maps[before];
    if (!map) continue;
    let restored = { from: removal.at, to: removal.at };
    map.forEach((_oldStart, _oldEnd, from, to) => {
      restored = { from, to };
    });
    const adjacent = adjacentSameAuthorMeta(
      tr.doc,
      restored.to,
      'suggestionDelete',
      authorId,
      'after',
    );
    applyTrackedDeletion(
      tr,
      restored.from,
      restored.to,
      authorId,
      adjacent?.suggestionId ?? makeId(),
      adjacent?.createdAt ?? createdAt,
    );
    if (removal.backward && tr.selection.empty) {
      tr.setSelection(TextSelection.create(tr.doc, restored.from));
    }
  }
  for (const inserted of insertions) {
    const from = tr.mapping.map(inserted.from, 1);
    const to = tr.mapping.map(inserted.to, -1);
    if (to <= from || isInCodeBlock(tr.doc, from, to)) continue;
    const adjacent = adjacentSameAuthorMeta(tr.doc, from, 'suggestionInsert', authorId, 'before');
    const mark = insType.create({
      meta: formatSuggestionMeta({
        suggestionId: adjacent?.suggestionId ?? makeId(),
        authorId,
        createdAt: adjacent?.createdAt ?? createdAt,
      }),
    });
    tr.doc.nodesBetween(from, to, (node, pos) => {
      if (!node.isText) return;
      const segFrom = Math.max(from, pos);
      const segTo = Math.min(to, pos + node.nodeSize);
      if (segFrom >= segTo) return;
      const marked = node.marks.some(
        (m) => m.type.name === 'suggestionInsert' || m.type.name === 'suggestionDelete',
      );
      if (!marked) tr.addMark(segFrom, segTo, mark);
    });
  }
  if (tr.steps.length === 0) return null;
  tr.setMeta(SUGGEST_META, true);
  return tr;
}
