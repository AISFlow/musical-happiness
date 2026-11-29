/**
 * Reading and updating the `alt` description of a selected image block in the
 * body editor (`FileImage`, `extensions.ts`).
 *
 * Updates dispatch a standard ProseMirror `setNodeMarkup` transaction while
 * keeping `NodeSelection` on the image, so both standalone `onChange` callers
 * and collaborative Yjs rooms (`CheckedCollaboration`) receive the new `alt`
 * attribute and empty descriptions normalize to `null` (`toStoredDoc`).
 */
import type { Editor } from '@tiptap/core';
import { NodeSelection } from '@tiptap/pm/state';

/** Maximum UTF-16 length of `image.attrs.alt` allowed by `schema.ts`. */
export const MAX_IMAGE_ALT = 1000;

/** Position and current `alt` text of the selected image node, if an image is selected. */
export function selectedImageOf(editor: Editor): { pos: number; alt: string } | undefined {
  const { selection } = editor.state;
  if (!(selection instanceof NodeSelection) || selection.node.type.name !== 'image') {
    return undefined;
  }
  const raw: unknown = selection.node.attrs.alt;
  return { pos: selection.from, alt: typeof raw === 'string' ? raw : '' };
}

/**
 * Sets or clears `alt` on the currently selected image node, preserving its
 * `NodeSelection`. Whitespace-only input clears `alt` (`null`).
 */
export function setImageAlt(editor: Editor, value: string): boolean {
  if (!editor.isEditable) return false;
  const selected = selectedImageOf(editor);
  if (!selected) return false;
  const node = editor.state.doc.nodeAt(selected.pos);
  if (node?.type.name !== 'image') return false;
  const cleaned = value.replaceAll('\u0000', '').trim().slice(0, MAX_IMAGE_ALT);
  const nextAlt = cleaned === '' ? null : cleaned;
  const currentAlt = typeof node.attrs.alt === 'string' ? node.attrs.alt : null;
  if (nextAlt === currentAlt) return true;
  const tr = editor.state.tr.setNodeMarkup(selected.pos, undefined, {
    ...node.attrs,
    alt: nextAlt,
  });
  editor.view.dispatch(tr.setSelection(NodeSelection.create(tr.doc, selected.pos)));
  return true;
}
