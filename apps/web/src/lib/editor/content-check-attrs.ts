/**
 * Enforces domain attribute invariants on collaborative ProseMirror nodes and
 * marks (`H-7`) without mutating `Y.Doc`: ProseMirror's schema omits
 * `AttributeSpec.validate` so `yXmlFragmentToProseMirrorRootNode` preserves
 * unknown or unvalidated remote content (`contracts/ydoc-vectors.json`), while
 * `CheckedCollaboration` pauses editing whenever an incoming Yjs transaction
 * carries invalid attributes.
 */
import type { Node as ProseMirrorNode } from '@tiptap/pm/model';

import {
  ACTION_BUTTON_LABEL_MAX,
  isActionButtonActions,
  isActionButtonIcon,
} from './action-button-schema.ts';
import {
  BOOKMARK_DESCRIPTION_MAX,
  BOOKMARK_DOMAIN_MAX,
  BOOKMARK_SITE_NAME_MAX,
  BOOKMARK_TITLE_MAX,
  isAllowedHref,
  isBlockId,
  isCalloutTone,
  isFileId,
  isLanguage,
  isSuggestionMeta,
  isUserId,
  isWebUrl,
  MAX_LATEX,
} from './schema.ts';
import { isTransclusionHeading } from './schema-rules.ts';
import { allowedSpan, MAX_TABLE_COLUMNS, MAX_TABLE_ROWS } from './table-grid.ts';

function checkBookmarkCardAttrs(attrs: Record<string, unknown>): void {
  if (!isWebUrl(attrs.url)) throw new RangeError('Invalid bookmarkCard url attribute');
  if (
    typeof attrs.domain !== 'string' ||
    attrs.domain.length === 0 ||
    attrs.domain.length > BOOKMARK_DOMAIN_MAX
  ) {
    throw new RangeError('Invalid bookmarkCard domain attribute');
  }
  if (
    typeof attrs.title !== 'string' ||
    attrs.title.length === 0 ||
    attrs.title.length > BOOKMARK_TITLE_MAX
  ) {
    throw new RangeError('Invalid bookmarkCard title attribute');
  }
  if (
    attrs.description !== undefined &&
    attrs.description !== null &&
    (typeof attrs.description !== 'string' || attrs.description.length > BOOKMARK_DESCRIPTION_MAX)
  ) {
    throw new RangeError('Invalid bookmarkCard description attribute');
  }
  if (
    attrs.siteName !== undefined &&
    attrs.siteName !== null &&
    (typeof attrs.siteName !== 'string' || attrs.siteName.length > BOOKMARK_SITE_NAME_MAX)
  ) {
    throw new RangeError('Invalid bookmarkCard siteName attribute');
  }
}

function checkActionButtonAttrs(attrs: Record<string, unknown>): void {
  if (
    typeof attrs.label !== 'string' ||
    attrs.label.length === 0 ||
    attrs.label.length > ACTION_BUTTON_LABEL_MAX
  ) {
    throw new RangeError('Invalid actionButton label attribute');
  }
  if (attrs.icon !== undefined && attrs.icon !== null && !isActionButtonIcon(attrs.icon)) {
    throw new RangeError('Invalid actionButton icon attribute');
  }
  if (!isActionButtonActions(attrs.actionsJson)) {
    throw new RangeError('Invalid actionButton actionsJson attribute');
  }
}

function checkNodeAttrs(node: ProseMirrorNode): void {
  const attrs = node.attrs as Record<string, unknown>;
  switch (node.type.name) {
    case 'orderedList': {
      const start = attrs.start;
      if (
        start !== undefined &&
        start !== null &&
        (typeof start !== 'number' ||
          !Number.isInteger(start) ||
          start < 0 ||
          start > 1_000_000_000)
      ) {
        throw new RangeError('Invalid orderedList start attribute');
      }
      break;
    }
    case 'codeBlock': {
      const language = attrs.language;
      if (language !== undefined && language !== null && !isLanguage(language)) {
        throw new RangeError('Invalid codeBlock language attribute');
      }
      break;
    }
    case 'image':
      if (!isFileId(attrs.fileId)) throw new RangeError('Invalid image fileId attribute');
      if (
        attrs.alt !== undefined &&
        attrs.alt !== null &&
        (typeof attrs.alt !== 'string' || attrs.alt.length > 1000)
      ) {
        throw new RangeError('Invalid image alt attribute');
      }
      break;
    case 'file':
      if (!isFileId(attrs.fileId)) throw new RangeError('Invalid file fileId attribute');
      break;
    case 'mention':
      if (!isUserId(attrs.userId)) throw new RangeError('Invalid mention userId attribute');
      break;
    case 'reference':
      if (!isBlockId(attrs.id)) throw new RangeError('Invalid reference id attribute');
      break;
    case 'transclusion':
      if (!isBlockId(attrs.id)) throw new RangeError('Invalid transclusion id attribute');
      if (
        attrs.heading !== undefined &&
        attrs.heading !== null &&
        !isTransclusionHeading(attrs.heading)
      )
        throw new RangeError('Invalid transclusion heading attribute');
      break;
    case 'syncedBlock':
      if (!isBlockId(attrs.id)) throw new RangeError('Invalid syncedBlock id attribute');
      break;
    case 'actionButton':
      checkActionButtonAttrs(attrs);
      break;
    case 'inlineMath':
    case 'blockMath':
      if (
        typeof attrs.latex !== 'string' ||
        attrs.latex.length === 0 ||
        attrs.latex.length > MAX_LATEX
      ) {
        throw new RangeError(`Invalid ${node.type.name} latex attribute`);
      }
      break;
    case 'tableCell':
    case 'tableHeader':
      if (
        allowedSpan(attrs.colspan ?? 1, MAX_TABLE_COLUMNS) === undefined ||
        allowedSpan(attrs.rowspan ?? 1, MAX_TABLE_ROWS) === undefined
      ) {
        throw new RangeError(`Invalid ${node.type.name} span attribute`);
      }
      break;
    case 'callout':
      if (!isCalloutTone(attrs.tone)) throw new RangeError('Invalid callout tone attribute');
      break;
    case 'bookmarkCard':
      checkBookmarkCardAttrs(attrs);
      break;
    default:
      break;
  }
  for (const mark of node.marks) {
    const markAttrs = mark.attrs as Record<string, unknown>;
    if (mark.type.name === 'link' && !isAllowedHref(markAttrs.href)) {
      throw new RangeError('Invalid link href attribute');
    } else if (mark.type.name === 'inlineComment' && !isBlockId(markAttrs.threadId)) {
      throw new RangeError('Invalid inlineComment threadId attribute');
    } else if (
      (mark.type.name === 'suggestionInsert' || mark.type.name === 'suggestionDelete') &&
      !isSuggestionMeta(markAttrs.meta)
    ) {
      throw new RangeError(`Invalid ${mark.type.name} meta attribute`);
    }
  }
}

export function checkSubtreeAttrs(root: ProseMirrorNode): void {
  checkNodeAttrs(root);
  root.descendants((node) => {
    checkNodeAttrs(node);
  });
}
