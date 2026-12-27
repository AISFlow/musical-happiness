/**
 * Elements of a canvas put in order (lib/logic/canvas-arrange.ts, and
 * auto-layout.ts by dagre): lined up, spread, carried by a frame, laid out
 * along their arrows, and shown whole on a screen.
 */
import { describe, expect, it } from 'vitest';

import { autoLayout } from '$lib/features/canvas/auto-layout.ts';
import { filledBy } from '$lib/features/canvas/canvas.ts';
import {
  aligned,
  around,
  distributed,
  freeBox,
  heldBy,
  type Alignment,
} from '$lib/logic/canvas-arrange.ts';
import { ITEM_SIDE, type Box } from '$lib/logic/canvas-items.ts';

const box = (x: number, y: number, width = 100, height = 50): Box => ({ x, y, width, height });
const BOXES = new Map([
  ['a', box(0, 0)],
  ['b', box(130, 200, 40, 40)],
  ['c', box(300, 90, 60, 110)],
]);

it.each<[Alignment, object]>([
  ['left', { b: { x: 0, y: 200 }, c: { x: 0, y: 90 } }],
  ['center', { a: { x: 130, y: 0 }, b: { x: 160, y: 200 }, c: { x: 150, y: 90 } }],
  ['right', { a: { x: 260, y: 0 }, b: { x: 320, y: 200 } }],
  ['top', { b: { x: 130, y: 0 }, c: { x: 300, y: 0 } }],
  ['middle', { a: { x: 0, y: 95 }, b: { x: 130, y: 100 }, c: { x: 300, y: 65 } }],
  ['bottom', { a: { x: 0, y: 190 }, c: { x: 300, y: 130 } }],
])('lines up by the %s, telling only of what moves', (by, places) => {
  expect(aligned(BOXES, by)).toEqual(places);
});

it('spreads with even room between, the first and the last where they are', () => {
  expect(distributed(BOXES, 'x')).toEqual({ b: { x: 180, y: 200 } });
  expect(distributed(BOXES, 'y')).toEqual({ c: { x: 300, y: 70 } });
  expect(distributed(new Map([...BOXES].slice(0, 2)), 'x')).toEqual({});
});

it('holds in a frame what lies wholly within it, and puts nothing in the corner of another', () => {
  const frame = box(-10, -10, 200, 250);
  expect(heldBy(frame, new Map([...BOXES, ['frame', frame]]))).toEqual(['a', 'b']);
  expect(freeBox(box(0, 0), new Map([...BOXES, ['d', box(24, 24)]]), 24)).toEqual(box(48, 48));
});

describe('the layout along the arrows', () => {
  const boxes = new Map([
    ['frame', box(-50, -50, 400, 300)],
    ['in', box(0, 0)],
    ['next', box(10, 10)],
    ['out', box(900, 40)],
  ]);
  const links = [
    ['in', 'next'],
    ['next', 'out'],
    ['frame', 'out'],
    ['in', 'nowhere'],
  ] as const;
  it.each([
    ['LR', 'x', 'width'],
    ['TB', 'y', 'height'],
  ] as const)('ranks them %s, what a frame holds still in it', (direction, axis, side) => {
    const laid = autoLayout(boxes, (id) => id === 'frame', links, direction);
    const at = (id: string) => laid.get(id) ?? box(Number.NaN, 0);
    expect(at('next')[axis]).toBeGreaterThan(at('in')[axis] + at('in')[side]);
    expect(at('out')[axis]).toBeGreaterThan(at('next')[axis] + at('next')[side]);
    expect(heldBy(at('frame'), laid).sort()).toEqual(['in', 'next']);
    expect(at('in')).toMatchObject({ width: 100, height: 50 });
    const [was, is] = [around(boxes.values()), around(laid.values())];
    expect([is?.x, is?.y].map((n) => Math.round(n ?? NaN))).toEqual([was?.x, was?.y]);
  });
});

it.each([
  [1440, 900, 640, 400],
  [390, 844, 640, 400],
  [390, 320, ITEM_SIDE.max, ITEM_SIDE.max],
])(
  'fills a screen of %i by %i with a frame of %i by %i, above the bar',
  (width, height, ...size) => {
    const frame = box(500, -300, ...size);
    const { x, y, zoom } = filledBy(frame, width, height, 24, 48);
    const [left, top] = [frame.x * zoom + x, frame.y * zoom + y];
    expect(left).toBeGreaterThanOrEqual(23.9);
    expect(top).toBeGreaterThanOrEqual(23.9);
    expect(left + frame.width * zoom).toBeLessThanOrEqual(width - 23.9);
    expect(top + frame.height * zoom).toBeLessThanOrEqual(height - 48 - 23.9);
  },
);
