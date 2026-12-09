/**
 * Multi-column layout nodes (`columnList` + `columnItem`) for `BodyEditor`:
 * `/2단` (`2-columns`) and `/3단` (`3-columns`) balanced column grids with
 * add-3rd-column, remove-column (preserving non-empty content), and unwrap
 * controls. Nested columns are structurally disallowed (`DOCUMENT_ONLY`).
 */
import { mergeAttributes, Node, type Editor } from '@tiptap/core';
import type { Node as ProseMirrorNode, ResolvedPos } from '@tiptap/pm/model';
import {
  Plugin,
  PluginKey,
  TextSelection,
  type EditorState,
  type Transaction,
} from '@tiptap/pm/state';
import type { EditorView } from '@tiptap/pm/view';

import { m } from '$lib/i18n/paraglide/messages.js';

import { takesDocumentBlocks } from './details.ts';
import type { SlashEntry } from './slash-menu.ts';
import { DOCUMENT_ONLY } from './table.ts';

export const COLUMN_LIST = 'columnList';
export const COLUMN_ITEM = 'columnItem';

declare module '@tiptap/core' {
  interface Commands<ReturnType> {
    columnList: {
      /** Wraps the current paragraph (or inserts after the active block) into 2 or 3 columns. */
      setColumns: (count: 2 | 3) => ReturnType;
      /** Appends a column to a row of fewer than three (the row of the caret, or `at`'s). */
      addColumn: (at?: ColumnTarget) => ReturnType;
      /**
       * Removes a column of a row of three or more (the caret's, or `at`'s), its blocks
       * kept in the column beside it.
       */
      removeColumn: (at?: ColumnTarget) => ReturnType;
      /** Unwraps a row (the caret's, or `at`'s) back into its blocks in reading order. */
      unwrapColumns: (at?: ColumnTarget) => ReturnType;
    };
  }
}

/** The most columns the editor makes; a row may hold more, left by edits made together. */
const MOST_MADE = 3;

/**
 * The row a command acts on, given by the row's own controls rather than read from the
 * caret, which may be in another row: its position, and a column of it (the last when
 * left out).
 */
export interface ColumnTarget {
  listPos: number;
  itemIndex?: number | undefined;
}

interface ColumnContext {
  listDepth: number;
  listPos: number;
  listNode: ProseMirrorNode;
  itemIndex: number;
}

function columnContext($pos: ResolvedPos): ColumnContext | undefined {
  for (let depth = $pos.depth; depth > 0; depth -= 1) {
    const node = $pos.node(depth);
    if (node.type.name === COLUMN_LIST) {
      const itemIndex = depth < $pos.depth ? $pos.index(depth) : node.childCount - 1;
      return {
        listDepth: depth,
        listPos: $pos.before(depth),
        listNode: node,
        itemIndex: Math.min(Math.max(itemIndex, 0), node.childCount - 1),
      };
    }
  }
  return undefined;
}

/** The row and column `at` names, or, without it, those of the caret. */
function contextOf(state: EditorState, at: ColumnTarget | undefined): ColumnContext | undefined {
  if (!at) return columnContext(state.selection.$from);
  const listNode = state.doc.nodeAt(at.listPos);
  if (listNode?.type.name !== COLUMN_LIST || listNode.childCount === 0) return undefined;
  const last = listNode.childCount - 1;
  return {
    listDepth: state.doc.resolve(at.listPos).depth + 1,
    listPos: at.listPos,
    listNode,
    itemIndex: Math.min(Math.max(at.itemIndex ?? last, 0), last),
  };
}

function isEmptyParagraphOnly(item: ProseMirrorNode): boolean {
  const only = item.childCount === 1 ? item.firstChild : null;
  return only?.type.name === 'paragraph' && only.content.size === 0;
}

function nonEmptyBlocksOf(item: ProseMirrorNode): ProseMirrorNode[] {
  if (isEmptyParagraphOnly(item)) return [];
  const blocks: ProseMirrorNode[] = [];
  item.forEach((child) => {
    blocks.push(child);
  });
  return blocks;
}

