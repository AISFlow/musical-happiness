/**
 * A bi-directional synced block embedded in a document body (`schema.ts`).
 *
 * The document stores only the synced block's `id` (`uuid`). Its live content,
 * usage locations, and permission state are fetched and rendered by
 * `SyncedBlockHost.mount`, while read-only bodies draw the same frame via
 * `synced-block-read.ts` with zero TipTap imports.
 */
import { mergeAttributes, Node, type Editor } from '@tiptap/core';
import { Fragment, type Node as ProseMirrorNode, type Slice } from '@tiptap/pm/model';
import { NodeSelection, Plugin, type EditorState, type Transaction } from '@tiptap/pm/state';

import { boardViewPlace } from './board-view-place.ts';
import { validateDoc, type DocNode } from './schema.ts';
import { isBlockId, MAX_SYNCED_BLOCKS } from './schema-rules.ts';
import { fromShared } from './shared-place.ts';
import {
  drawSyncedBlock,
  SYNCED_BLOCK_ATTRIBUTE,
  SYNCED_BLOCK_ID_ATTRIBUTE,
  syncedBlockTargetOf,
  type SyncedBlockHost,
} from './synced-block-read.ts';
import { DOCUMENT_ONLY } from './table.ts';

import './synced-block.css';

export const SYNCED_BLOCK = 'syncedBlock';

const SYNCED_LINK_PATTERNS = [
  /^fvoci-synced:\/\/([^/\s]+)\/([0-9a-f-]{36})$/i,
  /^(?:https?:\/\/[^/\s]+)?\/w\/([^/\s]+)\/synced-blocks\/([0-9a-f-]{36})\/?$/i,
] as const;

/** Parses a pasted synced-block link; returns the synced block ID if valid and in-workspace. */
export function parseSyncedBlockLink(
  text: string,
  expectedWorkspaceId?: string,
): string | undefined {
  const trimmed = text.trim();
  for (const pattern of SYNCED_LINK_PATTERNS) {
    const match = pattern.exec(trimmed);
    if (!match) continue;
    const [, workspaceId, id] = match;
    if (!id || !isBlockId(id.toLowerCase())) return undefined;
    if (expectedWorkspaceId !== undefined && workspaceId !== expectedWorkspaceId) return undefined;
    return id.toLowerCase();
  }
  return undefined;
}

/** Formats a shareable workspace-local synced-block link for clipboard copy. */
export function formatSyncedBlockLink(workspaceId: string, syncedBlockId: string): string {
  const origin = typeof window === 'undefined' ? '' : window.location.origin;
  return `${origin}/w/${workspaceId}/synced-blocks/${syncedBlockId}`;
}

/** Counts how many synced blocks `doc` holds. */
export function syncedBlockCount(doc: ProseMirrorNode): number {
  let count = 0;
  doc.descendants((node) => {
    if (node.type.name === SYNCED_BLOCK) count += 1;
    return !node.isTextblock;
  });
  return count;
}

function bringsSyncedBlock(tr: Transaction): boolean {
  return tr.steps.some((step) => {
    const { slice } = step as { slice?: Slice };
    let found = false;
    slice?.content.descendants((node) => {
      if (node.type.name === SYNCED_BLOCK) found = true;
      return !found && !node.isTextblock;
    });
    return found;
  });
}

const withinSyncedBlocks = (): Plugin =>
  new Plugin({
    filterTransaction(tr: Transaction, state: EditorState) {
      if (!tr.docChanged || fromShared(tr) || !bringsSyncedBlock(tr)) return true;
      const count = syncedBlockCount(tr.doc);
      return count <= MAX_SYNCED_BLOCKS || count <= syncedBlockCount(state.doc);
    },
  });

export interface SyncedBlockOptions extends Partial<SyncedBlockHost> {
  /** Whether synced blocks may be inserted or pasted in this editor (false in comments/diaries/inner synced editors). */
  allowed?: boolean;
}

declare module '@tiptap/core' {
  interface Commands<ReturnType> {
    syncedBlock: {
      /** Inserts a synced block reference at the current block position. */
      setSyncedBlock: (id: string) => ReturnType;
    };
  }
}

function putSyncedBlock(tr: Transaction, id: string, dispatch: boolean): boolean {
  const type = tr.doc.type.schema.nodes[SYNCED_BLOCK];
  const place = boardViewPlace(tr.selection);
  const validId = syncedBlockTargetOf(id);
  if (!type || !place || !validId || syncedBlockCount(tr.doc) >= MAX_SYNCED_BLOCKS) return false;
  if (dispatch) {
    tr.replaceWith(place.from, place.to, type.create({ id: validId }));
    tr.setSelection(NodeSelection.create(tr.doc, place.from)).scrollIntoView();
  }
  return true;
}

