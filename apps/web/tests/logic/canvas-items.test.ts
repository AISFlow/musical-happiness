/**
 * What lies on a canvas beside its cards (lib/logic/canvas-items.ts): what of
 * a stored item or drawn edge is kept, how changes go over what the view holds
 * and back, and the order of the slides. The bounds are those of the server
 * (crates/model/src/view_canvas/tests.rs).
 */
import { describe, expect, it } from 'vitest';

import {
  boxAsStored,
  changedItems,
  changesBack,
  cutText,
  edgeOf,
  edgesBetween,
  itemOf,
  newEdgeName,
  newItemName,
  nextOrder,
  slidesOf,
  storedEdges,
  storedItems,
  type FrameItem,
  type Items,
  type StickyItem,
} from '$lib/logic/canvas-items.ts';

const BOX = { x: 10, y: -20, width: 200, height: 120 };
const NOTE: StickyItem = { kind: 'sticky', ...BOX, text: 'Idea', color: 'amber' };
const frame = (order: number, x = 0, y = 0): FrameItem => ({
  kind: 'frame',
  ...BOX,
  x,
  y,
  title: '',
  order,
});
const reference = (targetKind: string, targetId: string) => ({
  kind: 'reference',
  targetKind,
  targetId,
  ...BOX,
});

describe('what is an item, and what is an edge', () => {
  it.each([
    ['a note', NOTE, true],
    ['the farthest place', { ...NOTE, x: 1_000_000 }, true],
    ['a place past it', { ...NOTE, x: 1_000_001 }, false],
    ['no number', { ...NOTE, y: Number.NaN }, false],
    ['a side too short', { ...NOTE, width: 39.9 }, false],
    ['a side too long', { ...NOTE, height: 20_001 }, false],
    ['the longest text, in characters', { ...NOTE, text: '😀'.repeat(4000) }, true],
    ['a longer text', { ...NOTE, text: 'a'.repeat(4001) }, false],
    ['a NUL in it', { ...NOTE, text: 'a\0b' }, false],
    ['a kind nobody knows', { ...NOTE, kind: 'video' }, false],
    ['a page', reference('wiki', '01930000-0000-7000-8000-000000000001'), true],
    ['a paper', reference('paper', 'kim2026attention'), true],
    ['a path for a paper', reference('paper', '../kim'), false],
    ['a diary', reference('diary', '01930000-0000-7000-8000-000000000001'), false],
    ['a list', [NOTE], false],
  ])('%s', (_name, value, holds) => {
    expect(itemOf(value) !== undefined).toBe(holds);
  });

  it('keeps the members it knows of an edge between two elements, and no other edge', () => {
    const edge = { from: 'a', to: 'b', label: 'so', fromEnd: 'arrow', dashed: true };
    expect(edgeOf({ ...edge, toEnd: 'dot', color: '#f00', more: 1 })).toEqual(edge);
    expect(edgeOf({ from: 'a', to: 'a' })).toBeUndefined();
    expect(edgeOf({ from: 'a', to: 'b/c' })).toBeUndefined();
    const edges = { one: { from: 'a', to: 'b' }, gone: { from: 'a', to: 'c' } };
    expect(edgesBetween(edges, new Set(['a', 'b'])).map(([id]) => id)).toEqual(['one']);
  });

  it('keeps no title of what a reference names', () => {
    const paper = reference('paper', 'kim2026');
    expect(itemOf({ ...paper, title: 'Payroll' })).toEqual(paper);
  });

  it('leaves out an item of a name the server refuses, and one with a color nobody knows its color', () => {
    const card = '01930000-0000-7000-8000-000000000001';
    const stored = { ok: { ...NOTE, color: '#ff0000' }, 'a.b': NOTE, e_1: NOTE, [card]: NOTE };
    const { color: _, ...plain } = NOTE;
    expect(storedItems(stored)).toEqual({ ok: plain });
    const edge = { from: card, to: 'ok' };
    expect(storedEdges({ e_1: edge, ok: edge, [card]: edge })).toEqual({ e_1: edge });
    expect(Object.keys(storedItems({ [newItemName()]: NOTE }))).toHaveLength(1);
    expect(Object.keys(storedEdges({ [newEdgeName()]: edge }))).toHaveLength(1);
  });
});

describe('changes', () => {
  it('go over what another person changed meanwhile, and make nothing of what is gone', () => {
    const theirs = { a: { ...NOTE, text: 'Theirs' }, b: NOTE };
    const changes = { a: { x: 50 }, b: null, gone: { x: 1 }, made: frame(0) };
    const after = changedItems(theirs, changes);
    expect(after).toEqual({ a: { ...NOTE, text: 'Theirs', x: 50 }, made: frame(0) });
  });

  it('are taken back member by member', () => {
    const { color: _, ...plain } = NOTE;
    const held: Items = { a: plain, b: NOTE };
    const changes = { a: { color: 'blue' as const }, b: null, made: NOTE };
    const back = changesBack(held, changes, changedItems(held, changes));
    const meanwhile = changedItems(changedItems(held, changes), { a: { x: 99 } });
    expect(changedItems(meanwhile, back)).toEqual({ a: { ...plain, x: 99 }, b: NOTE });
    // One that was gone was not changed: it is not taken away should it have come back.
    expect(changesBack({}, { gone: { x: 1 } }, {})).toEqual({});
  });
});

it('shows frames by their place, then from the top left, and gives a new one the last', () => {
  const items = { c: frame(3), a: frame(1, 0, 9), b: frame(1, 5, 0), first: frame(1), n: NOTE };
  expect(slidesOf(items).map(([id]) => id)).toEqual(['first', 'b', 'a', 'c']);
  expect([nextOrder(items), nextOrder({})]).toEqual([4, 0]);
});

it('stores whole numbers within bounds, and texts the server takes', () => {
  const far = boxAsStored({ x: -5e9, y: 1.6, width: 3, height: 1e9 });
  expect(far).toEqual({ x: -1_000_000, y: 2, width: 40, height: 20_000 });
  expect(cutText('a\0😀😀b', 3)).toBe('a😀😀');
});
