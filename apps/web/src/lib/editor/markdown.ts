/**
 * Markdown into document nodes, one way.
 *
 * Bodies are stored as documents, not as Markdown, so nothing is ever
 * converted back and forth. Markdown comes in at three places: built-in
 * templates, text pasted as Markdown, and imports. This reads it as GitHub flavoured Markdown in which a single line
 * break is a line break, and keeps a tally of
 * everything the document cannot say, so that a conversion can be judged by
 * numbers (`markdown-notes.ts`). A row of columns is written `:::columns`,
 * `:::column` and `:::` around its columns' blocks (`markdown-columns.ts`).
 */
import { marked, type Token, type Tokens } from 'marked';

import { withReferencesRead } from '../logic/markdown-html.ts';
import { parseMathTokens } from '../logic/math-tokens.ts';
import { asInline, paragraphAttachments, type AttachmentResolver } from './markdown-attachments.ts';
import { blocksOfRow, columnClosers, columnSlices } from './markdown-columns.ts';
import { alertOf, detailsParts, detailsRun, opensDetails } from './markdown-details.ts';
import type { Conversion, ConversionNotes, NoteKind } from './markdown-notes.ts';
import { FORMULA, joinsFormula, READING } from './markdown-reading.ts';
import { isAllowedHref, MAX_LATEX, type DocMark, type DocNode } from './schema.ts';
import { MAX_TABLE_COLUMNS, MAX_TABLE_ROWS } from './table-grid.ts';

export { withReferencesRead } from '../logic/markdown-html.ts';
export type { AttachmentResolution, AttachmentResolver } from './markdown-attachments.ts';
export {
  addNotes,
  NOTE_KINDS,
  type Conversion,
  type ConversionNotes,
  type NoteKind,
} from './markdown-notes.ts';

/** Options for `markdownToBlocks`. */
export interface MarkdownOptions {
  /** Resolves local attachment image/link destinations to container `image` or `file` blocks. */
  readonly resolveAttachment?: AttachmentResolver | undefined;
  /** An image so addressed stays as it is written, for whoever finds its file later (image-syntax.ts). */
  readonly keepImage?: ((href: string) => boolean) | undefined;
}

/**
 * How many toggles one may be in: 28, and a line of text in the innermost is
 * as deep as a body goes (`MAX_DEPTH`, each toggle two levels). One deeper
 * is its lines as text, read no further.
 */
export const MAX_TOGGLES = 28;

/** What an entry holds that is empty (`&nbsp;`, markdown-copy.ts). */
const EMPTY_ENTRY = '\u00a0';

class Converter {
  readonly notes: ConversionNotes = {};
  readonly #resolveAttachment: AttachmentResolver | undefined;
  readonly #keepImage: MarkdownOptions['keepImage'];
  /** How many quotes, list entries and callouts the blocks read now are in. */
  #inside = 0;
  /** How many toggles the blocks read now are in. */
  #toggles = 0;
  /** Whether the blocks read now are inside a `columnItem`. */
  #inColumn = false;

  constructor(options: MarkdownOptions = {}) {
    this.#resolveAttachment = options.resolveAttachment;
    this.#keepImage = options.keepImage;
  }

