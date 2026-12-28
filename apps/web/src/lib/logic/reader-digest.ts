/**
 * An article and its highlights as Markdown, to paste into a page or to keep as a file: where
 * it is from, how far it was read, then the passages by their colour, each with its note under
 * it. The same input gives the same text. What a page or a person wrote is text in it, never
 * markup, and an address is a link only where it is http(s).
 */
import { dateOfInstant } from './dates.ts';

/** `href` where it is an http(s) address, as the browser reads it; otherwise nothing. */
export function safeHref(href: string): string | undefined {
  try {
    const url = new URL(href);
    return url.protocol === 'https:' || url.protocol === 'http:' ? url.href : undefined;
  } catch {
    return undefined;
  }
}

/** What is said of an article where it is cited. */
export interface CitedArticle {
  readonly title: string;
  readonly url: string;
  readonly canonicalUrl: string;
  readonly siteName: string;
  readonly author: string;
  readonly publishedAt: number | null;
  readonly createdAt: number;
}

/** A highlight as it is quoted. */
export interface CitedPassage {
  readonly quoteText: string;
  readonly note: string;
  readonly color: string;
  readonly startOffset: number;
}

/** Where an article is: its own address first, then the one it was kept by. */
export const sourceOf = (article: Pick<CitedArticle, 'url' | 'canonicalUrl'>): string | undefined =>
  safeHref(article.canonicalUrl) ?? safeHref(article.url);

/** A name as one line: a title may hold the line breaks of its page. */
export const oneLine = (text: string): string => text.replace(/[\s\p{Cc}]+/gu, ' ').trim();

/** The highlights in the order of the text. */
export const inTextOrder = <T extends { readonly startOffset: number }>(all: readonly T[]): T[] =>
  [...all].sort((a, b) => a.startOffset - b.startOffset);

/** The lines of `text`, each quoted. */
const quoted = (text: string): string[] =>
  text
    .trim()
    .split(/\r?\n/)
    .map((line) => `> ${line}`);

/**
 * `text` with what Markdown would read as markup escaped: what a page or a note says is text.
 * At the start of a line that is a heading (`#`, or `=` and `-` under a text), an item of a list
 * (`-`, `+`, `1.`, `1)`) and the spaces that make a line code, which are left out. An `&` is
 * escaped where it would begin a character reference (`&copy;`), and left as it is elsewhere.
 */
const asText = (text: string): string =>
  text.replace(
    /^[ \t]*(?:([-+=#])|(\d{1,9})([.)])(?=\s|$))|^[ \t]+|[\\`*_[\]<>~$]|&(?=#?\w+;)/gm,
    (found: string, sign?: string, number?: string, stop?: string) => {
      if (sign !== undefined) return `\\${sign}`;
      if (number !== undefined) return `${number}\\${stop ?? ''}`;
      return found.trim() && `\\${found}`;
    },
  );

/** `[label](url)`, whatever both hold; the label alone where the address is no http(s) one. */
function linkMarkdown(label: string, url: string): string {
  const words = asText(oneLine(label));
  const href = safeHref(url);
  if (href === undefined) return words;
  const kept = href
    .replaceAll('\\', '%5C')
    .replaceAll('(', '%28')
    .replaceAll(')', '%29')
    .replace(/&(?=#?\w+;)/g, '\\&');
  return `[${words}](${kept})`;
}

/** The quote of a passage in Markdown: `> quote — [title](url)`. */
export function quoteMarkdown(quote: string, title: string, url: string): string {
  const lines = quoted(asText(quote));
  const last = lines.pop() ?? '>';
  return [...lines, `${last} — ${linkMarkdown(title, url)}`].join('\n');
}

export interface DigestOptions {
  /** What each fact of the article is called, in the reader's language. */
  readonly words: Readonly<Record<'source' | 'author' | 'published' | 'saved' | 'read', string>>;
  /** The colours in the order they are listed, with their names. */
  readonly colors: readonly { readonly color: string; readonly name: string }[];
  readonly timeZone: string;
  /** How far the article was read, 0 to 1; left out where it is not known. */
  readonly progress?: number | undefined;
}

/** What is known of the article, a line for each. */
function factsOf(article: CitedArticle, options: DigestOptions): string {
  const { words, timeZone, progress } = options;
  const href = sourceOf(article);
  const site = oneLine(article.siteName);
  const from = href ? linkMarkdown(site || new URL(href).hostname, href) : asText(site);
  const facts: [string, string][] = [
    [words.source, from],
    [words.author, asText(oneLine(article.author))],
    [
      words.published,
      article.publishedAt === null ? '' : dateOfInstant(article.publishedAt, timeZone),
    ],
    [words.saved, dateOfInstant(article.createdAt, timeZone)],
    [words.read, progress === undefined ? '' : `${Math.round(progress * 100)}%`],
  ];
  return facts.flatMap(([name, value]) => (value ? [`- ${name}: ${value}`] : [])).join('\n');
}

/** A note under its quote, set in from it. */
const noted = (note: string): string =>
  asText(note.trim())
    .split(/\r?\n/)
    .map((line) => (line ? `  ${line}` : line))
    .join('\n');

export function digestMarkdown(
  article: CitedArticle,
  passages: readonly CitedPassage[],
  options: DigestOptions,
): string {
  const listed = inTextOrder(passages);
  const groups = options.colors.flatMap(({ color, name }) => {
    const ofColor = listed.filter((passage) => passage.color === color);
    if (ofColor.length === 0) return [];
    const parts = ofColor.flatMap(({ quoteText, note }) => [
      quoted(asText(quoteText)).join('\n'),
      ...(note.trim() ? [noted(note)] : []),
    ]);
    return [`## ${asText(name)}`, ...parts];
  });
  // A `#` after a space at the end of a heading would close it, and be left out.
  const title = asText(oneLine(article.title)).replace(/ (?=#+$)/, ' \\');
  return `${[`# ${title}`, factsOf(article, options), ...groups].join('\n\n')}\n`;
}

/** How much of a title the name of a file keeps, in letters. */
const SLUG_LETTERS = 60;

/** The name a digest is saved under: `한글 제목: A/B?` is `한글-제목-a-b-highlights.md`. */
export function digestFileName(title: string): string {
  const words = title
    .normalize('NFC')
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\p{M}]+/gu, '-')
    .replace(/^-/, '');
  const slug = Array.from(words).slice(0, SLUG_LETTERS).join('').replace(/-$/, '');
  return `${slug || 'article'}-highlights.md`;
}