function detachSyncedBlockNode(
  editor: Editor,
  getPos: () => number | undefined,
  localBody: DocNode,
  syncedBlockId: string,
  detachUsage?: (id: string) => Promise<void>,
): void {
  const pos = getPos();
  if (pos === undefined) return;
  const current = editor.state.doc.nodeAt(pos);
  if (current?.type.name !== SYNCED_BLOCK) return;
  const rawChildren = Array.isArray(localBody.content) ? localBody.content : [];
  const pmNodes: ProseMirrorNode[] = [];
  for (const child of rawChildren) {
    if (child.type === SYNCED_BLOCK) continue;
    if (validateDoc({ type: 'doc', content: [child] }).length > 0) continue;
    pmNodes.push(editor.schema.nodeFromJSON(child));
  }
  const fallback = editor.schema.nodes.paragraph?.create();
  const fragment =
    pmNodes.length > 0
      ? Fragment.fromArray(pmNodes)
      : fallback
        ? Fragment.from(fallback)
        : Fragment.empty;
  const tr = editor.state.tr.replaceWith(pos, pos + current.nodeSize, fragment);
  editor.view.dispatch(tr);
  void detachUsage?.(syncedBlockId);
}

function syncedBlockPastePlugin(editor: Editor, options: SyncedBlockOptions): Plugin {
  return new Plugin({
    props: {
      handlePaste(_view, event) {
        if (options.allowed === false || !editor.isEditable) return false;
        const text = event.clipboardData?.getData('text/plain');
        if (!text) return false;
        const id = parseSyncedBlockLink(text, options.workspaceId);
        if (!id) return false;
        const inserted = editor.commands.setSyncedBlock(id);
        if (inserted) void options.attachUsage?.(id);
        return inserted;
      },
    },
  });
}

export const SyncedBlock = Node.create<SyncedBlockOptions>({
  name: SYNCED_BLOCK,
  group: DOCUMENT_ONLY,
  atom: true,
  draggable: true,
  selectable: true,

  addOptions() {
    return { allowed: true };
  },

  addAttributes() {
    return {
      id: {
        default: null,
        parseHTML: (element: HTMLElement) => element.getAttribute(SYNCED_BLOCK_ID_ATTRIBUTE),
        renderHTML: (attrs: { id?: string | null }) => ({ [SYNCED_BLOCK_ID_ATTRIBUTE]: attrs.id }),
      },
    };
  },

  parseHTML() {
    if (this.options.allowed === false) return [];
    return [
      {
        tag: `div[${SYNCED_BLOCK_ATTRIBUTE}][${SYNCED_BLOCK_ID_ATTRIBUTE}]`,
        getAttrs: (element: HTMLElement) =>
          isBlockId(element.getAttribute(SYNCED_BLOCK_ID_ATTRIBUTE)) ? null : false,
      },
    ];
  },

  renderHTML({ HTMLAttributes }) {
    return [
      'div',
      mergeAttributes(HTMLAttributes, { [SYNCED_BLOCK_ATTRIBUTE]: '', class: 'doc-synced-block' }),
    ];
  },

  renderText() {
    return '';
  },

  addNodeView() {
    const { mount, detachUsage } = this.options;
    return ({ node, HTMLAttributes, editor, getPos }) => {
      const dom = document.createElement('div');
      const attributes = mergeAttributes(HTMLAttributes, {
        [SYNCED_BLOCK_ATTRIBUTE]: '',
        class: 'doc-synced-block',
      });
      for (const [name, value] of Object.entries(attributes)) {
        if (value !== null && value !== undefined) dom.setAttribute(name, String(value));
      }
      dom.contentEditable = 'false';
      const place = document.createElement('div');
      place.className = 'doc-synced-block-place';
      dom.append(place);
      const id = syncedBlockTargetOf(node.attrs.id);
      const stop = drawSyncedBlock(place, id, mount, {
        get editable() {
          return editor.isEditable;
        },
        ...(id
          ? {
              detach: (localBody: DocNode) => {
                detachSyncedBlockNode(editor, getPos, localBody, id, detachUsage);
              },
            }
          : {}),
      });
      return {
        dom,
        stopEvent: (event) => event.target instanceof Element && place.contains(event.target),
        ignoreMutation: () => true,
        update: (updated) => updated.type === node.type && updated.attrs.id === node.attrs.id,
        destroy: stop,
      };
    };
  },

  addProseMirrorPlugins() {
    return this.options.allowed === false
      ? [withinSyncedBlocks()]
      : [withinSyncedBlocks(), syncedBlockPastePlugin(this.editor, this.options)];
  },

  addCommands() {
    return {
      setSyncedBlock:
        (id) =>
        ({ tr, dispatch }) =>
          putSyncedBlock(tr, id, dispatch !== undefined),
    };
  },
});
