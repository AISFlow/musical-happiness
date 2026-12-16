/**
 * A body as Markdown to edit as text (MarkdownSourceEditor.svelte), and the
 * text back into the body.
 *
 * Each block of the document is written as Markdown where the Markdown reads
 * back (`markdownToBlocks`, then the references) as that very block: text and
 * its marks, headings, lists and tasks, quotes, callouts (`> [!NOTE]`), code,
 * rules, math (`$x$`, `$$x$$`), a reference as `[[Title]]` and a transclusion
 * as `![[Title]]` or `![[Title#Heading]]`. A block that does not (a table, a
 * file, a board's view, a person named) is a line of its own that stands for
 * it, `%%fvoci:N%%`, and is put back as it was.
 *
 * A reference or a transclusion is written by its title where the title names
 * it alone and reads back so, else by its identifier; either is read back. A
 * `[[...]]` that names nothing known stays the text it is.
 *
 * What the text changed goes back alone (`changedRange`): the blocks before
 * and after the first and last that changed are left as they are in the
 * document, others' edits to them too.
 */
import type { Editor as TiptapEditor } from '@tiptap/core';

import {
  collectAttachmentFileIds,
  formatAttachmentTarget,
  resolveAttachmentTarget,
  resolveAttachmentsForBlocks,
  type AttachmentLookup,
} from './attachments-markdown.ts';
import { markdownToBlocks } from './markdown.ts';
import { toStoredDoc, validateDoc, type DocMark, type DocNode } from './schema.ts';
import { isBlockId, isTransclusionHeading } from './schema-rules.ts';
import { SUGGEST_META } from './suggestion-actions.ts';

export { collectAttachmentFileIds, resolveAttachmentsForBlocks };

/** The line that stands for a block that is not written as Markdown. */
const TOKEN = /^%%fvoci:(\d+)%%$/;
/** A reference or a transclusion in text: `[[label]]`, `![[label]]`, `![[label#heading]]`. */
const LINKED = /(!?)\[\[([^\]\n]+)\]\]/g;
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

type Canonical = SourceNames['canonical'];

/** A body as text, and the blocks it was written from. */
export interface Source {
  text: string;
  /** The document's blocks, each as the text stands for it, in order. */
  blocks: readonly DocNode[];
  /** The title each label written stands for: `label → id`. */
  labels: ReadonlyMap<string, string>;
  /** Container attachment lookup used when this source was written. */
  attachments?: AttachmentLookup | undefined;
}

class Unwritable extends Error {}

function attr(of: DocNode | DocMark, name: string): string {
  const value = of.attrs?.[name];
  return typeof value === 'string' || typeof value === 'number' ? String(value) : '';
}

