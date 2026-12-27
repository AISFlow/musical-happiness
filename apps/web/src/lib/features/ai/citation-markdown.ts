/**
 * Safe Markdown + inline `[1]`, `[2]` citation parser for workspace AI Q&A answers.
 *
 * Uses `marked.lexer` to produce a small typed AST rendered declaratively by Svelte
 * with ZERO `{@html` usage. Only `[N]` markers whose number exists in `validIndices`
 * become interactive citation buttons; all other bracketed numbers stay plain text.
 */
import { marked, type Token, type Tokens } from 'marked';

export type CitationInline =
  | { kind: 'text'; text: string }
  | { kind: 'strong'; children: CitationInline[] }
  | { kind: 'em'; children: CitationInline[] }
  | { kind: 'del'; children: CitationInline[] }
  | { kind: 'code'; text: string }
  | { kind: 'br' }
  | { kind: 'link'; href: string; children: CitationInline[] }
  | { kind: 'citation'; index: number };

export type CitationBlock =
  | { kind: 'heading'; depth: 1 | 2 | 3; children: CitationInline[] }
  | { kind: 'paragraph'; children: CitationInline[] }
  | { kind: 'list'; ordered: boolean; items: CitationInline[][] }
  | { kind: 'blockquote'; blocks: CitationBlock[] }
  | { kind: 'code'; lang: string; text: string }
  | { kind: 'hr' };

const CITATION_RE = /\[(\d+)\]/g;

/** Parses Markdown text into safe renderable blocks with structured inline citations. */
export function parseCitedMarkdown(
  markdown: string,
  validIndices: ReadonlySet<number>,
): CitationBlock[] {
  const trimmed = markdown.trim();
  if (!trimmed) return [];
  const tokens = marked.lexer(trimmed, { gfm: true, breaks: true });
  return convertBlocks(tokens, validIndices);
}

function convertBlocks(tokens: readonly Token[], valid: ReadonlySet<number>): CitationBlock[] {
  const blocks: CitationBlock[] = [];
  for (const token of tokens) {
    switch (token.type) {
      case 'heading': {
        const heading = token as Tokens.Heading;
        const depth = heading.depth <= 1 ? 1 : heading.depth === 2 ? 2 : 3;
        blocks.push({
          kind: 'heading',
          depth,
          children: convertInlines(heading.tokens, valid),
        });
        break;
      }
      case 'paragraph': {
        const para = token as Tokens.Paragraph;
        blocks.push({
          kind: 'paragraph',
          children: convertInlines(para.tokens, valid),
        });
        break;
      }
      case 'text': {
        const text = token as Tokens.Text;
        const children = text.tokens
          ? convertInlines(text.tokens, valid)
          : splitCitations(text.text, valid);
        if (children.length > 0) blocks.push({ kind: 'paragraph', children });
        break;
      }
      case 'list': {
        const list = token as Tokens.List;
        const items = list.items.map((item) => convertListItem(item, valid));
        blocks.push({ kind: 'list', ordered: list.ordered, items });
        break;
      }
      case 'blockquote': {
        const quote = token as Tokens.Blockquote;
        blocks.push({
          kind: 'blockquote',
          blocks: convertBlocks(quote.tokens, valid),
        });
        break;
      }
      case 'code': {
        const code = token as Tokens.Code;
        blocks.push({ kind: 'code', lang: code.lang ?? '', text: code.text });
        break;
      }
      case 'hr':
        blocks.push({ kind: 'hr' });
        break;
      case 'space':
        break;
      default: {
        const raw = 'raw' in token && typeof token.raw === 'string' ? token.raw.trim() : '';
        if (raw) blocks.push({ kind: 'paragraph', children: splitCitations(raw, valid) });
        break;
      }
    }
  }
  return blocks;
}

