/**
 * The text of a Word (`.docx`) or Hangul (`.hwpx`) document, a paragraph a
 * line and a blank line between paragraphs, as the letter's parser reads
 * text. A paragraph of an automatic list starts with what the list shows
 * before it as the parser knows it ("1. " for a numbered one, "- " for a
 * bulleted one): neither format writes the number into the text. Only the
 * text is read, by a scan of the tags: no part is built as a tree, a
 * document type (`<!DOCTYPE`) is refused, and only XML's own entities and
 * character references are read.
 */
import { openPackage, partNames, partText, type Package } from './zip-read.ts';

const ENTITY = /&(?:#(\d{1,7})|#x([0-9a-fA-F]{1,6})|(lt|gt|amp|quot|apos));/g;
const NAMED: Record<string, string> = { lt: '<', gt: '>', amp: '&', quot: '"', apos: "'" };

function decoded(raw: string): string {
  return raw.replace(ENTITY, (_, decimal: string, hex: string, name: string) => {
    if (name) return NAMED[name] ?? '';
    const code = decimal ? Number(decimal) : parseInt(hex, 16);
    return code > 0 && code <= 0x10ffff ? String.fromCodePoint(code) : '';
  });
}

/** A tag or a run of text of a part. */
const TOKEN =
  /<(\/?)([A-Za-z_][\w.-]*:)?([A-Za-z_][\w.-]*)((?:[^>"']|"[^"]*"|'[^']*')*?)(\/?)>|<!--[\s\S]*?-->|<\?[\s\S]*?\?>|<!\[CDATA\[([\s\S]*?)\]\]>|([^<]+)/g;

function attribute(attributes: string, local: string): string | undefined {
  const match = new RegExp(`(?:^|\\s)(?:[\\w.-]+:)?${local}\\s*=\\s*("([^"]*)"|'([^']*)')`).exec(
    attributes,
  );
  return match ? decoded(match[2] ?? match[3] ?? '') : undefined;
}

/** How a format names its paragraphs, its text, and what marks a list. */
interface Reading {
  paragraph: string;
  text: string;
  tab: readonly string[];
  lineBreak: readonly string[];
  /** What a paragraph starts with, from a tag inside it (and its attributes); undefined: nothing. */
  mark: (local: string, attributes: string) => string | undefined;
}

/** The paragraphs of `xml`, a line each. */
export function paragraphsOf(xml: string, reading: Reading): string[] {
  if (/<!DOCTYPE/i.test(xml)) return [];
  const out: string[] = [];
  const open: { text: string; mark: string }[] = [];
  let inText = 0;
  for (const token of xml.matchAll(TOKEN)) {
    const [, closing, , local = '', attributes = '', selfClosing, cdata, raw] = token;
    const current = open.at(-1);
    if (raw !== undefined || cdata !== undefined) {
      if (current && inText > 0) current.text += cdata ?? decoded(raw ?? '');
      continue;
    }
    if (local === reading.paragraph) {
      if (closing) {
        const done = open.pop();
        if (done) out.push(`${done.mark}${done.text}`.replace(/[ \t]+/g, ' ').trim());
      } else if (!selfClosing) open.push({ text: '', mark: '' });
      continue;
    }
    if (local === reading.text && !selfClosing) inText += closing ? -1 : 1;
    if (!current || closing) continue;
    if (reading.tab.includes(local)) current.text += ' ';
    else if (reading.lineBreak.includes(local)) current.text += '\n';
    const mark = reading.mark(local, attributes);
    if (mark !== undefined && current.mark === '') current.mark = mark;
  }
  return out;
}

/** Word's list formats, by `numId`: whether its first level is bulleted. */
function wordBullets(numbering: string | undefined): (numId: string) => boolean {
  if (!numbering) return () => false;
  const bulletAbstract = new Set<string>();
  for (const abstract of numbering.matchAll(
    /<w:abstractNum\b([^>]*)>([\s\S]*?)<\/w:abstractNum>/g,
  )) {
    const id = attribute(abstract[1] ?? '', 'abstractNumId');
    const first = /<w:lvl\b[^>]*w:ilvl="0"[^>]*>([\s\S]*?)<\/w:lvl>/.exec(abstract[2] ?? '');
    const format = /<w:numFmt\b([^>]*)\/?>/.exec(first?.[1] ?? '');
    if (id !== undefined && attribute(format?.[1] ?? '', 'val') === 'bullet')
      bulletAbstract.add(id);
  }
  const bulleted = new Set<string>();
  for (const num of numbering.matchAll(/<w:num\b([^>]*)>([\s\S]*?)<\/w:num>/g)) {
    const id = attribute(num[1] ?? '', 'numId');
    const abstract = /<w:abstractNumId\b([^>]*)\/?>/.exec(num[2] ?? '');
    if (id !== undefined && bulletAbstract.has(attribute(abstract?.[1] ?? '', 'val') ?? '')) {
      bulleted.add(id);
    }
  }
  return (numId) => bulleted.has(numId);
}

async function docxText(pkg: Package): Promise<string | undefined> {
  const document = await partText(pkg, 'word/document.xml');
  if (document === undefined) return undefined;
  const bullet = wordBullets(await partText(pkg, 'word/numbering.xml'));
  /** The level of the list the paragraph read last is in (`w:ilvl` comes before `w:numId`). */
  let level = '0';
  const paragraphs = paragraphsOf(document, {
    paragraph: 'p',
    text: 't',
    tab: ['tab'],
    lineBreak: ['br', 'cr'],
    mark: (local, attributes) => {
      if (local === 'ilvl') level = attribute(attributes, 'val') ?? '0';
      if (local !== 'numId') return undefined;
      const [id, at] = [attribute(attributes, 'val') ?? '0', level];
      level = '0';
      if (id === '0') return undefined;
      // A level under the first is a point of the item above it.
      return at !== '0' || bullet(id) ? '- ' : '1. ';
    },
  });
  return paragraphs.join('\n\n');
}

/** Hangul's paragraph shapes that number or bullet a paragraph, by id. */
function hangulLists(header: string | undefined): Map<string, string> {
  const marks = new Map<string, string>();
  for (const shape of (header ?? '').matchAll(/<hh:paraPr\b([^>]*)>([\s\S]*?)<\/hh:paraPr>/g)) {
    const id = attribute(shape[1] ?? '', 'id');
    const heading = /<hh:heading\b([^>]*)\/?>/.exec(shape[2] ?? '');
    const type = attribute(heading?.[1] ?? '', 'type');
    if (id === undefined) continue;
    if (type === 'NUMBER' || type === 'OUTLINE') marks.set(id, '1. ');
    else if (type === 'BULLET') marks.set(id, '- ');
  }
  return marks;
}

async function hwpxText(pkg: Package): Promise<string | undefined> {
  const sections = partNames(pkg)
    .filter((name) => /^Contents\/section\d+\.xml$/.test(name))
    .sort((a, b) => Number(/\d+/.exec(a)?.[0]) - Number(/\d+/.exec(b)?.[0]));
  if (sections.length === 0) return undefined;
  const lists = hangulLists(await partText(pkg, 'Contents/header.xml'));
  const texts: string[] = [];
  for (const name of sections) {
    const xml = await partText(pkg, name);
    if (xml === undefined) return undefined;
    // A paragraph's shape is on its own start tag: it is read as a mark of the paragraph.
    const marked = xml.replace(
      /<hp:p\b([^>]*?)(\/?)>/g,
      (whole, attributes: string, empty: string) => {
        const mark = lists.get(attribute(attributes, 'paraPrIDRef') ?? '');
        return empty || !mark
          ? whole
          : `${whole}<hp:listMark kind="${mark === '- ' ? 'b' : 'n'}"/>`;
      },
    );
    const paragraphs = paragraphsOf(marked, {
      paragraph: 'p',
      text: 't',
      tab: ['tab'],
      lineBreak: ['lineBreak'],
      mark: (local, attributes) =>
        local === 'listMark' ? (attribute(attributes, 'kind') === 'b' ? '- ' : '1. ') : undefined,
    });
    texts.push(paragraphs.join('\n\n'));
  }
  return texts.join('\n\n');
}

/** The text of the package `bytes` is, as `kind`; undefined when it cannot be read. */
export async function packageText(
  bytes: Uint8Array,
  kind: 'docx' | 'hwpx',
): Promise<string | undefined> {
  const pkg = openPackage(bytes);
  if (!pkg) return undefined;
  return kind === 'docx' ? docxText(pkg) : hwpxText(pkg);
}