function findInsertTarget(
  state: EditorState,
): { from: number; to: number; seed: ProseMirrorNode | undefined } | undefined {
  const { $from, $to } = state.selection;
  if (columnContext($from) !== undefined) return undefined;
  for (let depth = $from.depth; depth >= 1; depth -= 1) {
    const parent = $from.node(depth - 1);
    if (!takesDocumentBlocks(parent)) continue;
    if ($from.depth !== depth || !$from.sameParent($to)) return undefined;
    const block = $from.node(depth);
    const before = $from.before(depth);
    const after = $from.after(depth);
    if (block.type.name === 'paragraph') {
      return { from: before, to: after, seed: block.content.size > 0 ? block : undefined };
    }
    return { from: after, to: after, seed: undefined };
  }
  return undefined;
}

function applySetColumns(count: 2 | 3, state: EditorState, tr: Transaction | undefined): boolean {
  const target = findInsertTarget(state);
  const { schema } = state;
  const listType = schema.nodes[COLUMN_LIST];
  const itemType = schema.nodes[COLUMN_ITEM];
  const paraType = schema.nodes.paragraph;
  if (!target || !listType || !itemType || !paraType) return false;
  if (!tr) return true;

  const firstPara = target.seed ?? paraType.create();
  const items: ProseMirrorNode[] = [itemType.create(null, [firstPara])];
  for (let idx = 1; idx < count; idx += 1) {
    items.push(itemType.create(null, [paraType.create()]));
  }
  const listNode = listType.create(null, items);
  tr.replaceWith(target.from, target.to, listNode);
  // Into the row, the first column and its paragraph, then past what it held.
  const caret = target.from + 3 + firstPara.content.size;
  tr.setSelection(TextSelection.near(tr.doc.resolve(caret))).scrollIntoView();
  return true;
}

function applyAddColumn(
  state: EditorState,
  tr: Transaction | undefined,
  at?: ColumnTarget,
): boolean {
  const ctx = contextOf(state, at);
  const { schema } = state;
  const itemType = schema.nodes[COLUMN_ITEM];
  const paraType = schema.nodes.paragraph;
  if (!ctx || ctx.listNode.childCount >= MOST_MADE || !itemType || !paraType) return false;
  if (!tr) return true;

  const insertAt = ctx.listPos + ctx.listNode.nodeSize - 1;
  const newItem = itemType.create(null, [paraType.create()]);
  tr.insert(insertAt, newItem);
  tr.setSelection(TextSelection.near(tr.doc.resolve(insertAt + 2))).scrollIntoView();
  return true;
}

function applyRemoveColumn(
  state: EditorState,
  tr: Transaction | undefined,
  at?: ColumnTarget,
): boolean {
  const ctx = contextOf(state, at);
  const { schema } = state;
  const listType = schema.nodes[COLUMN_LIST];
  const itemType = schema.nodes[COLUMN_ITEM];
  if (!ctx || ctx.listNode.childCount < MOST_MADE || !listType || !itemType) return false;
  if (!tr) return true;

  const removed = ctx.listNode.child(ctx.itemIndex);
  const carried = nonEmptyBlocksOf(removed);
  const mergeTarget = ctx.itemIndex > 0 ? ctx.itemIndex - 1 : 0;
  const nextItems: ProseMirrorNode[] = [];
  for (let idx = 0; idx < ctx.listNode.childCount; idx += 1) {
    if (idx === ctx.itemIndex) continue;
    nextItems.push(ctx.listNode.child(idx));
  }
  if (carried.length > 0) {
    const host = nextItems[mergeTarget];
    if (host) {
      const existing = nonEmptyBlocksOf(host);
      // The reading order stays: into the column on the left after its blocks, or,
      // for the first column, into the one on its right before them.
      const merged =
        ctx.itemIndex > 0 ? [...existing, ...carried] : [...carried, ...existing];
      nextItems[mergeTarget] = itemType.create(null, merged);
    }
  }
  const rebuilt = listType.create(null, nextItems);
  tr.replaceWith(ctx.listPos, ctx.listPos + ctx.listNode.nodeSize, rebuilt);
  tr.setSelection(TextSelection.near(tr.doc.resolve(ctx.listPos + 2))).scrollIntoView();
  return true;
}

