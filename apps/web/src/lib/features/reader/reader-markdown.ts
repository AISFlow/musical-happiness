/**
 * The snapshot of a reader's item, drawn from its Markdown as DOM nodes: elements made
 * one by one and text set as text, never markup parsed, so nothing a page said runs.
 * Links go out only to `http(s)`, in a new tab without a referrer; an image is a link to
 * it, not loaded, so that reading offline asks nothing of the page's server.
 *
 * Highlights are kept by where they are in the text drawn: offsets in UTF-16 code units
 * over the text nodes, in order, as a browser's selection counts them.
 */
import { marked, type Token, type Tokens } from 'marked';

import { withReferencesRead } from '$lib/editor/markdown.ts';
import type { HighlightColor } from '$lib/state/reader-types.ts';

const OPTIONS = { gfm: true, breaks: false } as const;
/** How deep lists and quotes are drawn; deeper is drawn as its text. */
const MOST_DEPTH = 24;

/** The headings an article is drawn with. */
export const HEADINGS = 'h2, h3, h4';

/** `href` where it is an http(s) address, as the browser reads it; otherwise nothing. */
export function safeHref(href: string): string | undefined {
  try {
    const url = new URL(href);
    return url.protocol === 'https:' || url.protocol === 'http:' ? url.href : undefined;
  } catch {
    return undefined;
  }
}

class Drawing {
  readonly #doc: Document;

  constructor(doc: Document) {
    this.#doc = doc;
  }

