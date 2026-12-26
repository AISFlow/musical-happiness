/**
 * A body as GitHub's Markdown, to paste into another tool ("Copy Markdown",
 * DocInfo.svelte).
 *
 * Not the text of the Markdown source view (markdown-source.ts): that one is
 * read back into the same body and stands a mark of its own for each block
 * Markdown has no words for. This one is for others to read, so it holds
 * only what they know:
 *
 * - a person is `@name`; a card or a page is a link with its title, to its
 *   address here;
 * - columns are written one after the other, and a cell's blocks in one line;
 * - what is drawn live (a board's view, a synced block, a button) is named;
 * - a suggested insertion is not in the body yet, and is left out.
 *
 * An image or a file is under `attachments/`, by the name an export and the
 * source view give it: an image pasted back into a body of the same board or
 * wiki is that image again (image-syntax.ts).
 */
import { m } from '$lib/i18n/paraglide/messages.js';

import { formatAttachmentTarget, type AttachmentLookup } from './attachments-markdown.ts';
import type { DocMark, DocNode } from './schema.ts';

export interface CopyNames {
  /** The name of a person mentioned. */
  readonly person: (userId: string) => string;
  /** The title and the whole address of what a reference names; nothing where the reader may not see it. */
  readonly page: (id: string) => { title: string; href?: string | undefined } | undefined;
  readonly attachments: AttachmentLookup;
}

/** The marks Markdown has, a link outside the others, each with what opens and closes it. */
const MARKS = [
  ['link', '['],
  ['bold', '**'],
  ['italic', '*'],
  ['strike', '~~'],
] as const;

interface Open {
  readonly opening: string;
  readonly closing: string;
}

/** A stretch of a line: what is written for it, and the marks around it. */
interface Piece {
  readonly written: string;
  readonly marks: readonly Open[];
}

const ALERTS: Readonly<Record<string, string>> = {
  tip: 'TIP',
  warn: 'WARNING',
  danger: 'CAUTION',
};

