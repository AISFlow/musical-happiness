/**
 * The marks Markdown writes in HTML: `<strong>`, `<em>` and `<del>`.
 *
 * Markdown closes no `**` between a sign and a letter, and Korean writes a
 * particle right after the word in bold: `**중요!**는` is asterisks to every
 * reader of it, and `<strong>중요!</strong>는` is bold. The copy of a body
 * writes such a mark so (markdown-inline.ts), and markdown.ts reads it back.
 *
 * Only the bare tags are marks, each pair around something in one run of a
 * line. A tag with an attribute, one without its other, a pair around nothing
 * and every other tag stay the text they are.
 */
import type { Token } from 'marked';

import { tagAt } from '../logic/markdown-html.ts';
import type { DocMark } from './schema.ts';

type TaggedMark = 'bold' | 'italic' | 'strike';

/** The name of the tag of each mark that has one. */
export const MARK_TAGS: Readonly<Record<TaggedMark, string>> = {
  bold: 'strong',
  italic: 'em',
  strike: 'del',
};

const TYPES = Object.keys(MARK_TAGS) as TaggedMark[];

interface MarkTag {
  readonly type: TaggedMark;
  readonly closes: boolean;
  /** Whether it is its name alone, without an attribute, a space or a capital. */
  readonly bare: boolean;
}

/** The tag of a mark that a token is, bare or not; none for any other token. */
function tagOf(token: Token): MarkTag | undefined {
  const tag = token.type === 'html' ? tagAt(token.raw, 0) : undefined;
  const type = TYPES.find((each) => MARK_TAGS[each] === tag?.name);
  if (!tag || !type) return undefined;
  const bare = token.raw === `<${tag.closing ? '/' : ''}${tag.name}>`;
  return { type, closes: tag.closing, bare };
}

export function withMark(marks: readonly DocMark[], mark: DocMark): readonly DocMark[] {
  return marks.some((existing) => existing.type === mark.type) ? marks : [...marks, mark];
}

/**
 * Where the tags that are a mark stand: a bare pair. A closing one takes the nearest of its name
 * still open, bare or not, so that the tag of a pair with an attribute closes no other; those
 * opened since have no other. It looks for one only where one is, so that each tag is passed
 * once, however many there are.
 */
function pairedTags(tokens: readonly Token[]): ReadonlySet<number> {
  const paired = new Set<number>();
  const open: (MarkTag & { at: number })[] = [];
  const standing = { bold: 0, italic: 0, strike: 0 };
  for (const [at, token] of tokens.entries()) {
    const tag = tagOf(token);
    if (tag && !tag.closes) {
      open.push({ ...tag, at });
      standing[tag.type] += 1;
    }
    while (tag?.closes && standing[tag.type] > 0) {
      const last = open.pop();
      if (!last) break;
      standing[last.type] -= 1;
      if (last.type !== tag.type) continue;
      if (last.bare && tag.bare && last.at < at - 1) paired.add(last.at).add(at);
      break;
    }
  }
  return paired;
}

/**
 * The marks each of the tokens of a line has: `outside`, and those of the pairs of tags it is
 * between. None for a tag of a pair, which is no text.
 */
export function marksByTags(
  tokens: readonly Token[],
  outside: readonly DocMark[],
): (readonly DocMark[] | undefined)[] {
  const paired = pairedTags(tokens);
  const depth = { bold: 0, italic: 0, strike: 0 };
  let marks = outside;
  return tokens.map((token, at) => {
    const tag = paired.has(at) ? tagOf(token) : undefined;
    if (!tag) return marks;
    depth[tag.type] += tag.closes ? -1 : 1;
    marks = TYPES.filter((type) => depth[type] > 0).reduce<readonly DocMark[]>(
      (all, type) => withMark(all, { type }),
      outside,
    );
    return undefined;
  });
}
