/**
 * Pure inspection and atomic Accept/Reject transaction helpers for `Suggest Edits`
 * (`suggestionInsert` / `suggestionDelete`) marks synced live over Yjs.
 */
import type { Mark as ProseMirrorMark, Node as ProseMirrorNode } from '@tiptap/pm/model';
import type { Transaction } from '@tiptap/pm/state';

import { parseSuggestionMeta, type ParsedSuggestionMeta } from './schema-rules.ts';

export const SUGGEST_META = 'fvoci-suggest-edits';

export interface DocumentSuggestion {
  id: string;
  kind: 'insert' | 'delete' | 'replace';
  authorId: string;
  createdAt: string;
  insertedText: string;
  deletedText: string;
  from: number;
  to: number;
}

export function metaOfSuggestionMark(mark: ProseMirrorMark): ParsedSuggestionMeta | undefined {
  return parseSuggestionMeta(mark.attrs.meta, true);
}

/** Lists every distinct suggestion in `doc`, grouped by `suggestionId` in document order. */
export function listSuggestions(doc: ProseMirrorNode): DocumentSuggestion[] {
  const byId = new Map<string, DocumentSuggestion>();
  doc.descendants((node, pos) => {
    if (!node.isText || !node.text) return;
    for (const mark of node.marks) {
      if (mark.type.name !== 'suggestionInsert' && mark.type.name !== 'suggestionDelete') continue;
      const parsed = metaOfSuggestionMark(mark);
      if (!parsed) continue;
      const isIns = mark.type.name === 'suggestionInsert';
      const existing = byId.get(parsed.suggestionId);
      if (existing) {
        if (isIns) existing.insertedText += node.text;
        else existing.deletedText += node.text;
        existing.to = Math.max(existing.to, pos + node.nodeSize);
        if (existing.insertedText && existing.deletedText) existing.kind = 'replace';
      } else {
        byId.set(parsed.suggestionId, {
          id: parsed.suggestionId,
          kind: isIns ? 'insert' : 'delete',
          authorId: parsed.authorId,
          createdAt: parsed.createdAt,
          insertedText: isIns ? node.text : '',
          deletedText: isIns ? '' : node.text,
          from: pos,
          to: pos + node.nodeSize,
        });
      }
    }
  });
  return [...byId.values()];
}

interface MarkedSpan {
  id: string;
  from: number;
  to: number;
  kind: 'insert' | 'delete';
  mark: ProseMirrorMark;
}

function collectSuggestionSpans(doc: ProseMirrorNode, suggestionId?: string): MarkedSpan[] {
  const spans: MarkedSpan[] = [];
  doc.descendants((node, pos) => {
    if (!node.isText) return;
    for (const mark of node.marks) {
      if (mark.type.name !== 'suggestionInsert' && mark.type.name !== 'suggestionDelete') continue;
      const parsed = metaOfSuggestionMark(mark);
      if (!parsed) continue;
      if (suggestionId !== undefined && parsed.suggestionId !== suggestionId) continue;
      spans.push({
        id: parsed.suggestionId,
        from: pos,
        to: pos + node.nodeSize,
        kind: mark.type.name === 'suggestionInsert' ? 'insert' : 'delete',
        mark,
      });
    }
  });
  return spans;
}

/**
 * Whether what lies between two spans of one suggestion goes with them: nothing but the
 * edges of blocks (no letter, no node of its own), none of them a block that keeps to
 * itself (a cell of a table). The edit that left both took the break between them: a cut
 * over two paragraphs, a paste of several.
 */
function goesBetween(doc: ProseMirrorNode, from: number, to: number): boolean {
  if (doc.textBetween(from, to, '', '\ufffc') !== '') return false;
  const $from = doc.resolve(from);
  const $to = doc.resolve(to);
  const shared = $from.sharedDepth(to);
  for (const $pos of [$from, $to]) {
    for (let depth = shared + 1; depth <= $pos.depth; depth += 1) {
      if ($pos.node(depth).type.spec.isolating) return false;
    }
  }
  return true;
}

function resolveSuggestions(
  tr: Transaction,
  action: 'accept' | 'reject',
  suggestionId?: string,
): boolean {
  const spans = collectSuggestionSpans(tr.doc, suggestionId);
  if (spans.length === 0) return false;
  const goes = (span: MarkedSpan): boolean => (action === 'accept') === (span.kind === 'delete');
  // What goes, as ranges: one over the spans of a suggestion with only breaks between.
  const ranges: { id: string; from: number; to: number }[] = [];
  for (const span of spans) {
    if (!goes(span)) continue;
    const last = ranges.at(-1);
    if (last?.id === span.id && goesBetween(tr.doc, last.to, span.from)) last.to = span.to;
    else ranges.push({ id: span.id, from: span.from, to: span.to });
  }
  // Marks first, then the ranges from the end: neither moves what is still to be done.
  for (const span of spans) {
    if (!goes(span)) tr.removeMark(span.from, span.to, span.mark);
  }
  for (const range of ranges.reverse()) tr.delete(range.from, range.to);
  tr.setMeta(SUGGEST_META, true);
  return true;
}

/** Accepts one suggestion: unwraps its insertions and deletes its deletions. */
export function acceptSuggestion(tr: Transaction, suggestionId: string): boolean {
  return resolveSuggestions(tr, 'accept', suggestionId);
}

/** Rejects one suggestion: removes its insertions and restores its deletions. */
export function rejectSuggestion(tr: Transaction, suggestionId: string): boolean {
  return resolveSuggestions(tr, 'reject', suggestionId);
}

/** Accepts every suggestion in `tr.doc` in one atomic ProseMirror transaction. */
export function acceptAllSuggestions(tr: Transaction): boolean {
  return resolveSuggestions(tr, 'accept');
}

/** Rejects every suggestion in `tr.doc` in one atomic ProseMirror transaction. */
export function rejectAllSuggestions(tr: Transaction): boolean {
  return resolveSuggestions(tr, 'reject');
}
