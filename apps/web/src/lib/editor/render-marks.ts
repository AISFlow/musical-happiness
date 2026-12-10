/**
 * Read-only mark ordering and safe HTML attributes for `render.ts` (`BodyView`).
 */
import { isAllowedHref, type DocMark } from './schema.ts';
import { parseSuggestionMeta } from './schema-rules.ts';

/**
 * The marks in the order the editor nests them, outermost first. The stored
 * order of marks has no meaning; the editor sorts them like this.
 */
const MARK_ORDER = [
  'diff',
  'link',
  'bold',
  'italic',
  'strike',
  'code',
  'inlineComment',
  'suggestionInsert',
  'suggestionDelete',
];

const MARK_TAGS: Record<string, string> = {
  bold: 'strong',
  italic: 'em',
  strike: 's',
  code: 'code',
};

const CHANGE_TAGS: Record<string, string> = {
  added: 'ins',
  removed: 'del',
  format: 'span',
  break: 'span',
};

/** A mark as it is drawn: the element, and what tells it from its neighbour. */
export interface DrawnMark {
  /** Two neighbouring texts share one element when this is equal. */
  key: string;
  tag: string;
  href?: string;
  /** Of a change: `data-change`. */
  change?: string;
  /** Additional safe HTML attributes (`data-*`, `class`). */
  attrs?: Record<string, string>;
}

function objectsIn<T extends object>(list: unknown): T[] {
  if (!Array.isArray(list)) return [];
  return (list as unknown[]).filter(
    (member): member is T => typeof member === 'object' && member !== null,
  );
}

/**
 * The marks that are drawn around a piece of inline content, outermost first.
 */
export function drawnMarks(marks: unknown): DrawnMark[] {
  const drawn: (DrawnMark & { rank: number })[] = [];
  for (const mark of objectsIn<DocMark>(marks)) {
    const rank = MARK_ORDER.indexOf(mark.type);
    if (rank < 0 || drawn.some((other) => other.rank === rank)) continue;
    if (mark.type === 'diff') {
      const change = mark.attrs?.change;
      const tag = typeof change === 'string' ? CHANGE_TAGS[change] : undefined;
      if (tag && typeof change === 'string')
        drawn.push({ rank, key: `diff ${change}`, tag, change });
      continue;
    }
    if (mark.type === 'link') {
      const href = mark.attrs?.href;
      if (isAllowedHref(href)) drawn.push({ rank, key: `link ${href}`, tag: 'a', href });
      continue;
    }
    if (mark.type === 'inlineComment') {
      const threadId = mark.attrs?.threadId;
      if (typeof threadId === 'string' && threadId !== '') {
        drawn.push({
          rank,
          key: `inlineComment ${threadId}`,
          tag: 'span',
          attrs: { 'data-inline-comment-thread': threadId, class: 'inline-comment-mark' },
        });
      }
      continue;
    }
    if (mark.type === 'suggestionInsert' || mark.type === 'suggestionDelete') {
      const parsed = parseSuggestionMeta(mark.attrs?.meta, true);
      if (parsed) {
        const isIns = mark.type === 'suggestionInsert';
        drawn.push({
          rank,
          key: `${mark.type} ${parsed.suggestionId} ${parsed.authorId} ${parsed.createdAt}`,
          tag: isIns ? 'ins' : 'del',
          attrs: {
            'data-author-id': parsed.authorId,
            'data-created-at': parsed.createdAt,
            'data-suggestion-id': parsed.suggestionId,
            [isIns ? 'data-suggestion-insert' : 'data-suggestion-delete']: '',
            class: isIns ? 'suggestion-insert' : 'suggestion-delete',
          },
        });
      }
      continue;
    }
    const tag = MARK_TAGS[mark.type];
    if (tag) drawn.push({ rank, key: mark.type, tag });
  }
  return drawn.sort((a, b) => a.rank - b.rank);
}