const attr = (of: DocNode | DocMark, name: string): string => {
  const value = of.attrs?.[name];
  return typeof value === 'string' ? value : '';
};
const childrenOf = (node: DocNode | undefined): readonly DocNode[] => node?.content ?? [];
const longestRun = (text: string): number =>
  Math.max(0, ...[...text.matchAll(/`+/g)].map(([run]) => run.length));

/** Text as Markdown reads it back: what it would read as a mark inside a line is escaped. */
function escaped(text: string): string {
  return text
    .replace(/[\r\n]+/g, ' ')
    .replace(/\\(?=[!-/:-@[-`{-~]|$)/g, '\\\\')
    .replace(/[`*[\]~$]|<(?=[a-z/!?])|&(?=#?\w+;)/gi, '\\$&')
    .replace(/(?<![\p{L}\p{N}])_|_(?![\p{L}\p{N}])/gu, '\\_');
}

/** What would make a line another block than a paragraph: a heading, a list, a quote, a rule, a table. */
const STARTS_A_BLOCK =
  /^(?:#{1,6}(?=\s|$)|[-+](?=\s|$)|>|\||:::|[-:](?=[\s|:-]*$)|=(?==*\s*$)|\d{1,9}(?=[.)](?:\s|$)))/;

/** A whole line of a paragraph, its edges bare (Markdown drops the spaces there). */
function lineOf(written: string): string {
  const line = written.replace(/^[ \t]+|[ \t]+$/g, '');
  return line.replace(STARTS_A_BLOCK, (start) => (/^\d/.test(start) ? `${start}\\` : `\\${start}`));
}

function destination(href: string): string {
  const safe = href
    .replace(/[<>\r\n]/g, (letter) => encodeURIComponent(letter))
    .replace(/\\/g, '%5C')
    .replace(/&(?=#?\w+;)/g, '\\&');
  return /[\s()]/.test(safe) ? `<${safe}>` : safe;
}

function codeSpan(code: string): string {
  const fence = '`'.repeat(longestRun(code) + 1);
  const padded = /^`|`$/.test(code) || (/^ .* $/.test(code) && code.trim() !== '');
  return padded ? `${fence} ${code} ${fence}` : fence + code + fence;
}

function codeBlock(node: DocNode): string {
  const code = childrenOf(node)
    .map(({ text }) => text ?? '')
    .join('');
  const fence = '`'.repeat(Math.max(2, longestRun(code)) + 1);
  return `${fence}${attr(node, 'language')}\n${code === '' ? '' : `${code}\n`}${fence}`;
}

/** `text` with `first` before its first line and `rest` before the others; no line ends in spaces of it. */
function prefixed(text: string, first: string, rest = first): string {
  return text
    .split('\n')
    .map((line, index) => {
      const prefix = index === 0 ? first : rest;
      return line === '' ? prefix.trimEnd() : prefix + line;
    })
    .join('\n');
}

/** What opens and closes the marks of a node, the outermost first. */
function marksOf(node: DocNode): Open[] {
  return MARKS.flatMap(([type, opening]) => {
    const mark = node.marks?.find((each) => each.type === type);
    if (!mark) return [];
    const closing = type === 'link' ? `](${destination(attr(mark, 'href'))})` : opening;
    return [{ opening, closing }];
  });
}

/** Whether a link is its own address, which Markdown reads as one without brackets. */
function isBareAddress(node: DocNode, before: DocNode | undefined, after: DocNode | undefined) {
  const [mark] = node.marks ?? [];
  const text = node.text ?? '';
  if (node.marks?.length !== 1 || mark?.type !== 'link' || attr(mark, 'href') !== text)
    return false;
  const parted = (next: DocNode | undefined, edge: RegExp): boolean =>
    next === undefined || next.type === 'hardBreak' || edge.test(next.text ?? '');
  return (
    /^https?:\/\/[^\s<>]*[\p{L}\p{N}/]$/u.test(text) &&
    parted(before, /\s$/) &&
    parted(after, /^\s/)
  );
}

class CopyWriter {
  readonly #names: CopyNames;

  constructor(names: CopyNames) {
    this.#names = names;
  }

  /** Blocks after one another. Of two lists in a row the second has the other marker, or they would be one. */
  blocks(nodes: readonly DocNode[], tight = false): string {
    let out = '';
    let marker = '';
    for (const node of nodes) {
      const other = node.type === 'orderedList' ? ['.', ')'] : ['-', '*'];
      const listed = ['bulletList', 'orderedList', 'taskList'].includes(node.type);
      const next = listed ? ((marker === other[0] ? other[1] : other[0]) ?? '-') : '';
      const written = this.#block(node, next);
      if (written === '') continue;
      // Right under an entry's own line, a list needs no blank line where it is read as one without.
      const joined = tight && listed && /^(?:[-*] \S|1[.)] \S)/.test(written) && marker === '';
      if (out !== '') out += joined ? '\n' : '\n\n';
      out += written;
      marker = next;
    }
    return out;
  }

  #block(node: DocNode, marker: string): string {
    switch (node.type) {
      case 'paragraph':
        return this.#lines(childrenOf(node)).map(lineOf).join('\\\n');
      case 'heading': {
        const text = this.#lines(childrenOf(node)).join(' ').trim();
        const hashes = '#'.repeat(Math.min(6, Math.max(1, Number(node.attrs?.level ?? 1))));
        // A run of `#` at its end would be read as the end of its mark.
        return `${hashes} ${text.replace(/(^|\s)(#+)$/, '$1\\$2')}`.trimEnd();
      }
      case 'bulletList':
      case 'orderedList':
      case 'taskList':
        return this.#list(node, marker);
      case 'blockquote':
        return prefixed(this.blocks(childrenOf(node)), '> ');
      case 'callout': {
        const inner = this.blocks(childrenOf(node));
        const alert = `[!${ALERTS[attr(node, 'tone')] ?? 'NOTE'}]`;
        return prefixed(inner === '' ? alert : `${alert}\n${inner}`, '> ');
      }
      case 'columnList':
        return this.blocks(childrenOf(node).flatMap(childrenOf));
      case 'codeBlock':
        return codeBlock(node);
      case 'blockMath':
        return `$$${attr(node, 'latex')}$$`;
      case 'horizontalRule':
        return '---';
      case 'table':
        return this.#table(node);
      case 'details':
        return this.#toggle(node);
      default:
        return this.#embed(node);
    }
  }

  /** A block that is one thing: a file, or what is drawn live. */
  #embed(node: DocNode): string {
    switch (node.type) {
      case 'image':
        return `!${this.#file(node, attr(node, 'alt'))}`;
      case 'file':
        return this.#file(node);
      case 'bookmarkCard':
        return `[${escaped(attr(node, 'title'))}](${destination(attr(node, 'url'))})`;
      case 'transclusion':
        return this.#page(attr(node, 'id'), attr(node, 'heading'));
      case 'boardView':
        return `*${escaped(m.editor_slash_board_view())}*`;
      case 'syncedBlock':
        return `*${escaped(m.editor_slash_synced_block())}*`;
      case 'actionButton':
        return `*${escaped(attr(node, 'label'))}*`;
      default:
        return '';
    }
  }

  #file(node: DocNode, words?: string): string {
    const id = attr(node, 'fileId');
    const entry = this.#names.attachments.byId.get(id);
    const label = words ?? entry?.originalName ?? m.file_block_missing();
    return `[${escaped(label)}](${formatAttachmentTarget(entry?.displayName ?? id)})`;
  }

  #page(id: string, heading = ''): string {
    const page = this.#names.page(id);
    if (!page) return escaped(m.editor_reference_unseen());
    const title = page.title.trim() || m.editor_reference_untitled();
    const words = escaped(heading === '' ? title : `${title} › ${heading}`);
    return page.href === undefined ? words : `[${words}](${destination(page.href)})`;
  }

  #list(node: DocNode, marker: string): string {
    const start = Number(node.attrs?.start ?? 1);
    return childrenOf(node)
      .map((item, index) => {
        const inner = this.blocks(childrenOf(item), true);
        if (node.type === 'orderedList') {
          const lead = `${String(start + index)}${marker} `;
          return prefixed(inner, lead, ' '.repeat(lead.length));
        }
        const check = item.attrs?.checked === true ? '[x] ' : '[ ] ';
        return prefixed(inner, `${marker} ${node.type === 'taskList' ? check : ''}`, '  ');
      })
      .join('\n');
  }

  /** A toggle in HTML, as GitHub has it: its line there is no Markdown, so it is words alone. */
  #toggle(node: DocNode): string {
    const [summary, content] = childrenOf(node);
    const words = childrenOf(summary)
      .map((child) => this.#words(child))
      .join('')
      .trim()
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;');
    const inner = this.blocks(childrenOf(content));
    const open = `<details>\n<summary>${words}</summary>\n\n`;
    return `${open}${inner === '' ? '' : `${inner}\n\n`}</details>`;
  }

  /** What a node of a line says, without any mark. */
  #words(node: DocNode): string {
    switch (node.type) {
      case 'text':
        return node.marks?.some(({ type }) => type === 'suggestionInsert') ? '' : (node.text ?? '');
      case 'mention':
        return `@${this.#names.person(attr(node, 'userId'))}`;
      case 'reference': {
        const page = this.#names.page(attr(node, 'id'));
        return page
          ? page.title.trim() || m.editor_reference_untitled()
          : m.editor_reference_unseen();
      }
      case 'inlineMath':
        return attr(node, 'latex');
      default:
        return ' ';
    }
  }

  /**
   * A table with every cell in its column: a merged cell is written in the first of its
   * places and the others are empty. Its first row is its head: Markdown has no other table.
   */
  #table(node: DocNode): string {
    const covered: number[] = [];
    const rows = childrenOf(node).map((row) => {
      const written: string[] = [];
      const passCovered = (): void => {
        while ((covered[written.length] ?? 0) > 0) {
          covered[written.length] = (covered[written.length] ?? 0) - 1;
          written.push('');
        }
      };
      for (const cell of childrenOf(row)) {
        passCovered();
        const text = this.#cell(cell);
        for (let column = 0; column < Number(cell.attrs?.colspan ?? 1); column += 1) {
          covered[written.length] = Number(cell.attrs?.rowspan ?? 1) - 1;
          written.push(column === 0 ? text : '');
        }
      }
      passCovered();
      return written;
    });
    const width = Math.max(1, ...rows.map(({ length }) => length));
    const lines = rows.map((row) => {
      const cells = Array.from({ length: width }, (_, column) => row[column] ?? '');
      return `| ${cells.join(' | ')} |`;
    });
    lines.splice(1, 0, `|${' --- |'.repeat(width)}`);
    return lines.join('\n');
  }

  /** Everything a cell holds, in one line. */
  #cell(cell: DocNode): string {
    const parts: string[] = [];
    const visit = (node: DocNode): void => {
      if (node.type === 'codeBlock') {
        const code = childrenOf(node)
          .map(({ text }) => text ?? '')
          .join('');
        if (code.trim() !== '') parts.push(codeSpan(code.replace(/\s*\n\s*/g, ' ').trim()));
      } else if (['paragraph', 'heading', 'detailsSummary'].includes(node.type)) {
        parts.push(this.#lines(childrenOf(node)).join(' ').trim());
      } else if (node.content) {
        node.content.forEach(visit);
      } else if (node.type === 'blockMath') {
        parts.push(`$${attr(node, 'latex')}$`);
      } else {
        parts.push(this.#embed(node));
      }
    };
    childrenOf(cell).forEach(visit);
    return parts
      .filter((part) => part !== '')
      .join(' ')
      .replace(/\s*\n\s*/g, ' ')
      .replace(/\|/g, '\\|');
  }

  /** The lines of a run of inline nodes, their marks opened and closed as few times as they may be. */
  #lines(nodes: readonly DocNode[]): string[] {
    const shown = nodes.filter(
      ({ marks }) => !marks?.some(({ type }) => type === 'suggestionInsert'),
    );
    while (shown.at(-1)?.type === 'hardBreak') shown.pop();
    const lines: Piece[][] = [[]];
    shown.forEach((node, index) => {
      if (node.type === 'hardBreak') lines.push([]);
      else lines.at(-1)?.push(...this.#pieces(node, shown[index - 1], shown[index + 1]));
    });
    return lines.map(joined);
  }

  #pieces(node: DocNode, before: DocNode | undefined, after: DocNode | undefined): Piece[] {
    const marks = marksOf(node);
    switch (node.type) {
      case 'text': {
        const text = node.text ?? '';
        if (node.marks?.some(({ type }) => type === 'code')) {
          return [{ written: codeSpan(text), marks }];
        }
        if (isBareAddress(node, before, after)) return [{ written: text, marks: [] }];
        // The spaces at the edges of marked text are outside its marks, which close on no space.
        const [, lead = '', core = '', trail = ''] = /^(\s*)([^]*?)(\s*)$/.exec(text) ?? [];
        const around = marks.filter(({ opening }) => opening === '[');
        return [
          { written: escaped(lead), marks: around },
          { written: escaped(core), marks },
          { written: escaped(trail), marks: around },
        ].filter(({ written }) => written !== '');
      }
      case 'mention':
        return [{ written: escaped(this.#words(node)), marks }];
      case 'reference':
        // A link holds no other link.
        return [
          { written: this.#page(attr(node, 'id')), marks: marks.filter((o) => o.opening !== '[') },
        ];
      case 'inlineMath':
        return [{ written: `$${attr(node, 'latex')}$`, marks }];
      default:
        return [];
    }
  }
}

/** Pieces after one another, each mark closed only where the next piece is without it. */
function joined(pieces: readonly Piece[]): string {
  let out = '';
  let open: readonly Open[] = [];
  for (const { written, marks } of [...pieces, { written: '', marks: [] }]) {
    let kept = 0;
    while (
      kept < open.length &&
      open[kept]?.opening === marks[kept]?.opening &&
      open[kept]?.closing === marks[kept]?.closing
    ) {
      kept += 1;
    }
    for (const { closing } of open.slice(kept).reverse()) out += closing;
    for (const { opening } of marks.slice(kept)) out += opening;
    out += written;
    open = marks;
  }
  return out;
}

/** The blocks of a body in GitHub's Markdown, ending in a new line; empty for an empty body. */
export function markdownCopyOf(blocks: readonly DocNode[], names: CopyNames): string {
  const text = new CopyWriter(names).blocks(blocks);
  return text === '' ? '' : `${text}\n`;
}
