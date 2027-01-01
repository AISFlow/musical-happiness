/**
 * A line of Markdown as the nodes of a document, for the blocks of `markdown.ts`: its text with
 * the marks around it, links, formulas, breaks, and an image given by address as a link to it.
 */
import { marked, type Token, type Tokens } from 'marked';

import { withReferencesRead } from '../logic/markdown-html.ts';
import { asInline } from './markdown-attachments.ts';
import { marksByTags, withMark } from './markdown-html-marks.ts';
import type { NoteKind } from './markdown-notes.ts';
import { FORMULA, joinsFormula, READING } from './markdown-reading.ts';
import { isAllowedHref, MAX_LATEX, type DocMark, type DocNode } from './schema.ts';

/** What a line is read with: the tally of what is lost, and which images stay as they are written. */
export interface LineReading {
  note: (kind: NoteKind) => void;
  readonly keepImage: ((href: string) => boolean) | undefined;
}

const sameMarks = (first: DocNode, second: DocNode): boolean =>
  JSON.stringify(first.marks ?? []) === JSON.stringify(second.marks ?? []);

/** Joins neighbouring text nodes that carry the same marks. */
export function mergeText(nodes: DocNode[]): DocNode[] {
  const merged: DocNode[] = [];
  for (const node of nodes) {
    const last = merged.at(-1);
    if (last?.type === 'text' && node.type === 'text' && sameMarks(last, node)) {
      last.text = (last.text ?? '') + (node.text ?? '');
    } else {
      merged.push(node);
    }
  }
  return merged;
}

/** A text with its marks; no node for none. */
export function textNodes(text: string, marks: readonly DocMark[]): DocNode[] {
  if (text === '') return [];
  return [marks.length > 0 ? { type: 'text', text, marks: [...marks] } : { type: 'text', text }];
}

/** What `tokens` of a line stand for, inside the marks `outside`. */
export function lineNodes(
  tokens: readonly Token[] = [],
  outside: readonly DocMark[],
  reading: LineReading,
): DocNode[] {
  const read = (inner: readonly Token[], marks: readonly DocMark[]): DocNode[] =>
    lineNodes(inner, marks, reading);
  const nodes: DocNode[] = [];
  for (const [index, marks] of marksByTags(tokens, outside).entries()) {
    const token = tokens[index];
    if (!token || !marks) continue;
    switch (token.type) {
      case 'text': {
        const textToken = token as Tokens.Text;
        const inner = textToken.tokens;
        const text = withReferencesRead(textToken.text);
        nodes.push(...(inner ? read(inner, marks) : textNodes(text, marks)));
        break;
      }
      case 'escape':
        nodes.push(...textNodes(token.text as string, marks));
        break;
      case 'strong':
        nodes.push(...read((token as Tokens.Strong).tokens, withMark(marks, { type: 'bold' })));
        break;
      case 'em':
        nodes.push(...read((token as Tokens.Em).tokens, withMark(marks, { type: 'italic' })));
        break;
      case 'del':
        nodes.push(...read((token as Tokens.Del).tokens, withMark(marks, { type: 'strike' })));
        break;
      case 'codespan':
        // The code mark stands alone: the editor does not combine it with others.
        if (marks.length > 0) reading.note('marks-dropped-in-code');
        nodes.push(...textNodes((token as Tokens.Codespan).text, [{ type: 'code' }]));
        break;
      case 'br':
        nodes.push({ type: 'hardBreak' });
        break;
      case FORMULA: {
        const latex = withReferencesRead(token.latex as string);
        if (joinsFormula(tokens[index - 1], token.raw)) {
          const rest = marked.Lexer.lexInline(token.raw.slice(1), READING);
          nodes.push(...textNodes('$', marks), ...read(rest, marks));
        } else if (latex.length <= MAX_LATEX) nodes.push({ type: 'inlineMath', attrs: { latex } });
        else nodes.push(...textNodes(token.raw, marks));
        break;
      }
      case 'checkbox': // Of a task whose list has blank lines; the task says it (`list`).
        break;
      case 'link': {
        const link = token as Tokens.Link;
        if (link.title) reading.note('link-title-dropped');
        const href = withReferencesRead(link.href);
        if (isAllowedHref(href)) {
          nodes.push(...read(link.tokens, withMark(marks, { type: 'link', attrs: { href } })));
        } else {
          reading.note('link-dropped');
          nodes.push(...read(link.tokens, marks));
        }
        break;
      }
      case 'image': {
        const image = token as Tokens.Image;
        const alone = !marks.some((mark) => mark.type === 'link');
        if (alone && reading.keepImage?.(withReferencesRead(image.href))) {
          nodes.push(...textNodes(asInline(image), []));
          break;
        }
        reading.note('image-by-address');
        const label = image.text || image.href;
        const linked = isAllowedHref(image.href)
          ? withMark(marks, { type: 'link', attrs: { href: image.href } })
          : marks;
        nodes.push(...textNodes(label, linked));
        break;
      }
      case 'html':
        reading.note('html-as-text');
        nodes.push(...textNodes((token as Tokens.HTML).text, marks));
        break;
      default:
        nodes.push(...textNodes(token.raw, marks));
    }
  }
  return mergeText(nodes);
}
