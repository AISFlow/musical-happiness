/**
 * What a transclusion shows of a body, and whether it is shown at all:
 *
 * - the headings of a body (`headingsOf`), which `![[…#` offers and a
 *   preview outlines: those of the document itself, in order, as the
 *   outline of a page lists them;
 * - the part of a body below one of them (`sectionOf`): the heading and
 *   what follows it, up to the next heading of its level or above. The
 *   first heading whose words are the ones named is the one; a body without
 *   it shows nothing (the heading was renamed or taken away);
 * - whether a transclusion is drawn where it stands (`transclusionVerdict`):
 *   not inside what it shows itself, however deep (a cycle: a page that
 *   shows a page that shows it), and not past `MAX_TRANSCLUSION_NESTING`
 *   transclusions one inside the other, where what is shown is a link;
 * - the words a preview shows (`previewText`).
 *
 * Nothing here reads: the caller has the body, read for the reader.
 */
import { plainText } from './body-text.ts';
import type { DocNode } from './schema.ts';
export {
  MAX_TRANSCLUSION_NESTING,
  transclusionVerdict,
  type TransclusionVerdict,
} from './transclusion-verdict.ts';

/** About how many letters a preview shows of a body. */
export const PREVIEW_LETTERS = 600;

/** A heading of a body: its level (1 to 3) and its words. */
export interface BodyHeading {
  readonly level: number;
  readonly text: string;
}

/** Turns a mentioned user's identifier into the words shown for them. */
export type MentionLabel = (userId: string) => string;

/** The words of a heading, as the reader sees them. */
function wordsOf(node: DocNode, mentionLabel?: MentionLabel): string {
  return plainText(node, mentionLabel).replace(/\s+/g, ' ').trim();
}

function levelOf(node: DocNode): number {
  const level = Number(node.attrs?.level ?? 1);
  return Number.isInteger(level) && level >= 1 ? level : 1;
}

/** The headings of the document itself that have words, in order. */
export function headingsOf(
  doc: DocNode | null | undefined,
  mentionLabel?: MentionLabel,
): BodyHeading[] {
  return (doc?.content ?? [])
    .filter((node) => node.type === 'heading')
    .map((node) => ({ level: levelOf(node), text: wordsOf(node, mentionLabel) }))
    .filter((heading) => heading.text !== '');
}

/**
 * The heading named and the blocks below it up to the next heading of its
 * level or above; nothing where the document has no such heading. Words are
 * compared as the reader sees them, the spaces at their edges left out.
 */
export function sectionOf(
  doc: DocNode | null | undefined,
  heading: string,
  mentionLabel?: MentionLabel,
): DocNode[] | undefined {
  const blocks = doc?.content ?? [];
  const wanted = heading.replace(/\s+/g, ' ').trim();
  const start = blocks.findIndex(
    (node) => node.type === 'heading' && wordsOf(node, mentionLabel) === wanted,
  );
  const found = blocks[start];
  if (!found || wanted === '') return undefined;
  const level = levelOf(found);
  const after = blocks.findIndex(
    (node, index) => index > start && node.type === 'heading' && levelOf(node) <= level,
  );
  return blocks.slice(start, after === -1 ? blocks.length : after);
}

/** The words of a body a preview shows: about `letters` of them, cut at a word where it can be. */
export function previewText(
  doc: DocNode | null | undefined,
  letters = PREVIEW_LETTERS,
  mentionLabel?: MentionLabel,
): string {
  if (!doc) return '';
  const text = plainText(doc, mentionLabel)
    .replace(/\n{2,}/g, '\n')
    .trim();
  if (text.length <= letters) return text;
  const cut = text.slice(0, letters);
  const space = cut.lastIndexOf(' ');
  return `${(space > letters * 0.8 ? cut.slice(0, space) : cut).trimEnd()}…`;
}
