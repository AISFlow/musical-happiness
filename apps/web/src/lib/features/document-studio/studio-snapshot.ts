/**
 * A document of the studio as a file of its text, to be read anywhere: as it is shown, changes
 * not saved with it, or the older version looked at. A text file is what it says; a Word or
 * Hangul document is its paragraphs a line each, or Markdown with its headings and tables.
 *
 * The file is written on the reader's own device and nowhere else: nothing of it is kept on
 * this browser or sent (a diary's file is saved from here as it is downloaded from the diary).
 */
import { isMarkdownName } from '$lib/file-viewer/studio.ts';
import { markdownTable } from '$lib/logic/table-export.ts';
import { markdownText } from '$lib/logic/view-markdown.ts';
import { fileName, markedName } from '$lib/save.ts';

import type { Block } from './studio-blocks.ts';
import { canvasItems, type CanvasItem } from './studio-view.ts';

export type SnapshotFormat = 'txt' | 'md';

const MIME: Readonly<Record<SnapshotFormat, string>> = { txt: 'text/plain', md: 'text/markdown' };

/** What a document can be saved as: a text file as what it is, another as either. */
export function snapshotFormats(isText: boolean, name: string): readonly SnapshotFormat[] {
  if (isText) return [isMarkdownName(name) ? 'md' : 'txt'];
  return ['txt', 'md'];
}

/** A paragraph in Markdown; at its start, what would be read as a heading, a list or a quote is not. */
function paragraph(text: string): string {
  return markdownText(text, '<br>')
    .replace(/^(\d{1,9})([.)])/, '$1\\$2')
    .replace(/^(?=[>#+=-])/, '\\');
}

/** A heading in Markdown; a `#` it ends in, which would be read as closing it, is its own. */
const heading = (level: number, text: string): string =>
  `${'#'.repeat(Math.min(level, 6))} ${markdownText(text, ' ').replace(/(^|\s)(#+)$/, '$1\\$2')}`;

/** A Word or Hangul document's paragraphs in Markdown, `texts` being theirs as edited. */
export function documentMarkdown(blocks: readonly Block[], texts: readonly string[]): string {
  const textOf = (index: number): string => texts[index] ?? '';
  /** All that a cell holds, a table in it with the rest: Markdown has none in a cell. */
  const inCell = (items: readonly CanvasItem[]): string =>
    items
      .map((item) =>
        item.kind === 'block' ? textOf(item.index) : item.rows.flat().map(inCell).join('\n'),
      )
      .join('\n');
  const written = (item: CanvasItem): string => {
    if (item.kind === 'table') {
      // What is past the first row's cells is not shown: that row has as many as the longest one.
      const columns = item.rows.reduce((most, row) => Math.max(most, row.length), 0);
      return markdownTable(
        item.rows.map((row) => Array.from({ length: columns }, (_, at) => inCell(row[at] ?? []))),
      );
    }
    const level = blocks[item.index]?.level ?? 0;
    const text = textOf(item.index);
    if (level === 0 || text.trim() === '') return paragraph(text);
    return heading(level, text);
  };
  const parts = canvasItems(blocks)
    .map(written)
    .filter((part) => part !== '');
  return parts.length > 0 ? `${parts.join('\n\n')}\n` : '';
}

export interface Shown {
  readonly name: string;
  readonly isText: boolean;
  readonly blocks: readonly Block[];
  readonly texts: readonly string[];
  /** The older version shown, none for the document as edited: the file's name says which. */
  readonly version: number | undefined;
}

/** What is shown of a document as a file of `format`, and the name it is saved under. */
export function snapshotOf(shown: Shown, format: SnapshotFormat): { blob: Blob; name: string } {
  const { isText, blocks, texts, version } = shown;
  const text = isText || format === 'txt' ? texts.join('\n') : documentMarkdown(blocks, texts);
  const stem = shown.name.replace(/\.[^./\\]+$/, '');
  const name = fileName(stem, `.${format}`, 'FVOCI');
  return {
    blob: new Blob([text], { type: `${MIME[format]};charset=utf-8` }),
    // Marked after it is cut to what a name may be long, so that the version is never what is cut.
    name: version === undefined ? name : markedName(name, (cut) => `${cut} (v${version})`),
  };
}