  /** What `read` gives, read as inside one more quote or list entry. */
  #within<T>(read: () => T): T {
    this.#inside += 1;
    try {
      return read();
    } finally {
      this.#inside -= 1;
    }
  }

  note(kind: NoteKind): void {
    this.notes[kind] = (this.notes[kind] ?? 0) + 1;
  }

  text(text: string, marks: readonly DocMark[]): DocNode[] {
    if (text === '') return [];
    return [marks.length > 0 ? { type: 'text', text, marks: [...marks] } : { type: 'text', text }];
  }

  inline(tokens: readonly Token[] | undefined, marks: readonly DocMark[]): DocNode[] {
    const nodes: DocNode[] = [];
    for (const [index, token] of (tokens ?? []).entries()) {
      switch (token.type) {
        case 'text': {
          const textToken = token as Tokens.Text;
          const inner = textToken.tokens;
          const text = withReferencesRead(textToken.text);
          nodes.push(...(inner ? this.inline(inner, marks) : this.text(text, marks)));
          break;
        }
        case 'escape':
          nodes.push(...this.text(token.text as string, marks));
          break;
        case 'strong':
          nodes.push(
            ...this.inline((token as Tokens.Strong).tokens, withMark(marks, { type: 'bold' })),
          );
          break;
        case 'em':
          nodes.push(
            ...this.inline((token as Tokens.Em).tokens, withMark(marks, { type: 'italic' })),
          );
          break;
        case 'del':
          nodes.push(
            ...this.inline((token as Tokens.Del).tokens, withMark(marks, { type: 'strike' })),
          );
          break;
        case 'codespan':
          // The code mark stands alone: the editor does not combine it with others.
          if (marks.length > 0) this.note('marks-dropped-in-code');
          nodes.push(...this.text((token as Tokens.Codespan).text, [{ type: 'code' }]));
          break;
        case 'br':
          nodes.push({ type: 'hardBreak' });
          break;
        case FORMULA: {
          const latex = withReferencesRead(token.latex as string);
          if (joinsFormula(tokens?.[index - 1], token.raw)) {
            const rest = marked.Lexer.lexInline(token.raw.slice(1), READING);
            nodes.push(...this.text('$', marks), ...this.inline(rest, marks));
          } else if (latex.length <= MAX_LATEX)
            nodes.push({ type: 'inlineMath', attrs: { latex } });
          else nodes.push(...this.text(token.raw, marks));
          break;
        }
        case 'checkbox': // Of a task whose list has blank lines; the task says it (`list`).
          break;
        case 'link': {
          const link = token as Tokens.Link;
          if (link.title) this.note('link-title-dropped');
          const href = withReferencesRead(link.href);
          if (isAllowedHref(href)) {
            nodes.push(
              ...this.inline(link.tokens, withMark(marks, { type: 'link', attrs: { href } })),
            );
          } else {
            this.note('link-dropped');
            nodes.push(...this.inline(link.tokens, marks));
          }
          break;
        }
        case 'image': {
          const image = token as Tokens.Image;
          const alone = !marks.some((mark) => mark.type === 'link');
          if (alone && this.#keepImage?.(withReferencesRead(image.href))) {
            nodes.push(...this.text(asInline(image), []));
            break;
          }
          this.note('image-by-address');
          const label = image.text || image.href;
          const linked = isAllowedHref(image.href)
            ? withMark(marks, { type: 'link', attrs: { href: image.href } })
            : marks;
          nodes.push(...this.text(label, linked));
          break;
        }
        case 'html':
          this.note('html-as-text');
          nodes.push(...this.text((token as Tokens.HTML).text, marks));
          break;
        default:
          nodes.push(...this.text(token.raw, marks));
      }
    }
    return mergeText(nodes);
  }

  paragraph(tokens: readonly Token[] | undefined, rawText?: string): DocNode[] {
    if (rawText !== undefined && this.#inside === 0) {
      const trimmed = withReferencesRead(rawText).trim();
      const parsed =
        trimmed.startsWith('$$') && trimmed.endsWith('$$') ? parseMathTokens(trimmed) : [];
      const only = parsed.length === 1 ? parsed[0] : undefined;
      if (only?.kind === 'display' && only.latex.length <= MAX_LATEX) {
        return [{ type: 'blockMath', attrs: { latex: only.latex } }];
      }
    }
    if (this.#resolveAttachment && tokens && tokens.length > 0) {
      const blocks = paragraphAttachments(
        tokens,
        this.#resolveAttachment,
        (slice) => this.inline(slice, []),
        () => {
          this.note('link-title-dropped');
        },
      );
      if (blocks !== undefined) return blocks;
    }
    const content = this.inline(tokens, []);
    return content.length > 0 ? [{ type: 'paragraph', content }] : [];
  }

  /** The blocks of a list entry; an entry always starts with a paragraph. */
  item(tokens: readonly Token[], prefix = ''): DocNode[] {
    const blocks: DocNode[] = [];
    // Blocks one after another are read together: a toggle is written in several.
    let run: Token[] = [];
    const read = (): void => {
      const taken = run;
      run = [];
      if (taken.length > 0) blocks.push(...this.#within(() => this.blocks(taken)));
    };
    for (const token of tokens) {
      if (token.type === 'checkbox') continue;
      if (token.type !== 'text') {
        run.push(token);
        continue;
      }
      read();
      blocks.push(...this.paragraph((token as Tokens.Text).tokens ?? [token]));
    }
    read();
    if (blocks[0]?.type !== 'paragraph') blocks.unshift({ type: 'paragraph' });
    // An entry of nothing has to hold something for its box to be read as one.
    const [only, more] = blocks[0]?.content ?? [];
    if (only?.text === EMPTY_ENTRY && !more) blocks[0] = { type: 'paragraph' };
    if (prefix !== '') {
      const first = blocks[0];
      if (first)
        first.content = mergeText([{ type: 'text', text: prefix }, ...(first.content ?? [])]);
    }
    return blocks;
  }

  list(list: Tokens.List): DocNode[] {
    if (list.items.length === 0) return [];
    const tasks = list.items.filter((item) => item.task).length;
    if (tasks === list.items.length) {
      if (list.ordered) this.note('ordered-task-list');
      return [
        {
          type: 'taskList',
          content: list.items.map((item) => ({
            type: 'taskItem',
            attrs: { checked: Boolean(item.checked) },
            content: this.item(item.tokens),
          })),
        },
      ];
    }
    if (tasks > 0) this.note('mixed-task-list');
    const content = list.items.map((item) => ({
      type: 'listItem',
      content: this.item(item.tokens, item.task ? (item.checked ? '[x] ' : '[ ] ') : ''),
    }));
    if (!list.ordered) return [{ type: 'bulletList', content }];
    const start = typeof list.start === 'number' ? list.start : 1;
    return [{ type: 'orderedList', attrs: { start }, content }];
  }

  /**
   * A table, its first row of headers; past the limits, or in a quote or a
   * list entry, a paragraph per row instead.
   */
  table(table: Tokens.Table): DocNode[] {
    const rows = [table.header, ...table.rows];
    const width = table.header.length;
    if (table.align.some((align) => align !== null)) this.note('table-alignment-dropped');
    if (
      this.#inside > 0 ||
      this.#inColumn ||
      rows.length > MAX_TABLE_ROWS ||
      width > MAX_TABLE_COLUMNS
    ) {
      this.note('table');
      return rows.flatMap((row) => {
        const content: DocNode[] = [];
        row.forEach((cell, index) => {
          if (index > 0) content.push({ type: 'text', text: ' | ' });
          content.push(...this.inline(cell.tokens, []));
        });
        const merged = mergeText(content);
        return merged.length > 0 ? [{ type: 'paragraph', content: merged }] : [];
      });
    }
    // Every row as wide as the first, as GitHub draws it.
    const cell = (row: Tokens.TableCell[], column: number, type: string): DocNode => {
      const content = this.inline(row[column]?.tokens, []);
      return {
        type,
        content: [content.length > 0 ? { type: 'paragraph', content } : { type: 'paragraph' }],
      };
    };
    return [
      {
        type: 'table',
        content: rows.map((row, index) => ({
          type: 'tableRow',
          content: Array.from({ length: width }, (_, column) =>
            cell(row, column, index === 0 ? 'tableHeader' : 'tableCell'),
          ),
        })),
      },
    ];
  }

  /**
   * The toggle that opens at `tokens[start]`, where one may stand; its lines
   * elsewhere. Gives the index of the last token it took.
   */
  #details(tokens: readonly Token[], start: number, nodes: DocNode[]): number {
    const run = detailsRun(tokens, start);
    if (this.#toggles >= MAX_TOGGLES) {
      this.note('toggle');
      for (const line of run.raw.split(/\r\n?|\n/)) {
        if (line.trim() !== '')
          nodes.push({ type: 'paragraph', content: this.text(line.trim(), []) });
      }
      return start + run.length - 1;
    }
    const { summary, body } = detailsParts(run.raw);
    const line = this.inline(marked.Lexer.lexInline(summary, READING), []);
    this.#toggles += 1;
    let hidden: DocNode[];
    try {
      hidden = this.blocks(marked.lexer(body, READING));
    } finally {
      this.#toggles -= 1;
    }
    if (this.#inside > 0 || this.#inColumn) {
      this.note('toggle');
      if (line.length > 0) nodes.push({ type: 'paragraph', content: line });
      nodes.push(...hidden);
    } else {
      // What a toggle hides may be what the document holds: a table, a callout, a toggle.
      nodes.push({
        type: 'details',
        content: [
          line.length > 0 ? { type: 'detailsSummary', content: line } : { type: 'detailsSummary' },
          { type: 'detailsContent', content: hidden.length > 0 ? hidden : [{ type: 'paragraph' }] },
        ],
      });
    }
    return start + run.length - 1;
  }

  /** A quote: a callout where it is an alert and one may stand, else a quote. */
  #quote(quote: Tokens.Blockquote): DocNode[] {
    const alert = alertOf(quote);
    if (!alert) {
      const content = this.#within(() => this.blocks(quote.tokens));
      return content.length > 0 ? [{ type: 'blockquote', content }] : [];
    }
    const content = this.#within(() => this.blocks(marked.lexer(alert.body, READING)));
    if (this.#inside > 0) {
      this.note('callout');
      return content.length > 0 ? [{ type: 'blockquote', content }] : [];
    }
    const blocks = content.length > 0 ? content : [{ type: 'paragraph' }];
    return [{ type: 'callout', attrs: { tone: alert.tone }, content: blocks }];
  }

  /**
   * The row of columns from `tokens[start]` to its `:::` (`end`). One that cannot be a
   * row (in a quote, in a column, of one column or of four) is its blocks, any rows
   * within it read the same in the same pass: a nest of rows is no deeper a call than one.
   */
  #columns(tokens: readonly Token[], start: number, end: number, nodes: DocNode[]): void {
    const columns = columnSlices(tokens, start, end);
    if (this.#inside > 0 || this.#inColumn || columns.length < 2 || columns.length > 3) {
      this.note('columns');
      nodes.push(...this.blocks(blocksOfRow(tokens, start, end)));
      return;
    }
    const prev = this.#inColumn;
    this.#inColumn = true;
    try {
      const items: DocNode[] = columns.map((slice) => {
        const inner = this.blocks(slice);
        return {
          type: 'columnItem',
          content: inner.length > 0 ? inner : [{ type: 'paragraph' }],
        };
      });
      nodes.push({ type: 'columnList', content: items });
    } finally {
      this.#inColumn = prev;
    }
  }

  blocks(tokens: readonly Token[]): DocNode[] {
    const nodes: DocNode[] = [];
    // A `:::columns` that no `:::` closes is not among these, and is a line of text, read below.
    const closers = columnClosers(tokens);
    for (let index = 0; index < tokens.length; index += 1) {
      const token = tokens[index];
      if (!token) continue;
      if (opensDetails(token)) {
        index = this.#details(tokens, index, nodes);
        continue;
      }
      const end = closers.get(index);
      if (end !== undefined) {
        this.#columns(tokens, index, end, nodes);
        index = end;
        continue;
      }
      switch (token.type) {
        case 'space':
        case 'def':
          break;
        case 'paragraph': {
          const para = token as Tokens.Paragraph;
          nodes.push(...this.paragraph(para.tokens, para.text));
          break;
        }
        case 'text':
          nodes.push(...this.paragraph((token as Tokens.Text).tokens ?? [token]));
          break;
        case 'heading': {
          const heading = token as Tokens.Heading;
          if (heading.depth > 3) this.note('heading-level-clamped');
          const content = this.inline(heading.tokens, []);
          nodes.push({
            type: 'heading',
            attrs: { level: Math.min(heading.depth, 3) },
            ...(content.length > 0 ? { content } : {}),
          });
          break;
        }
        case 'code': {
          const code = token as Tokens.Code;
          const language = (code.lang ?? '').trim().split(/\s+/)[0] ?? '';
          const valid = /^[A-Za-z0-9+#._-]{1,40}$/.test(language);
          if (language !== '' && !valid) this.note('code-language-dropped');
          nodes.push({
            type: 'codeBlock',
            ...(valid ? { attrs: { language } } : {}),
            ...(code.text !== '' ? { content: [{ type: 'text', text: code.text }] } : {}),
          });
          break;
        }
        case 'blockquote':
          nodes.push(...this.#quote(token as Tokens.Blockquote));
          break;
        case 'list':
          nodes.push(...this.list(token as Tokens.List));
          break;
        case 'hr':
          nodes.push({ type: 'horizontalRule' });
          break;
        case 'html':
          this.note('html-as-text');
          nodes.push({
            type: 'paragraph',
            content: this.text((token as Tokens.HTML).text.trim(), []),
          });
          break;
        case 'table':
          nodes.push(...this.table(token as Tokens.Table));
          break;
        default:
          nodes.push(...this.paragraph([{ type: 'text', raw: token.raw, text: token.raw }]));
      }
    }
    return nodes.filter(
      (node) => node.type !== 'paragraph' || node.content === undefined || node.content.length > 0,
    );
  }
}

function withMark(marks: readonly DocMark[], mark: DocMark): DocMark[] {
  return marks.some((existing) => existing.type === mark.type) ? [...marks] : [...marks, mark];
}

const sameMarks = (first: DocNode, second: DocNode): boolean =>
  JSON.stringify(first.marks ?? []) === JSON.stringify(second.marks ?? []);

/** Joins neighbouring text nodes that carry the same marks. */
function mergeText(nodes: DocNode[]): DocNode[] {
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

/** The block nodes a Markdown text stands for, and what could not be kept. */
export function markdownToBlocks(markdown: string, options?: MarkdownOptions): Conversion {
  const converter = new Converter(options);
  const tokens = marked.lexer(markdown, READING);
  return { content: converter.blocks(tokens), notes: converter.notes };
}