function applyUnwrapColumns(
  state: EditorState,
  tr: Transaction | undefined,
  at?: ColumnTarget,
): boolean {
  const ctx = contextOf(state, at);
  const paraType = state.schema.nodes.paragraph;
  if (!ctx || !paraType) return false;
  if (!tr) return true;

  const extracted: ProseMirrorNode[] = [];
  ctx.listNode.forEach((item) => {
    extracted.push(...nonEmptyBlocksOf(item));
  });
  const replacement = extracted.length > 0 ? extracted : [paraType.create()];
  tr.replaceWith(ctx.listPos, ctx.listPos + ctx.listNode.nodeSize, replacement);
  tr.setSelection(TextSelection.near(tr.doc.resolve(ctx.listPos + 1))).scrollIntoView();
  return true;
}

const syncControlsMap = new WeakMap<HTMLElement, () => void>();

function syncAllColumnControls(view: EditorView): void {
  for (const el of view.dom.querySelectorAll<HTMLElement>('[data-column-list]')) {
    syncControlsMap.get(el)?.();
  }
}

const editableSyncPlugin = new Plugin({
  key: new PluginKey('columnControlsEditable'),
  view: (view) => {
    let editable = view.editable;
    syncAllColumnControls(view);
    return {
      update: (current) => {
        if (current.editable === editable) return;
        editable = current.editable;
        syncAllColumnControls(current);
      },
    };
  },
});

function makeControlButton(page: Document, label: string, testId: string): HTMLButtonElement {
  const btn = page.createElement('button');
  btn.type = 'button';
  btn.className = 'doc-column-btn';
  btn.dataset.testid = testId;
  btn.textContent = label;
  return btn;
}

export const ColumnItem = Node.create({
  name: COLUMN_ITEM,
  content: '(block | callout | boardView)+',
  isolating: true,
  defining: true,

  parseHTML() {
    return [{ tag: 'div[data-column-item]' }];
  },

  renderHTML({ HTMLAttributes }) {
    return [
      'div',
      mergeAttributes(HTMLAttributes, { class: 'doc-column-item', 'data-column-item': '' }),
      0,
    ];
  },
});

