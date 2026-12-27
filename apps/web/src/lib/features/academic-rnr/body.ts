/**
 * The body of an R&R card: three sections under level-two headings, the
 * referee's comment quoted, the authors' response and the change made to
 * the manuscript left empty for the co-authors to write. And the other way:
 * the three sections read back from a body, as its writers left it, by
 * their headings in Korean or English (`sectionsOf`); a section without
 * text is empty, so an unwritten response reads as none.
 */
import type { DocNode } from '$lib/editor/schema.ts';
import { sectionNamed, type BodyHeadings, type SectionKind } from '$lib/logic/rnr-sections.ts';

export {
  HEADINGS_EN,
  HEADINGS_KO,
  sectionNamed,
  type BodyHeadings,
} from '$lib/logic/rnr-sections.ts';

const text = (value: string): DocNode[] => (value === '' ? [] : [{ type: 'text', text: value }]);
const paragraph = (value = ''): DocNode => {
  const content = text(value);
  return content.length > 0 ? { type: 'paragraph', content } : { type: 'paragraph' };
};
const heading = (value: string): DocNode => ({
  type: 'heading',
  attrs: { level: 2 },
  content: text(value),
});

/** A card's body for `comment`: its paragraphs quoted, and two sections to write. */
export function itemBody(comment: string, headings: BodyHeadings): DocNode {
  const paragraphs = comment
    .split(/\n{2,}/)
    .map((one) => one.replace(/\s+/g, ' ').trim())
    .filter((one) => one !== '');
  return {
    type: 'doc',
    content: [
      heading(headings.comment),
      { type: 'blockquote', content: (paragraphs.length > 0 ? paragraphs : ['']).map(paragraph) },
      heading(headings.response),
      paragraph(),
      heading(headings.changes),
      paragraph(),
    ],
  };
}

/** How a body's names read: whom a mention names, what a reference leads to; undefined: not known. */
export interface InlineNames {
  user(userId: string): string | undefined;
  reference(id: string): string | undefined;
}

/** No name known: a mention reads as `@` and the user's id, a reference as its target's id in brackets. */
export const NO_NAMES: InlineNames = { user: () => undefined, reference: () => undefined };

const idOf = (value: unknown): string => (typeof value === 'string' ? value : '');

/**
 * The text of inline nodes: a line break a new line, a formula its source, a
 * mention `@` and the user's name, a reference the title of what it leads
 * to; a name not known is the id, so that no reference or mention leaves a
 * gap in what was written.
 */
function inlineText(nodes: readonly DocNode[] | undefined, names: InlineNames): string {
  return (nodes ?? [])
    .map((node) => {
      if (node.type === 'text') return node.text ?? '';
      if (node.type === 'hardBreak') return '\n';
      if (node.type === 'mention') {
        const userId = idOf(node.attrs?.userId);
        return `@${names.user(userId) ?? userId}`;
      }
      if (node.type === 'reference') {
        const id = idOf(node.attrs?.id);
        return names.reference(id) ?? (id === '' ? '' : `[${id}]`);
      }
      const label = node.attrs?.label ?? node.attrs?.latex ?? node.attrs?.title;
      return typeof label === 'string' ? label : '';
    })
    .join('');
}

/** The blocks whose content is inline: a line of text each. */
const INLINE_BLOCKS: ReadonlySet<string> = new Set([
  'paragraph',
  'heading',
  'codeBlock',
  'detailsSummary',
]);

/** The text of a block, its paragraphs apart by a blank line, a list's items as "- " lines. */
export function blockText(node: DocNode, names: InlineNames = NO_NAMES): string {
  // A toggle's summary is a line like a paragraph: what it says is said, folded or not.
  if (INLINE_BLOCKS.has(node.type)) return inlineText(node.content, names);
  if (node.type === 'blockMath') {
    const latex = node.attrs?.latex;
    return typeof latex === 'string' ? latex : '';
  }
  const children = (node.content ?? [])
    .map((child) => blockText(child, names))
    .filter((one) => one.trim() !== '');
  if (node.type === 'listItem' || node.type === 'taskItem') {
    return children.length > 0 ? `- ${children.join('\n  ')}` : '';
  }
  if (node.type === 'bulletList' || node.type === 'orderedList' || node.type === 'taskList') {
    return children.join('\n');
  }
  if (node.type === 'tableRow') return children.join(' | ');
  if (node.type === 'table') return children.join('\n');
  return children.join('\n\n');
}

export type ItemSections = Record<SectionKind, string>;

/** The three sections of a body: the text under each heading, up to the next heading that names one. */
export function sectionsOf(
  body: DocNode | null | undefined,
  names: InlineNames = NO_NAMES,
): ItemSections {
  const parts: Record<SectionKind, string[]> = { comment: [], response: [], changes: [] };
  let current: SectionKind | undefined;
  for (const node of body?.content ?? []) {
    if (node.type === 'heading') {
      const named = sectionNamed(inlineText(node.content, names));
      if (named) {
        current = named;
        continue;
      }
    }
    if (!current) continue;
    const value = blockText(node, names).trim();
    if (value !== '') parts[current].push(value);
  }
  return {
    comment: parts.comment.join('\n\n'),
    response: parts.response.join('\n\n'),
    changes: parts.changes.join('\n\n'),
  };
}
