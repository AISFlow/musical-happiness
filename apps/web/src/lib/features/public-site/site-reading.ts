/**
 * How long a page of a published site takes to read, and the page as Markdown to paste
 * elsewhere. Both are read from the body as the server sends it, without the editor.
 */
import { buildAttachmentLookup } from '$lib/editor/attachments-markdown.ts';
import { markdownCopyOf, type CopyNames } from '$lib/editor/markdown-copy.ts';
import { validateDoc, type DocNode } from '$lib/editor/schema.ts';
import { markdownText } from '$lib/logic/view-markdown.ts';

export interface Reading {
  /** Letters, spaces with them; an emoji of one code point is one. */
  readonly characters: number;
  readonly words: number;
  /** In whole minutes; 0 for a page without words. */
  readonly minutes: number;
}

/**
 * The pace of the line under the editor (doc-stats.ts), which has a page of words that Korean
 * endings stand on shorter: it counts the endings alone.
 */
const LETTERS_A_MINUTE = 500;
const SPELLED_A_MINUTE = 220;

/** Ideographs and kana: no space tells where a word of them ends, so each counts as one. */
const UNSPACED = String.raw`\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}`;
const HANGUL = String.raw`\p{Script=Hangul}`;
/** Letters and digits with none of `apart` in them, together with what joins them (`don't`, `3.14`). */
function joined(apart: string): string {
  const run = String.raw`(?:(?![${apart}])[\p{L}\p{N}\p{M}])+`;
  return `${run}(?:['’.,_-]${run})*`;
}
/** A word: one of those letters, or what stands together between spaces. */
const WORD = new RegExp(`[${UNSPACED}]|${joined(UNSPACED)}`, 'gu');
/** A letter read by itself, as Korean, Japanese and Chinese are. */
const LETTER = new RegExp(`[${UNSPACED}${HANGUL}]`, 'gu');
/** A word read as one, also where a Korean ending stands on it (`Svelte5를`). */
const SPELLED = new RegExp(joined(UNSPACED + HANGUL), 'gu');

/** The text of each line of `node`; what stands in a line and is no text parts its words. */
function linesOf(node: unknown): string[] {
  if (typeof node !== 'object' || node === null) return [];
  const { content } = node as { content?: unknown };
  if (!Array.isArray(content)) return [];
  const texts = content.map((child: unknown) => {
    const text = (child as { text?: unknown } | null)?.text;
    return typeof text === 'string' ? text : undefined;
  });
  if (texts.every((text) => text === undefined)) return content.flatMap(linesOf);
  return [texts.map((text) => text ?? '\n').join('')];
}

export function readingOf(doc: unknown): Reading {
  let [characters, words, letters, spelled] = [0, 0, 0, 0];
  for (const line of linesOf(doc)) {
    const text = line.normalize('NFC');
    characters += Array.from(text.replaceAll('\n', '')).length;
    words += text.match(WORD)?.length ?? 0;
    letters += text.match(LETTER)?.length ?? 0;
    spelled += text.match(SPELLED)?.length ?? 0;
  }
  const minutes = Math.ceil(letters / LETTERS_A_MINUTE + spelled / SPELLED_A_MINUTE);
  return { characters, words, minutes };
}

/** What a page names besides its own text, by the addresses a reader elsewhere can open. */
export interface PageNames extends Pick<CopyNames, 'person' | 'page'> {
  /** What a file and a picture are called where their blocks say nothing of them. */
  readonly file: string;
  readonly image: string;
  /** The whole address of a file of the site; none for one it does not hand out. */
  readonly fileUrl: (fileId: string) => string | undefined;
}

/** `node` with each picture and file in it a link to where the site has it. */
function filesLinked(node: DocNode, names: PageNames): DocNode {
  if (node.type === 'image' || node.type === 'file') {
    const url = names.fileUrl(String(node.attrs?.fileId));
    const alt = typeof node.attrs?.alt === 'string' ? node.attrs.alt.trim() : '';
    const title = alt || names[node.type];
    return url === undefined
      ? { type: 'paragraph', content: [{ type: 'text', text: title }] }
      : { type: 'bookmarkCard', attrs: { title, url } };
  }
  if (!node.content) return node;
  return { ...node, content: node.content.map((child) => filesLinked(child, names)) };
}

/** The blocks of a body the page draws; of one it does not, as it is no document, none. */
function blocksOf(doc: unknown): readonly DocNode[] {
  try {
    if (validateDoc(doc, { shown: true }).length > 0) return [];
  } catch {
    // The validator trips over what is no document at all, as it may where a body is drawn.
    return [];
  }
  return (doc as DocNode).content ?? [];
}

/** A page as Markdown: its title as a heading over its body. */
export function pageMarkdown(title: string, doc: unknown, names: PageNames): string {
  // A run of `#` at the end of a heading would be read as the end of its mark.
  const heading = `# ${markdownText(title, ' ').replace(/(?<!\S)#+$/, '\\$&')}`;
  const blocks = blocksOf(doc).map((block) => filesLinked(block, names));
  const body = markdownCopyOf(blocks, { ...names, attachments: buildAttachmentLookup([]) });
  return `${[heading, body.trimEnd()].filter(Boolean).join('\n\n')}\n`;
}