export const ColumnList = Node.create({
  name: COLUMN_LIST,
  group: DOCUMENT_ONLY,
  // One column or more (`schema.ts`): a row two people each added a column to at once
  // keeps all four, and is not deleted for having more than the editor makes.
  content: `${COLUMN_ITEM}+`,
  defining: true,

  parseHTML() {
    return [{ tag: 'div[data-column-list]' }];
  },

  renderHTML({ node, HTMLAttributes }) {
    return [
      'div',
      mergeAttributes(HTMLAttributes, {
        class: 'doc-column-list',
        'data-column-list': '',
        'data-columns': String(node.childCount),
      }),
      ['div', { class: 'doc-column-grid' }, 0],
    ];
  },

  addCommands() {
    return {
      setColumns:
        (count) =>
        ({ state, tr, dispatch }) =>
          applySetColumns(count, state, dispatch ? tr : undefined),
      addColumn:
        (at) =>
        ({ state, tr, dispatch }) =>
          applyAddColumn(state, dispatch ? tr : undefined, at),
      removeColumn:
        (at) =>
        ({ state, tr, dispatch }) =>
          applyRemoveColumn(state, dispatch ? tr : undefined, at),
      unwrapColumns:
        (at) =>
        ({ state, tr, dispatch }) =>
          applyUnwrapColumns(state, dispatch ? tr : undefined, at),
    };
  },

  addProseMirrorPlugins() {
    return [editableSyncPlugin];
  },

  addNodeView() {
    return ({ node: initialNode, editor, getPos }) => {
      let current = initialNode;
      const page = document;
      const dom = page.createElement('div');
      dom.className = 'doc-column-list';
      dom.setAttribute('data-column-list', '');
      dom.setAttribute('data-columns', String(current.childCount));

      const controls = page.createElement('div');
      controls.className = 'doc-column-controls';
      controls.contentEditable = 'false';
      controls.setAttribute('role', 'group');
      controls.setAttribute('aria-label', m.editor_columns_toolbar());

      const addBtn = makeControlButton(page, m.editor_columns_add(), 'column-add');
      const removeBtn = makeControlButton(page, m.editor_columns_remove(), 'column-remove');
      const unwrapBtn = makeControlButton(page, m.editor_columns_unwrap(), 'column-unwrap');
      controls.append(addBtn, removeBtn, unwrapBtn);

      addBtn.addEventListener('mousedown', (e) => {
        e.preventDefault();
      });
      removeBtn.addEventListener('mousedown', (e) => {
        e.preventDefault();
      });
      unwrapBtn.addEventListener('mousedown', (e) => {
        e.preventDefault();
      });

      // The buttons act on this row, whichever row the caret is in: on the caret's
      // column when it is in this row, else on the last.
      const here = (): ColumnTarget | undefined => {
        const listPos = getPos();
        if (listPos === undefined || !editor.isEditable) return undefined;
        const ctx = columnContext(editor.state.selection.$from);
        return { listPos, itemIndex: ctx?.listPos === listPos ? ctx.itemIndex : undefined };
      };
      addBtn.addEventListener('click', () => {
        const at = here();
        if (at) editor.chain().focus().addColumn(at).run();
      });
      removeBtn.addEventListener('click', () => {
        const at = here();
        if (at) editor.chain().focus().removeColumn(at).run();
      });
      unwrapBtn.addEventListener('click', () => {
        const at = here();
        if (at) editor.chain().focus().unwrapColumns(at).run();
      });

      const contentDOM = page.createElement('div');
      contentDOM.className = 'doc-column-grid';
      dom.append(controls, contentDOM);

      const sync = (): void => {
        dom.setAttribute('data-columns', String(current.childCount));
        controls.hidden = !editor.isEditable;
        addBtn.hidden = current.childCount >= MOST_MADE;
        removeBtn.hidden = current.childCount < MOST_MADE;
      };
      syncControlsMap.set(dom, sync);
      sync();

      return {
        dom,
        contentDOM,
        update(updated) {
          if (updated.type.name !== COLUMN_LIST) return false;
          current = updated;
          sync();
          return true;
        },
        // The controls are the view's own: what changes there is no edit of the row.
        ignoreMutation: (mutation) =>
          mutation.type !== 'selection' && !contentDOM.contains(mutation.target),
        destroy() {
          syncControlsMap.delete(dom);
        },
      };
    };
  },
});

/** Slash menu entries for `/2단`, `/3단`, and in-column layout actions. */
export function columnEntries(editor: Editor): SlashEntry[] {
  const entries: SlashEntry[] = [];
  if (editor.can().setColumns(2)) {
    entries.push(
      {
        value: '2-columns',
        label: m.editor_slash_columns_2(),
        words: ['2-columns', '2columns', 'columns', 'two', 'layout', '2단', '다단', '두단', '열'],
        run: (chosen) => chosen.chain().focus().setColumns(2).run(),
      },
      {
        value: '3-columns',
        label: m.editor_slash_columns_3(),
        words: ['3-columns', '3columns', 'columns', 'three', 'layout', '3단', '다단', '세단', '열'],
        run: (chosen) => chosen.chain().focus().setColumns(3).run(),
      },
    );
  }
  if (editor.can().addColumn()) {
    entries.push({
      value: 'column-add',
      label: m.editor_columns_add(),
      words: ['column', 'add column', '3-columns', '3단 추가', '열 추가', '다단'],
      run: (chosen) => chosen.chain().focus().addColumn().run(),
    });
  }
  if (editor.can().removeColumn()) {
    entries.push({
      value: 'column-remove',
      label: m.editor_columns_remove(),
      words: ['column', 'remove column', 'delete column', '열 삭제', '단 삭제'],
      run: (chosen) => chosen.chain().focus().removeColumn().run(),
    });
  }
  if (editor.can().unwrapColumns()) {
    entries.push({
      value: 'column-unwrap',
      label: m.editor_columns_unwrap(),
      words: ['unwrap', 'single column', 'flatten', '단 해제', '1단', '다단 해제'],
      run: (chosen) => chosen.chain().focus().unwrapColumns().run(),
    });
  }
  return entries;
}