  #el<K extends keyof HTMLElementTagNameMap>(tag: K, parent: Node): HTMLElementTagNameMap[K] {
    const element = this.#doc.createElement(tag);
    parent.appendChild(element);
    return element;
  }

  #text(text: string, parent: Node): void {
    if (text) parent.appendChild(this.#doc.createTextNode(text));
  }

  inline(tokens: readonly Token[] | undefined, parent: Node): void {
    for (const token of tokens ?? []) this.#inlineOne(token, parent);
  }

  #inlineOne(token: Token, parent: Node): void {
    switch (token.type) {
      case 'strong':
      case 'em':
      case 'del': {
        const tag = token.type === 'strong' ? 'strong' : token.type === 'em' ? 'em' : 'del';
        this.inline((token as Tokens.Strong).tokens, this.#el(tag, parent));
        return;
      }
      case 'codespan':
        // Code is its letters as written: Markdown reads no reference in it.
        this.#text((token as Tokens.Codespan).text, this.#el('code', parent));
        return;
      case 'br':
        this.#el('br', parent);
        return;
      case 'link': {
        const link = token as Tokens.Link;
        const href = safeHref(link.href);
        if (!href) {
          this.inline(link.tokens, parent);
          return;
        }
        const a = this.#el('a', parent);
        a.href = href;
        a.target = '_blank';
        a.rel = 'noopener noreferrer nofollow';
        this.inline(link.tokens, a);
        return;
      }
      case 'image': {
        const image = token as Tokens.Image;
        const href = safeHref(image.href);
        const label = (withReferencesRead(image.text).trim() || href || '').trim();
        if (!label) return;
        if (!href) {
          this.#text(label, parent);
          return;
        }
        const a = this.#el('a', parent);
        a.href = href;
        a.target = '_blank';
        a.rel = 'noopener noreferrer nofollow';
        a.className = 'reader-image-link';
        this.#text(label, a);
        return;
      }
      case 'text': {
        const text = token as Tokens.Text;
        if (text.tokens?.length) this.inline(text.tokens, parent);
        else this.#text(withReferencesRead(text.text), parent);
        return;
      }
      case 'escape':
        this.#text((token as Tokens.Escape).text, parent);
        return;
      default:
        // Anything else (markup a page tried to keep) is its text.
        this.#text('raw' in token && typeof token.raw === 'string' ? token.raw : '', parent);
    }
  }

  blocks(tokens: readonly Token[], parent: Node, depth: number): void {
    for (const token of tokens) this.#block(token, parent, depth);
  }

  #block(token: Token, parent: Node, depth: number): void {
    if (depth > MOST_DEPTH) {
      this.#text('raw' in token && typeof token.raw === 'string' ? token.raw : '', parent);
      return;
    }
    switch (token.type) {
      case 'space':
        return;
      case 'heading': {
        const heading = token as Tokens.Heading;
        // The first level is the title's, over the text (`HEADINGS`).
        const level = Math.min(Math.max(heading.depth, 2), 4);
        this.inline(heading.tokens, this.#el(`h${level}` as 'h2' | 'h3' | 'h4', parent));
        return;
      }
      case 'paragraph':
        this.inline((token as Tokens.Paragraph).tokens, this.#el('p', parent));
        return;
      case 'blockquote':
        this.blocks((token as Tokens.Blockquote).tokens, this.#el('blockquote', parent), depth + 1);
        return;
      case 'list': {
        const list = token as Tokens.List;
        const element = this.#el(list.ordered ? 'ol' : 'ul', parent);
        if (list.ordered && typeof list.start === 'number' && list.start !== 1) {
          (element as HTMLOListElement).start = list.start;
        }
        for (const item of list.items) this.blocks(item.tokens, this.#el('li', element), depth + 1);
        return;
      }
      case 'code': {
        const pre = this.#el('pre', parent);
        this.#text((token as Tokens.Code).text, this.#el('code', pre));
        return;
      }
      case 'hr':
        this.#el('hr', parent);
        return;
      case 'table':
        this.#table(token as Tokens.Table, parent);
        return;
      case 'text': {
        const text = token as Tokens.Text;
        if (text.tokens?.length) this.inline(text.tokens, parent);
        else this.#text(withReferencesRead(text.text), parent);
        return;
      }
      default:
        this.#inlineOne(token, this.#el('p', parent));
    }
  }

  #table(table: Tokens.Table, parent: Node): void {
    const wrap = this.#el('div', parent);
    wrap.className = 'reader-table';
    const element = this.#el('table', wrap);
    const head = this.#el('tr', this.#el('thead', element));
    for (const cell of table.header) this.inline(cell.tokens, this.#el('th', head));
    const body = this.#el('tbody', element);
    for (const row of table.rows) {
      const line = this.#el('tr', body);
      for (const cell of row) this.inline(cell.tokens, this.#el('td', line));
    }
  }
}

/** Draws `markdown` into `root`, emptied first. */
export function drawMarkdown(markdown: string, root: HTMLElement): void {
  root.replaceChildren();
  const drawing = new Drawing(root.ownerDocument);
  drawing.blocks(marked.lexer(markdown, OPTIONS), root, 0);
}

/** The text nodes of `root`, in order. */
function textNodes(root: Node): Text[] {
  const walker = (root.ownerDocument ?? document).createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const nodes: Text[] = [];
  for (let node = walker.nextNode(); node; node = walker.nextNode()) nodes.push(node as Text);
  return nodes;
}

/** The offset in the text of `root` of a point of a selection, or undefined outside it. */
export function offsetOf(root: Node, node: Node, offset: number): number | undefined {
  if (!root.contains(node)) return undefined;
  const range = (root.ownerDocument ?? document).createRange();
  range.setStart(root, 0);
  range.setEnd(node, offset);
  return range.toString().length;
}

/** The passage a selection of `root` marks, if it is one: its offsets and its text. */
export function selectionIn(
  root: HTMLElement,
  selection: Selection | null,
): { start: number; end: number; text: string } | undefined {
  if (!selection || selection.rangeCount === 0 || selection.isCollapsed) return undefined;
  const range = selection.getRangeAt(0);
  const start = offsetOf(root, range.startContainer, range.startOffset);
  const end = offsetOf(root, range.endContainer, range.endOffset);
  if (start === undefined || end === undefined || end <= start) return undefined;
  const text = root.textContent.slice(start, end);
  return text.trim() ? { start, end, text } : undefined;
}

export interface Marked {
  id: string;
  color: HighlightColor;
  startOffset: number;
  endOffset: number;
}

/**
 * Wraps the text of each highlight in `<mark>`, the first piece of each with the id
 * `hl-{id}` that its card leads back to. A highlight past the text is left out.
 */
export function markHighlights(root: HTMLElement, highlights: readonly Marked[]): void {
  for (const highlight of [...highlights].sort((a, b) => a.startOffset - b.startOffset)) {
    let at = 0;
    let first = true;
    for (const text of textNodes(root)) {
      const length = text.length;
      const from = Math.max(highlight.startOffset, at) - at;
      const to = Math.min(highlight.endOffset, at + length) - at;
      at += length;
      if (to <= from) continue;
      const piece = from > 0 ? text.splitText(from) : text;
      if (to - from < piece.length) piece.splitText(to - from);
      const mark = root.ownerDocument.createElement('mark');
      mark.className = `reader-mark reader-mark-${highlight.color}`;
      mark.dataset.highlightId = highlight.id;
      if (first) mark.id = `hl-${highlight.id}`;
      first = false;
      piece.replaceWith(mark);
      mark.appendChild(piece);
    }
  }
}

/** The lines of `text`, each quoted. */
const quoted = (text: string): string[] =>
  text
    .trim()
    .split(/\r?\n/)
    .map((line) => `> ${line}`);

/** `[title](url)`, whatever the title and the address hold. */
function linkMarkdown(title: string, url: string): string {
  const label = title.replaceAll('\\', '\\\\').replaceAll('[', '\\[').replaceAll(']', '\\]');
  const href = url.replaceAll('(', '%28').replaceAll(')', '%29').replaceAll(' ', '%20');
  return `[${label}](${href})`;
}

/** The quote of a passage in Markdown: `> quote — [title](url)`. */
export function quoteMarkdown(quote: string, title: string, url: string): string {
  const lines = quoted(quote);
  const last = lines.pop() ?? '>';
  return [...lines, `${last} — ${linkMarkdown(title, url)}`].join('\n');
}

/**
 * `text` with what Markdown would read as markup escaped: what a page or a note says is text.
 * At the start of a line that is a heading (`#`, or `=` and `-` under a text), an item of a list
 * (`-`, `+`, `1.`, `1)`) and the spaces that make a line code, which are left out.
 */
const asText = (text: string): string =>
  text.replace(
    /^[ \t]*(?:([-+=#])|(\d{1,9})([.)])(?=\s|$))|^[ \t]+|[\\`*_[\]<>~$]/gm,
    (found: string, sign?: string, number?: string, stop?: string) => {
      if (sign !== undefined) return `\\${sign}`;
      if (number !== undefined) return `${number}\\${stop ?? ''}`;
      return found.trim() && `\\${found}`;
    },
  );

/**
 * The highlights of an article in Markdown, to paste into a page, a diary or a card: a heading
 * that links to where it is from, then each passage quoted with its note under it, in the
 * order given.
 */
export function highlightsMarkdown(
  title: string,
  url: string,
  highlights: readonly { quoteText: string; note: string }[],
): string {
  const parts = highlights.flatMap(({ quoteText, note }) => [
    quoted(asText(quoteText)).join('\n'),
    ...(note.trim() ? [asText(note.trim())] : []),
  ]);
  return `${[`## ${linkMarkdown(title, url)}`, ...parts].join('\n\n')}\n`;
}