/** `text` with what Markdown would read as more than text escaped. */
export function escaped(text: string): string {
  return text.replace(/[\\`*_[\]<>#~|$]/g, (character) => `\\${character}`);
}

class Writer {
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

/** The nodes `text` stands for, its `[[label]]`s read as references where `resolve` knows them. */
function withReferences(node: DocNode, resolve: (label: string) => string | undefined): DocNode[] {
  if (node.type !== 'text') {
    if (!node.content || node.type === 'codeBlock') return [node];
    const content = node.content.flatMap((child) => withReferences(child, resolve));
    return [{ ...node, content }];
  }
  const text = node.text ?? '';
  if (node.marks?.some((mark) => mark.type === 'code') || !text.includes('[[')) return [node];
  const parts: DocNode[] = [];
  let from = 0;
  for (const found of text.matchAll(LINKED)) {
    const id = found[1] === '' ? resolve(found[2] ?? '') : undefined;
    if (id === undefined) continue;
    if (found.index > from) parts.push({ ...node, text: text.slice(from, found.index) });
    parts.push({ type: 'reference', attrs: { id } });
    from = found.index + found[0].length;
  }
  if (from < text.length) parts.push({ ...node, text: text.slice(from) });
  return parts;
}

/** A paragraph that is a transclusion alone (`![[label#heading]]`), as that transclusion. */
function asTransclusion(
  node: DocNode,
  resolve: (label: string) => string | undefined,
): DocNode | undefined {
  const only =
    node.type === 'paragraph' && node.content?.length === 1 ? node.content[0] : undefined;
  const whole =
    only?.type === 'text' && !only.marks?.length
      ? /^!\[\[([^\]\n]+)\]\]$/.exec(only.text ?? '')
      : null;
  if (!whole?.[1]) return undefined;
  const at = whole[1].indexOf('#');
  const label = at < 0 ? whole[1] : whole[1].slice(0, at);
  const heading = at < 0 ? undefined : whole[1].slice(at + 1);
  const id = resolve(label.trim());
  if (
    id === undefined ||
    (heading !== undefined && (!isTransclusionHeading(heading) || heading.includes('\0')))
  ) {
    return undefined;
  }
  return { type: 'transclusion', attrs: heading === undefined ? { id } : { id, heading } };
}

/** The body as text to edit. */
export function sourceOf(blocks: readonly DocNode[], names: SourceNames): Source {
  const writer = new Writer(names);
  const parts = blocks.map((block, index) => {
    const kept = new Map(writer.labels);
    try {
      const text = writer.block(block);
      const back = readSource(text, {
        blocks: [],
        labels: writer.labels,
        attachments: names.attachments,
      });
      if (back.length === 1 && same(back[0], block, names.canonical)) return text;
    } catch (error) {
      if (!(error instanceof Unwritable)) throw error;
    }
    writer.labels.clear();
    for (const [label, id] of kept) writer.labels.set(label, id);
    return `%%fvoci:${String(index)}%%`;
  });
  return {
    text: parts.join('\n\n'),
    blocks,
    labels: writer.labels,
    ...(names.attachments ? { attachments: names.attachments } : {}),
  };
}

/** Whether two blocks are the same, as the document holds them (no attribute left empty). */
function same(a: DocNode | undefined, b: DocNode | undefined, canonical: Canonical): boolean {
  if (a === undefined || b === undefined) return false;
  try {
    const [x, y] = canonical ? [canonical(a), canonical(b)] : [a, b];
    return JSON.stringify(trimmed(x)) === JSON.stringify(trimmed(y));
  } catch {
    // A block the editor cannot hold is no block of the document.
    return false;
  }
}

/** A node without its attributes that are empty, and its keys in order, to compare. */
function trimmed(node: DocNode): unknown {
  const attrs = Object.entries(node.attrs ?? {})
    .filter(
      ([name, value]) =>
        value !== null &&
        value !== undefined &&
        !(node.type === 'image' && name === 'alt' && value === ''),
    )
    .sort(([a], [b]) => (a < b ? -1 : 1));
  return {
    type: node.type,
    ...(attrs.length > 0 ? { attrs: Object.fromEntries(attrs) } : {}),
    ...(node.text === undefined ? {} : { text: node.text }),
    ...(node.marks?.length ? { marks: node.marks.map((mark) => trimmed(mark as DocNode)) } : {}),
    ...(node.content?.length ? { content: node.content.map(trimmed) } : {}),
  };
}

/** The blocks a text in source stands for, the blocks it was written from put back by their lines. */
export function readSource(
  text: string,
  from: Pick<Source, 'blocks' | 'labels' | 'attachments'>,
): DocNode[] {
  const resolve = (label: string): string | undefined =>
    isBlockId(label) ? label : from.labels.get(label);
  const { attachments } = from;
  const resolveAttachment = attachments
    ? (href: string, kind: 'image' | 'link') => {
        const fileId = resolveAttachmentTarget(href, attachments);
        return fileId === undefined
          ? undefined
          : { kind: kind === 'image' ? ('image' as const) : ('file' as const), fileId };
      }
    : undefined;
  const { content } = markdownToBlocks(text, resolveAttachment ? { resolveAttachment } : undefined);
  return content.map((node) => {
    const only =
      node.type === 'paragraph' && node.content?.length === 1 ? node.content[0] : undefined;
    const token = only?.type === 'text' && !only.marks?.length ? TOKEN.exec(only.text ?? '') : null;
    const kept = token ? from.blocks[Number(token[1])] : undefined;
    if (kept) return kept;
    return asTransclusion(node, resolve) ?? withReferences(node, resolve)[0] ?? node;
  });
}

/** How many blocks two lists have alike at their heads, and then at their tails. */
function sameEnds(
  a: readonly DocNode[],
  b: readonly DocNode[],
  canonical: Canonical,
): { head: number; tail: number } {
  let head = 0;
  while (head < a.length && head < b.length && same(b[head], a[head], canonical)) head += 1;
  let tail = 0;
  while (
    tail < a.length - head &&
    tail < b.length - head &&
    same(b[b.length - 1 - tail], a[a.length - 1 - tail], canonical)
  ) {
    tail += 1;
  }
  return { head, tail };
}

/** What the text changed, to put in the document as it is now. */
export type SourceChange =
  | { start: number; end: number; blocks: DocNode[] }
  /** Others changed the blocks the text changed, meanwhile: nothing is put in. */
  | 'conflict';

/**
 * What the text changed: the blocks of the document as it is now (`now`),
 * from `start` up to `end`, to put `blocks` in the place of. The text was
 * written from `before`; what others changed since (`before` to `now`)
 * stands: where it is wholly before or after what the text changed, the
 * change goes in beside it, and where the two meet it is a `conflict`.
 * `undefined` where the text changed nothing.
 */
export function changedRange(
  before: readonly DocNode[],
  after: readonly DocNode[],
  now: readonly DocNode[],
  canonical?: Canonical,
): SourceChange | undefined {
  const mine = sameEnds(before, after, canonical);
  if (mine.head === before.length && mine.head === after.length) return undefined;
  const blocks = after.slice(mine.head, after.length - mine.tail);
  const theirs = sameEnds(before, now, canonical);
  const untouched = theirs.head === before.length && before.length === now.length;
  // The blocks of `before` the text changed, and those others changed: `[from, to)`.
  const [from, to] = [mine.head, before.length - mine.tail];
  const [otherFrom, otherTo] = [theirs.head, before.length - theirs.tail];
  if (untouched || otherFrom >= to) return { start: from, end: to, blocks };
  if (otherTo <= from) {
    const shift = now.length - before.length;
    return { start: from + shift, end: to + shift, blocks };
  }
  return 'conflict';
}

export type CommitMarkdownResult =
  { ok: true; source: Source } | { ok: false; problem: 'invalid' | 'conflict' };

/**
 * Applies edits from Markdown `text` relative to `source` back into `shown`.
 * `edited` marks the transaction as a direct edit (ignored by suggestion tracking).
 */
export function commitMarkdownSource(
  shown: TiptapEditor,
  source: Source,
  text: string,
  names: SourceNames,
  edited = false,
): CommitMarkdownResult {
  const blocks = (): DocNode[] => shown.getJSON().content as DocNode[];
  const attachments = names.attachments ?? source.attachments;
  const range = changedRange(
    source.blocks,
    readSource(text, { blocks: source.blocks, labels: source.labels, attachments }),
    blocks(),
    names.canonical,
  );
  if (range === 'conflict') return { ok: false, problem: 'conflict' };
  if (range) {
    try {
      const nodes = range.blocks.map((block) => {
        const node = shown.schema.nodeFromJSON(block);
        node.check();
        return node;
      });
      const { doc } = shown.state;
      const starts: number[] = [];
      doc.forEach((_, offset) => {
        starts.push(offset);
      });
      starts.push(doc.content.size);
      const end = doc.content.size;
      const tr = shown.state.tr.replaceWith(
        starts[range.start] ?? end,
        starts[range.end] ?? end,
        nodes,
      );
      const paragraph = shown.schema.nodes.paragraph;
      if (tr.doc.childCount === 0 && paragraph) tr.insert(0, paragraph.create());
      tr.doc.check();
      if (validateDoc(toStoredDoc(tr.doc.toJSON() as DocNode)).length > 0) {
        return { ok: false, problem: 'invalid' };
      }
      if (edited) tr.setMeta(SUGGEST_META, true);
      shown.view.dispatch(tr);
      // Not taken (while suggesting, what takes no suggestion mark): the text stays here.
      if (shown.state.doc === doc) return { ok: false, problem: 'invalid' };
    } catch {
      return { ok: false, problem: 'invalid' };
    }
  }
  return { ok: true, source: sourceOf(blocks(), names) };
}
