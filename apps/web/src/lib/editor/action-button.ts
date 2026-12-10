/**
 * A 1-click declarative `/button` (`/버튼`) action block embedded in a document body (`schema.ts`).
 *
 * The document holds only its `label`, optional allowlisted `icon`, and validated
 * `actionsJson` (1..=5 ordered steps). Interactive execution and configuration UI
 * are mounted by `ActionButtonHost.mount`; read-only bodies draw a light frame via
 * `action-button-read.ts`.
 */
import { mergeAttributes, Node, type Editor } from '@tiptap/core';
import { Fragment, type Node as ProseMirrorNode, type Slice } from '@tiptap/pm/model';
import { NodeSelection, Plugin, type EditorState, type Transaction } from '@tiptap/pm/state';

import {
  actionButtonConfigOf,
  ACTION_BUTTON_ACTIONS_ATTRIBUTE,
  ACTION_BUTTON_ATTRIBUTE,
  ACTION_BUTTON_ICON_ATTRIBUTE,
  ACTION_BUTTON_LABEL_ATTRIBUTE,
  drawActionButton,
  type ActionButtonHost,
} from './action-button-read.ts';
import type { ActionButtonIcon, ActionButtonPlacement } from './action-button-schema.ts';
import { boardViewPlace } from './board-view-place.ts';
import { validateDoc, type DocNode } from './schema.ts';
import { MAX_ACTION_BUTTONS } from './schema-rules.ts';
import { fromShared } from './shared-place.ts';
import { DOCUMENT_ONLY } from './table.ts';

import './action-button.css';

export const ACTION_BUTTON = 'actionButton';

export interface ActionButtonAttrs {
  readonly label: string;
  readonly icon?: ActionButtonIcon | undefined;
  readonly actionsJson: string;
}

/** Counts how many action buttons `doc` holds. */
export function actionButtonCount(doc: ProseMirrorNode): number {
  let count = 0;
  doc.descendants((node) => {
    if (node.type.name === ACTION_BUTTON) count += 1;
    return !node.isTextblock;
  });
  return count;
}

function bringsActionButton(tr: Transaction): boolean {
  return tr.steps.some((step) => {
    const { slice } = step as { slice?: Slice };
    let found = false;
    slice?.content.descendants((node) => {
      if (node.type.name === ACTION_BUTTON) found = true;
      return !found && !node.isTextblock;
    });
    return found;
  });
}

const withinActionButtons = (): Plugin =>
  new Plugin({
    filterTransaction(tr: Transaction, state: EditorState) {
      if (!tr.docChanged || fromShared(tr) || !bringsActionButton(tr)) return true;
      const count = actionButtonCount(tr.doc);
      return count <= MAX_ACTION_BUTTONS || count <= actionButtonCount(state.doc);
    },
  });

export interface ActionButtonOptions extends Partial<ActionButtonHost> {
  /** Whether action buttons may be inserted or pasted in this editor (false in comments and diaries). */
  allowed?: boolean;
}

declare module '@tiptap/core' {
  interface Commands<ReturnType> {
    actionButton: {
      /** Inserts a declarative action button at the current block position. */
      setActionButton: (attrs: ActionButtonAttrs) => ReturnType;
    };
  }
}

function putActionButton(tr: Transaction, attrs: ActionButtonAttrs, dispatch: boolean): boolean {
  const type = tr.doc.type.schema.nodes[ACTION_BUTTON];
  const place = boardViewPlace(tr.selection);
  const valid = actionButtonConfigOf(attrs.label, attrs.icon, attrs.actionsJson);
  if (!type || !place || !valid || actionButtonCount(tr.doc) >= MAX_ACTION_BUTTONS) return false;
  if (dispatch) {
    const node = type.create({
      label: valid.label,
      icon: valid.icon ?? null,
      actionsJson: attrs.actionsJson,
    });
    tr.replaceWith(place.from, place.to, node);
    tr.setSelection(NodeSelection.create(tr.doc, place.from)).scrollIntoView();
  }
  return true;
}

function insertAdjacentBlocks(
  editor: Editor,
  getPos: () => number | undefined,
  placement: ActionButtonPlacement,
  nodes: readonly DocNode[],
): boolean {
  const pos = getPos();
  if (pos === undefined || !editor.isEditable) return false;
  const current = editor.state.doc.nodeAt(pos);
  if (current?.type.name !== ACTION_BUTTON) return false;
  const pmNodes: ProseMirrorNode[] = [];
  for (const raw of nodes) {
    if (validateDoc({ type: 'doc', content: [raw] }).length > 0) continue;
    pmNodes.push(editor.schema.nodeFromJSON(raw));
  }
  if (pmNodes.length === 0) return false;
  const targetPos = placement === 'above' ? pos : pos + current.nodeSize;
  const tr = editor.state.tr.insert(targetPos, Fragment.fromArray(pmNodes));
  editor.view.dispatch(tr.scrollIntoView());
  return true;
}