function convertListItem(item: Tokens.ListItem, valid: ReadonlySet<number>): CitationInline[] {
  const out: CitationInline[] = [];
  for (const child of item.tokens) {
    if (child.type === 'text') {
      const text = child as Tokens.Text;
      if (text.tokens) out.push(...convertInlines(text.tokens, valid));
      else out.push(...splitCitations(text.text, valid));
    } else if (child.type === 'paragraph') {
      const para = child as Tokens.Paragraph;
      out.push(...convertInlines(para.tokens, valid));
    } else if ('text' in child && typeof child.text === 'string' && child.text.trim()) {
      out.push(...splitCitations(child.text, valid));
    }
  }
  return out.length > 0 ? out : splitCitations(item.text, valid);
}

function convertInlines(tokens: readonly Token[], valid: ReadonlySet<number>): CitationInline[] {
  const out: CitationInline[] = [];
  for (const token of tokens) {
    switch (token.type) {
      case 'text': {
        const text = token as Tokens.Text;
        if (text.tokens) out.push(...convertInlines(text.tokens, valid));
        else out.push(...splitCitations(text.text, valid));
        break;
      }
      case 'escape':
        out.push(...splitCitations((token as Tokens.Escape).text, valid));
        break;
      case 'strong':
        out.push({
          kind: 'strong',
          children: convertInlines((token as Tokens.Strong).tokens, valid),
        });
        break;
      case 'em':
        out.push({
          kind: 'em',
          children: convertInlines((token as Tokens.Em).tokens, valid),
        });
        break;
      case 'del':
        out.push({
          kind: 'del',
          children: convertInlines((token as Tokens.Del).tokens, valid),
        });
        break;
      case 'codespan':
        out.push({ kind: 'code', text: (token as Tokens.Codespan).text });
        break;
      case 'br':
        out.push({ kind: 'br' });
        break;
      case 'link': {
        const link = token as Tokens.Link;
        const safeHref = inAppHref(link.href);
        const children = convertInlines(link.tokens, valid);
        if (safeHref) out.push({ kind: 'link', href: safeHref, children });
        else out.push(...children);
        break;
      }
      default: {
        const raw = 'raw' in token && typeof token.raw === 'string' ? token.raw : '';
        if (raw) out.push(...splitCitations(raw, valid));
        break;
      }
    }
  }
  return out;
}

/** The text and the citations of `text`, the numbers of `valid` in brackets. */
export function splitCitations(text: string, valid: ReadonlySet<number>): CitationInline[] {
  if (!text) return [];
  const out: CitationInline[] = [];
  let cursor = 0;
  CITATION_RE.lastIndex = 0;
  for (const match of text.matchAll(CITATION_RE)) {
    const start = match.index;
    const rawNum = Number.parseInt(match[1] ?? '', 10);
    if (!valid.has(rawNum)) continue;
    if (start > cursor) out.push({ kind: 'text', text: text.slice(cursor, start) });
    out.push({ kind: 'citation', index: rawNum });
    cursor = start + match[0].length;
  }
  if (cursor < text.length) out.push({ kind: 'text', text: text.slice(cursor) });
  return out;
}

/** What a link of an answer is resolved against: what resolves to another origin leads elsewhere. */
const IN_APP = 'https://in-app.invalid';

/**
 * A link of an answer as a path of this app, or `undefined` for one that leads elsewhere
 * (another site, `//host`, `/\\host`, `mailto:`), which is shown as its text: the answer
 * is written from sources the asker reads, and a link out could carry their words to
 * whoever planted it in one of them. The sources themselves are reached by their citations.
 */
export function inAppHref(href: string): string | undefined {
  const trimmed = href.trim();
  if (!trimmed.startsWith('/')) return undefined;
  try {
    const parsed = new URL(trimmed, IN_APP);
    if (parsed.origin !== IN_APP) return undefined;
    return `${parsed.pathname}${parsed.search}${parsed.hash}`;
  } catch {
    return undefined;
  }
}
