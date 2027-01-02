/**
 * The body a row of a spreadsheet makes of its Markdown, for the in-memory backend
 * (`spreadsheet-plan.ts`): what it names of files the sheet does not bundle is left out.
 */
import { markdownToBlocks } from '../../editor/markdown.ts';
import type { DocNode } from '../../editor/schema.ts';
import type { SpreadsheetWarning } from '../spreadsheet-import-types.ts';

import { warn } from './spreadsheet-read.ts';

/** Sentinel `fileId` used to mark unbundled local attachments while parsing Markdown cells. */
const DROPPED_ATTACHMENT_ID = '__fvoci_dropped_attachment__';
const ATTACHMENT_PATH = /^(?:(?:\.\.\/)+|\.\/)?attachments\/.+/;
const URI_SCHEME = /^[a-zA-Z][a-zA-Z0-9+.-]*:/;

function isUnbundledLocalAttachment(kind: 'image' | 'link', rawTarget: string): boolean {
  const target = rawTarget.trim();
  if (
    target === '' ||
    URI_SCHEME.test(target) ||
    target.startsWith('/') ||
    target.startsWith('#')
  ) {
    return false;
  }
  return ATTACHMENT_PATH.test(target) || kind === 'image';
}

function isDroppedLinkText(node: DocNode): boolean {
  if (node.type !== 'text' || !node.marks?.length) return false;
  return node.marks.some(
    (mark) =>
      mark.type === 'link' &&
      typeof mark.attrs?.href === 'string' &&
      isUnbundledLocalAttachment('link', mark.attrs.href),
  );
}

/**
 * Strips sentinel `image`/`file` nodes and inline `attachments/...` links from a parsed
 * document tree while keeping container invariants valid for `validateDoc`.
 */
function stripDroppedNodes(nodes: readonly DocNode[], hit: { dropped: boolean }): DocNode[] {
  const kept: DocNode[] = [];
  for (const node of nodes) {
    if (
      (node.type === 'image' || node.type === 'file') &&
      node.attrs?.fileId === DROPPED_ATTACHMENT_ID
    ) {
      hit.dropped = true;
      continue;
    }
    if (isDroppedLinkText(node)) {
      hit.dropped = true;
      continue;
    }
    if (!node.content) {
      kept.push(node);
      continue;
    }
    const content = stripDroppedNodes(node.content, hit);
    if (content.length === 0) {
      if (
        node.type === 'detailsContent' ||
        node.type === 'columnItem' ||
        node.type === 'tableCell' ||
        node.type === 'tableHeader'
      ) {
        kept.push({ ...node, content: [{ type: 'paragraph' }] });
      } else if (node.type === 'detailsSummary' || node.type === 'heading') {
        const { content: _, ...rest } = node;
        kept.push(rest);
      }
      continue;
    }
    if (
      (node.type === 'listItem' || node.type === 'taskItem') &&
      content[0]?.type !== 'paragraph'
    ) {
      kept.push({ ...node, content: [{ type: 'paragraph' }, ...content] });
      continue;
    }
    kept.push({ ...node, content });
  }
  return kept;
}

/**
 * The body a row's Markdown makes, if any. Relative attachment references
 * (`attachments/...`, `./attachments/...`, `../attachments/...`, or scheme-less
 * local images) name files that a spreadsheet import does not bundle: they are
 * left out, with a warning.
 */
export function bodyOf(
  markdown: string,
  row: number,
  column: number | undefined,
  warnings: SpreadsheetWarning[],
): DocNode | null {
  const { content } = markdownToBlocks(markdown, {
    resolveAttachment: (href, kind) =>
      isUnbundledLocalAttachment(kind, href)
        ? { kind: kind === 'image' ? 'image' : 'file', fileId: DROPPED_ATTACHMENT_ID }
        : undefined,
  });
  const hit = { dropped: false };
  const kept = stripDroppedNodes(content, hit);
  if (hit.dropped)
    warn(warnings, {
      code: 'bodyFilesDropped',
      row,
      ...(column === undefined ? {} : { column }),
    });
  return kept.length === 0 ? null : { type: 'doc', content: kept };
}
