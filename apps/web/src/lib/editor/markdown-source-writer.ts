/**
 * The blocks of a body written as Markdown to edit as text (`markdown-source.ts`), and the
 * line that stands for one that is not written so (`Unwritable`).
 */
import { formatAttachmentTarget, type AttachmentLookup } from './attachments-markdown.ts';
import type { DocMark, DocNode } from './schema.ts';
import { isBlockId, isTransclusionHeading } from './schema-rules.ts';

/** The line that stands for a block that is not written as Markdown. */
export const TOKEN = /^%%fvoci:(\d+)%%$/;
/** Callout tones as alerts, and back. */
const ALERT_OF: Record<string, string> = {
  info: 'NOTE',
  tip: 'TIP',
  warn: 'WARNING',
  danger: 'CAUTION',
};

/** Titles of what a body names, and how the editor holds a block. */
export interface SourceNames {
  /** The title of what `id` names, if known. */
  titleOf: (id: string) => string | undefined;
  /** A block as the editor holds it, its attributes' defaults filled in; as it is, without. */
  canonical?: ((node: DocNode) => DocNode) | undefined;
  /** Container attachment filenames, so `image` and `file` blocks round-trip as CommonMark. */
  attachments?: AttachmentLookup | undefined;
}

export class Unwritable extends Error {}

function attr(of: DocNode | DocMark, name: string): string {
  const value = of.attrs?.[name];
  return typeof value === 'string' || typeof value === 'number' ? String(value) : '';
}

/** `text` with what Markdown would read as more than text escaped. */
export function escaped(text: string): string {
  return text.replace(/[\\`*_[\]<>#~|$]/g, (character) => `\\${character}`);
}

export class Writer {
  readonly labels = new Map<string, string>();
  readonly #names: SourceNames;

  constructor(names: SourceNames) {
    this.#names = names;
  }

  /** The label of `id`: its title where it names it alone and can be written so, else the identifier. */
  label(id: string, transcluded: boolean): string {
    const title = this.#names.titleOf(id)?.trim();
    const writable =
      title !== undefined &&
      title !== '' &&
      !isBlockId(title) &&
      !/[\]\n|]/.test(title) &&
      !(transcluded && title.includes('#'));
    const taken = writable ? this.labels.get(title) : undefined;
    if (!writable || (taken !== undefined && taken !== id)) return id;
    this.labels.set(title, id);
    return title;
  }

  marked(text: string, mark: DocMark): string {
    switch (mark.type) {
      case 'bold':
        return `**${text}**`;
      case 'italic':
        return `*${text}*`;
      case 'strike':
        return `~~${text}~~`;
      case 'link':
        return `[${text}](<${attr(mark, 'href')}>)`;
      default:
        throw new Unwritable();
    }
  }

  inline(node: DocNode): string {
    switch (node.type) {
      case 'text': {
        const marks = node.marks ?? [];
        const text = node.text ?? '';
        if (marks.some((mark) => mark.type === 'code')) {
          if (marks.length > 1 || text.includes('`')) throw new Unwritable();
          return `\`${text}\``;
        }
        return marks.reduce((done, mark) => this.marked(done, mark), escaped(text));
      }
      case 'hardBreak':
        return '\\\n';
      case 'reference':
        return `[[${this.label(attr(node, 'id'), false)}]]`;
      case 'inlineMath': {
        const latex = attr(node, 'latex');
        if (latex.includes('$') || latex.trim() !== latex || latex === '') throw new Unwritable();
        return `$${latex}$`;
      }
      default:
        throw new Unwritable();
    }
  }

  line(node: DocNode): string {
    return (node.content ?? []).map((child) => this.inline(child)).join('');
  }

  items(list: DocNode, marker: (index: number, item: DocNode) => string): string {
    return (list.content ?? [])
      .map((item, index) => {
        const lead = marker(index, item);
        return indented(this.blocks(item.content ?? []), lead, ' '.repeat(lead.length));
      })
      .join('\n');
  }

  blocks(nodes: readonly DocNode[]): string {
    return nodes.map((node) => this.block(node)).join('\n\n');
  }

  block(node: DocNode): string {
    switch (node.type) {
      case 'paragraph': {
        const text = this.line(node);
        if (text.trim() === '' || TOKEN.test(text.trim())) throw new Unwritable();
        return text;
      }
      case 'heading': {
        const level = Number(node.attrs?.level ?? 1);
        return `${'#'.repeat(level)} ${this.line(node)}`;
      }
      case 'bulletList':
        return this.items(node, () => '- ');
      case 'orderedList': {
        const start = Number(node.attrs?.start ?? 1);
        return this.items(node, (index) => `${String(start + index)}. `);
      }
      case 'taskList':
        return this.items(node, (_, item) => (item.attrs?.checked === true ? '- [x] ' : '- [ ] '));
      case 'blockquote':
        return indented(this.blocks(node.content ?? []), '> ', '> ');
      case 'callout': {
        const alert = ALERT_OF[attr(node, 'tone')];
        if (alert === undefined) throw new Unwritable();
        return indented(`[!${alert}]\n${this.blocks(node.content ?? [])}`, '> ', '> ');
      }
      case 'codeBlock':
        return fenced(node);
      case 'horizontalRule':
        return '---';
      case 'blockMath': {
        const latex = attr(node, 'latex');
        if (latex.includes('$') || latex.trim() !== latex || latex === '') throw new Unwritable();
        return `$$${latex}$$`;
      }
      case 'transclusion': {
        const heading = attr(node, 'heading');
        if (
          heading !== '' &&
          (!isTransclusionHeading(heading) || heading.includes('\0') || /[\]\n]/.test(heading))
        ) {
          throw new Unwritable();
        }
        const label = this.label(attr(node, 'id'), true);
        return `![[${label}${heading === '' ? '' : `#${heading}`}]]`;
      }
      case 'image': {
        const entry = this.#names.attachments?.byId.get(attr(node, 'fileId'));
        if (!entry) throw new Unwritable();
        return `![${escaped(attr(node, 'alt'))}](${formatAttachmentTarget(entry.displayName)})`;
      }
      case 'file': {
        const entry = this.#names.attachments?.byId.get(attr(node, 'fileId'));
        if (!entry) throw new Unwritable();
        return `[${escaped(entry.originalName)}](${formatAttachmentTarget(entry.displayName)})`;
      }
      case 'columnList': {
        const cols = (node.content ?? []).map((col) => this.blocks(col.content ?? []));
        if (cols.length < 2 || cols.length > 3 || cols.some((c) => c.trim() === '')) {
          throw new Unwritable();
        }
        return `:::columns\n\n${cols.join('\n\n:::column\n\n')}\n\n:::`;
      }
      default:
        throw new Unwritable();
    }
  }
}

/** `text` with `prefix` before its first line and `rest` before the others. */
function indented(text: string, prefix: string, rest: string): string {
  return text
    .split('\n')
    .map((line, index) => (index === 0 ? prefix : rest) + line)
    .map((line) => line.trimEnd())
    .join('\n');
}

function fenced(node: DocNode): string {
  const code = (node.content ?? []).map((text) => text.text ?? '').join('');
  const longest = Math.max(2, ...[...code.matchAll(/`+/g)].map((run) => run[0].length));
  const fence = '`'.repeat(longest + 1);
  return `${fence}${attr(node, 'language')}\n${code}\n${fence}`;
}
