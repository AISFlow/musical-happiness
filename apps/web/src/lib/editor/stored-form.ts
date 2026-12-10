/**
 * The form of a body that is stored and travels: what the editor's document
 * becomes before it is validated (schema.ts) and sent.
 */
import type { DocNode } from './schema.ts';

const CELLS = new Set(['tableCell', 'tableHeader']);

/**
 * A document in the form that is stored: attributes without a value are left
 * out, and so is an attribute list that became empty. The editor gives every
 * attribute it knows a slot, `null` when unset; the stored form has no nulls.
 * The start of an ordered list at 1 is left out too, and so is a cell's span
 * of 1: a list without a start starts at 1, a cell without a span spans one,
 * and the server stores a body that way (its projection of a document edited
 * together leaves them out), so a body has one form.
 * Marks stay on text alone: the editor lets a line break or a mention inside
 * bold text carry the mark too (`<strong>a<br>b</strong>`), which means
 * nothing for a node without text and is not on the list.
 */
export function toStoredDoc(node: DocNode): DocNode {
  const stored: DocNode = { type: node.type };
  const attrs = Object.entries(node.attrs ?? {}).filter(
    ([name, value]) =>
      value !== null &&
      value !== undefined &&
      !(node.type === 'orderedList' && name === 'start' && value === 1) &&
      !(CELLS.has(node.type) && (name === 'colspan' || name === 'rowspan') && value === 1),
  );
  if (attrs.length > 0) stored.attrs = Object.fromEntries(attrs);
  if (node.content) stored.content = node.content.map(toStoredDoc);
  if (node.marks && node.type === 'text') {
    stored.marks = node.marks.map((mark) => {
      const markAttrs = Object.entries(mark.attrs ?? {}).filter(
        ([, value]) => value !== null && value !== undefined,
      );
      return markAttrs.length > 0
        ? { type: mark.type, attrs: Object.fromEntries(markAttrs) }
        : { type: mark.type };
    });
  }
  if (node.text !== undefined) stored.text = node.text;
  return stored;
}

/** The size of a document as it travels: the bytes of its JSON in UTF-8. */
export function storedSize(doc: DocNode): number {
  return new TextEncoder().encode(JSON.stringify(doc)).length;
}