function updateActionButtonNode(
  editor: Editor,
  getPos: () => number | undefined,
  next: ActionButtonAttrs,
): void {
  const pos = getPos();
  if (pos === undefined || !editor.isEditable) return;
  const current = editor.state.doc.nodeAt(pos);
  if (current?.type.name !== ACTION_BUTTON) return;
  if (!actionButtonConfigOf(next.label, next.icon, next.actionsJson)) return;
  const tr = editor.state.tr.setNodeMarkup(pos, undefined, {
    label: next.label,
    icon: next.icon ?? null,
    actionsJson: next.actionsJson,
  });
  editor.view.dispatch(tr);
}

function removeActionButtonNode(editor: Editor, getPos: () => number | undefined): void {
  const pos = getPos();
  if (pos === undefined || !editor.isEditable) return;
  const current = editor.state.doc.nodeAt(pos);
  if (current?.type.name !== ACTION_BUTTON) return;
  editor.view.dispatch(editor.state.tr.delete(pos, pos + current.nodeSize));
}

export const ActionButton = Node.create<ActionButtonOptions>({
  name: ACTION_BUTTON,
  group: DOCUMENT_ONLY,
  atom: true,
  draggable: true,
  selectable: true,

  addOptions() {
    return { allowed: true };
  },

  addAttributes() {
    return {
      label: {
        default: null,
        parseHTML: (element: HTMLElement) => element.getAttribute(ACTION_BUTTON_LABEL_ATTRIBUTE),
        renderHTML: (attrs: { label?: string | null }) => ({
          [ACTION_BUTTON_LABEL_ATTRIBUTE]: attrs.label,
        }),
      },
      icon: {
        default: null,
        parseHTML: (element: HTMLElement) => element.getAttribute(ACTION_BUTTON_ICON_ATTRIBUTE),
        renderHTML: (attrs: { icon?: string | null }) =>
          attrs.icon ? { [ACTION_BUTTON_ICON_ATTRIBUTE]: attrs.icon } : {},
      },
      actionsJson: {
        default: null,
        parseHTML: (element: HTMLElement) => element.getAttribute(ACTION_BUTTON_ACTIONS_ATTRIBUTE),
        renderHTML: (attrs: { actionsJson?: string | null }) => ({
          [ACTION_BUTTON_ACTIONS_ATTRIBUTE]: attrs.actionsJson,
        }),
      },
    };
  },

  parseHTML() {
    if (this.options.allowed === false) return [];
    return [
      {
        tag: `div[${ACTION_BUTTON_ATTRIBUTE}][${ACTION_BUTTON_LABEL_ATTRIBUTE}][${ACTION_BUTTON_ACTIONS_ATTRIBUTE}]`,
        getAttrs: (element: HTMLElement) =>
          actionButtonConfigOf(
            element.getAttribute(ACTION_BUTTON_LABEL_ATTRIBUTE),
            element.getAttribute(ACTION_BUTTON_ICON_ATTRIBUTE),
            element.getAttribute(ACTION_BUTTON_ACTIONS_ATTRIBUTE),
          )
            ? null
            : false,
      },
    ];
  },

  renderHTML({ HTMLAttributes }) {
    return [
      'div',
      mergeAttributes(HTMLAttributes, {
        [ACTION_BUTTON_ATTRIBUTE]: '',
        class: 'doc-action-button',
      }),
    ];
  },

  renderText({ node }) {
    return typeof node.attrs.label === 'string' ? node.attrs.label : '';
  },

  addNodeView() {
    const { mount } = this.options;
    return ({ node, HTMLAttributes, editor, getPos }) => {
      const dom = document.createElement('div');
      const attributes = mergeAttributes(HTMLAttributes, {
        [ACTION_BUTTON_ATTRIBUTE]: '',
        class: 'doc-action-button',
      });
      for (const [name, value] of Object.entries(attributes)) {
        if (value !== null && value !== undefined) dom.setAttribute(name, String(value));
      }
      dom.contentEditable = 'false';
      const place = document.createElement('div');
      place.className = 'doc-action-button-place';
      dom.append(place);
      const stop = drawActionButton(
        place,
        node.attrs.label,
        node.attrs.icon,
        node.attrs.actionsJson,
        mount,
        {
          get editable() {
            return editor.isEditable;
          },
          insertBlocks: (placement, nodes) =>
            insertAdjacentBlocks(editor, getPos, placement, nodes),
          updateConfig: (next) => {
            updateActionButtonNode(editor, getPos, next);
          },
          removeNode: () => {
            removeActionButtonNode(editor, getPos);
          },
        },
      );
      return {
        dom,
        stopEvent: (event) => event.target instanceof Element && place.contains(event.target),
        ignoreMutation: () => true,
        update: (updated) =>
          updated.type === node.type &&
          updated.attrs.label === node.attrs.label &&
          updated.attrs.icon === node.attrs.icon &&
          updated.attrs.actionsJson === node.attrs.actionsJson,
        destroy: stop,
      };
    };
  },

  addProseMirrorPlugins() {
    return [withinActionButtons()];
  },

  addCommands() {
    return {
      setActionButton:
        (attrs) =>
        ({ tr, dispatch }) =>
          putActionButton(tr, attrs, dispatch !== undefined),
    };
  },
});
