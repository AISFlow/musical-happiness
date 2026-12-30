/**
 * The headings of a page of a published site, as its outline lists them beside it, and
 * the element each is drawn as. A heading is found by its place among the headings the
 * page's body draws, the empty ones too, and only within the body: the page's title
 * above it and an empty heading in it move none of the others.
 */
import { HEADING_TAGS } from '$lib/editor/render.ts';
import { headingSlugs } from '$lib/logic/public-site-anchors.ts';
import { foldText } from '$lib/logic/wiki-text-match.ts';

/** A heading of the outline: its text, its level, its address, and where the body draws it. */
export interface OutlineHeading {
  text: string;
  level: number;
  /** Its place among the headings the body draws, the empty ones too. */
  at: number;
  /**
   * What an address calls it after the `#`. The element drawn has no such `id`: it could
   * be the one of something of the page around it, so an address is looked up here.
   */
  slug: string;
}

/** What the body draws its headings as. */
const DRAWN = Object.values(HEADING_TAGS).join(', ');

/** The text of a node and of everything in it. */
function textOf(node: unknown): string {
  if (typeof node !== 'object' || node === null) return '';
  const { text, content } = node as { text?: unknown; content?: unknown };
  if (typeof text === 'string') return text;
  return Array.isArray(content) ? content.map(textOf).join('') : '';
}

/**
 * The headings of a body that have text, in their order. One of a level the body does
 * not draw as a heading (the validator refuses it) is none.
 */
export function headingsOf(doc: unknown): OutlineHeading[] {
  const found: Omit<OutlineHeading, 'slug'>[] = [];
  let drawn = 0;
  const walk = (node: unknown): void => {
    if (typeof node !== 'object' || node === null) return;
    const { type, attrs, content } = node as { type?: unknown; attrs?: unknown; content?: unknown };
    if (type === 'heading') {
      const level = (attrs as { level?: unknown } | undefined)?.level;
      if (typeof level !== 'number' || HEADING_TAGS[level] === undefined) return;
      const at = drawn++;
      const text = textOf(node).trim();
      if (text) found.push({ text, level, at });
      return;
    }
    if (Array.isArray(content)) content.forEach(walk);
  };
  walk(doc);
  const slugs = headingSlugs(found.map((heading) => heading.text));
  return found.map((heading, place) => ({ ...heading, slug: slugs[place] ?? '' }));
}

/** What a section says: the place its heading is drawn at, none for what is before the first. */
interface Section {
  at: number | undefined;
  text: string;
}

/** Whether a text with `marks` is a suggested insertion, which nobody accepted yet. */
const isSuggested = (marks: unknown): boolean =>
  Array.isArray(marks) &&
  marks.some((mark) => (mark as { type?: unknown } | null)?.type === 'suggestionInsert');

/**
 * The sections of a body, each with the words the server searches in it (`plain_text` in
 * crates/model/src/allowlist/text.rs): its formulas too, and no suggested insertion.
 */
function sectionsOf(doc: unknown): Section[] {
  let last: Section = { at: undefined, text: '' };
  const sections = [last];
  let drawn = 0;
  const walk = (node: unknown): void => {
    if (typeof node !== 'object' || node === null) return;
    const { type, text, marks, attrs, content } = node as Record<string, unknown>;
    const { level, latex } = (attrs ?? {}) as { level?: unknown; latex?: unknown };
    if (type === 'heading' && typeof level === 'number' && HEADING_TAGS[level] !== undefined) {
      last = { at: drawn++, text: '' };
      sections.push(last);
    }
    if (typeof text === 'string' && !isSuggested(marks)) last.text += text;
    if (typeof latex === 'string') last.text += latex;
    if (Array.isArray(content)) content.forEach(walk);
    if (type === 'hardBreak' || type === 'blockMath' || content !== undefined) last.text += '\n';
  };
  walk(doc);
  return sections;
}

/**
 * Where to open a page found by `words`: the place of the heading over the first section
 * that has the most of them. None where that is the page's beginning, or none has any.
 */
export function sectionHolding(doc: unknown, words: readonly string[]): number | undefined {
  const wanted = words.map(foldText);
  let best: { at: number | undefined; held: number } = { at: undefined, held: 0 };
  for (const { at, text } of sectionsOf(doc)) {
    const folded = foldText(text);
    const held = wanted.filter((word) => folded.includes(word)).length;
    if (held > best.held) best = { at, held };
  }
  return best.at;
}

/** What `body`, the element the body is drawn into, has its headings drawn as: each at its `at`. */
export function headingElements(body: ParentNode): NodeListOf<HTMLElement> {
  return body.querySelectorAll<HTMLElement>(DRAWN);
}

/**
 * Scrolls to what `heading` is drawn as in `body`, and opens the toggles it is in: a body
 * is drawn with each of them closed, and nothing in a closed one can be scrolled to. The
 * focus goes there too where it is `focused`, so that what is tabbed to next is the section.
 */
export function revealHeading(
  body: ParentNode | undefined,
  heading: Pick<OutlineHeading, 'at'>,
  { behavior = 'auto', focused = false }: { behavior?: ScrollBehavior; focused?: boolean } = {},
): void {
  const element = body && headingElements(body)[heading.at];
  if (!element) return;
  let toggle = element.closest('details');
  while (toggle) {
    toggle.open = true;
    toggle = toggle.parentElement?.closest('details') ?? null;
  }
  if (focused) {
    element.tabIndex = -1;
    element.focus({ preventScroll: true });
  }
  element.scrollIntoView({ block: 'start', behavior });
}
