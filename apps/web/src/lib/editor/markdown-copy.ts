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

import { escapeXml } from '$lib/logic/xml.ts';

import { formatAttachmentTarget, type AttachmentLookup } from './attachments-markdown.ts';
import {
  attr,
  breakAfter,
  codeSpan,
  destination,
  escaped,
  inOneLine,
  isBareAddress,
  isCode,
  joined,
  longestRun,
  marksOf,
  writtenNodes,
  type Piece,
} from './markdown-inline.ts';
import type { DocNode } from './schema.ts';

export interface CopyNames {
  /** The name of a person mentioned. */
  readonly person: (userId: string) => string;
  /** The title and the whole address of what a reference names; nothing where the reader may not see it. */
  readonly page: (id: string) => { title: string; href?: string | undefined } | undefined;
  readonly attachments: AttachmentLookup;
}

const ALERTS: Readonly<Record<string, string>> = {
  tip: 'TIP',
  warn: 'WARNING',
  danger: 'CAUTION',
};

const childrenOf = (node: DocNode | undefined): readonly DocNode[] => node?.content ?? [];
/** What would make a line another block than a paragraph: a heading, a list, a quote, a rule, a table. */
const STARTS_A_BLOCK =
  /^(?:#{1,6}(?=\s|$)|[-+](?=\s|$)|>|\||:::|[-:](?=[\s|:-]*$)|=(?==*\s*$)|\d{1,9}(?=[.)](?:\s|$)))/;

/** A whole line of a paragraph, its edges bare (Markdown drops the spaces there). */
function lineOf(written: string): string {
  let [start, end] = [0, written.length];
  while (/[ \t]/.test(written.charAt(start))) start += 1;
  while (end > start && /[ \t]/.test(written.charAt(end - 1))) end -= 1;
  return written
    .slice(start, end)
    .replace(STARTS_A_BLOCK, (mark) => (/^\d/.test(mark) ? `${mark}\\` : `\\${mark}`));
}

/** A backslash right before a `|`, itself behind none. */
const BACKSLASH_AND_BAR = /(?<!\\)((?:\\\\)*)\\\|/;

/** A comment of a formula, behind any number of whole `\\`. */
const COMMENT = /(?<!\\)((?:\\\\)*)%.*/g;

/** A formula in one line, without its comments: they end with their lines, and would hide the rest. */
const formulaLine = (latex: string): string =>
  /[\r\n]/.test(latex) ? inOneLine(latex.replace(COMMENT, '$1')) : latex;

/** What a line may start another block with, in the middle of a paragraph too. */
const MAY_START_A_BLOCK = /^(?:[-+*#>|:~`_<]|=+$|\d+[.)])/;

/**
 * A formula of its own. It is one paragraph to Markdown, so a blank line would end it, and
 * `+ b` in a line of its own be a list: no line is blank, and where one could start another
 * block all are one. Neither says anything in a formula. One without a sign is not written.
 */
function displayOf(latex: string): string {
  const lines = latex.split(/[\r\n]+/).filter((line) => line.trim() !== '');
  const parted = lines.slice(1).some((line) => MAY_START_A_BLOCK.test(line.trim()));
  const written = parted ? formulaLine(latex) : lines.join('\n');
  return written === '' ? '' : `$$${written}$$`;
}

/**
 * A formula in a line. In a cell `|` is written `\|`, and nothing writes a `\|` of the
 * formula itself: `\Vert` is the same sign.
 */
function formulaOf(node: DocNode, inCell: boolean): string {
  const latex = formulaLine(attr(node, 'latex'));
  const each = new RegExp(BACKSLASH_AND_BAR, 'g');
  return `$${inCell ? latex.replace(each, '$1\\Vert ').trim() : latex}$`;
}

/** The text of a cell with its bars escaped: each `|` behind an odd number of backslashes. */
const barsEscaped = (text: string): string =>
  text.replace(/(?<!\\)\\*\|/g, (bar) => (bar.length % 2 === 1 ? `${bar.slice(0, -1)}\\|` : bar));

/** Code in a line. No code in a cell holds `\|`, so it is written there as text, every letter of it. */
const codeOf = (code: string, inCell: boolean): string =>
  inCell && BACKSLASH_AND_BAR.test(code) ? escaped(code) : codeSpan(code);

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
      case 'paragraph': {
        const lines = this.#lines(childrenOf(node)).map(lineOf);
        // Nothing is broken before the end of a paragraph: a backslash there is a letter.
        while (lines.at(-1) === '') lines.pop();
        const last = lines.pop() ?? '';
        return lines.map((line) => line + breakAfter(line)).join('') + last;
      }
      case 'heading': {
        const text = this.#lines(childrenOf(node)).join(' ').trim();
        const hashes = '#'.repeat(Math.min(6, Math.max(1, Number(node.attrs?.level ?? 1))));
        // A run of `#` at its end would be read as the end of its mark.
        return `${hashes} ${text.replace(/(?<!\S)#+$/, '\\$&')}`.trimEnd();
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
        return displayOf(attr(node, 'latex'));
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
        const inner = this.#entry(childrenOf(item), node.type === 'taskList');
        if (node.type === 'orderedList') {
          const lead = `${String(start + index)}${marker} `;
          return prefixed(inner, lead, ' '.repeat(lead.length));
        }
        const check = item.attrs?.checked === true ? '[x] ' : '[ ] ';
        return prefixed(inner, `${marker} ${node.type === 'taskList' ? check : ''}`, '  ');
      })
      .join('\n');
  }

  /**
   * What an entry of a list holds. A box is one only before words of its own line, so a
   * task without any has a space there that shows nothing (and is read back as nothing).
   */
  #entry(nodes: readonly DocNode[], isTask: boolean): string {
    const inner = this.blocks(nodes, true);
    const [first] = nodes;
    const starts = first?.type === 'paragraph' && this.#block(first, '').trim() !== '';
    // `- ---` is a rule and no entry with one in it.
    if (starts || !(isTask || inner.startsWith('---'))) return inner;
    return inner === '' ? '&nbsp;' : `&nbsp;\n\n${inner}`;
  }

  /** A toggle in HTML, as GitHub has it: its line there is no Markdown, so it is words alone. */
  #toggle(node: DocNode): string {
    const [summary, content] = childrenOf(node);
    const words = childrenOf(summary)
      .map((child) => this.#words(child))
      .join('')
      .trim();
    const inner = this.blocks(childrenOf(content));
    const open = `<details>\n<summary>${escapeXml(words)}</summary>\n\n`;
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
        if (code.trim() !== '') parts.push(codeOf(inOneLine(code), true));
      } else if (['paragraph', 'heading', 'detailsSummary'].includes(node.type)) {
        parts.push(this.#lines(childrenOf(node), true).join(' ').trim());
      } else if (node.content) {
        node.content.forEach(visit);
      } else if (node.type === 'blockMath') {
        parts.push(formulaOf(node, true));
      } else {
        parts.push(this.#embed(node));
      }
    };
    childrenOf(cell).forEach(visit);
    return barsEscaped(inOneLine(parts.filter((part) => part !== '').join(' ')));
  }

  /** The lines of a run of inline nodes, their marks opened and closed as few times as they may be. */
  #lines(nodes: readonly DocNode[], inCell = false): string[] {
    const shown = writtenNodes(nodes);
    const lines: Piece[][] = [[]];
    shown.forEach((node, index) => {
      if (node.type === 'hardBreak') lines.push([]);
      else if (isBareAddress(node, shown[index - 1], shown[index + 1])) {
        lines.at(-1)?.push({ written: node.text ?? '', marks: [] });
      } else lines.at(-1)?.push(...this.#pieces(node, inCell));
    });
    return lines.map(joined);
  }

  #pieces(node: DocNode, inCell: boolean): Piece[] {
    const marks = marksOf(node);
    switch (node.type) {
      case 'text': {
        const text = node.text ?? '';
        if (isCode(node)) return [{ written: codeOf(text, inCell), marks }];
        // The spaces at the edges of marked text are outside its marks, which close on no space.
        const start = text.length - text.trimStart().length;
        const end = Math.max(start, text.trimEnd().length);
        const around = marks.filter(({ opening }) => opening === '[');
        return [
          { written: escaped(text.slice(0, start)), marks: around },
          { written: escaped(text.slice(start, end)), marks, isText: around.length === 0 },
          { written: escaped(text.slice(end)), marks: around },
        ];
      }
      case 'mention':
        return [{ written: escaped(this.#words(node)), marks }];
      case 'reference':
        // A link holds no other link.
        return [
          { written: this.#page(attr(node, 'id')), marks: marks.filter((o) => o.opening !== '[') },
        ];
      case 'inlineMath':
        return [{ written: formulaOf(node, inCell), marks }];
      default:
        return [];
    }
  }
}

/** The blocks of a body in GitHub's Markdown, ending in a new line; empty for an empty body. */
export function markdownCopyOf(blocks: readonly DocNode[], names: CopyNames): string {
  const text = new CopyWriter(names).blocks(blocks);
  return text === '' ? '' : `${text}\n`;
}
