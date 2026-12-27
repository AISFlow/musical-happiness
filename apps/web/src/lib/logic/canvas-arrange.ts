/**
 * Elements of a canvas put in order: lined up by a side or a middle, spread
 * with even room between them, and what a frame holds. Each gives the new
 * places of the elements that move, and nothing for the ones that stay.
 */
import type { Point } from './viewport.ts';
import type { Box } from './canvas-items.ts';

export type Alignment = 'left' | 'center' | 'right' | 'top' | 'middle' | 'bottom';
export type Axis = 'x' | 'y';
export type Boxes = ReadonlyMap<string, Box>;
export type Places = Record<string, Point>;

/** The rectangle around all of `boxes`; none around nothing. */
export function around(boxes: Iterable<Box>): Box | undefined {
  let [left, top, right, bottom] = [Infinity, Infinity, -Infinity, -Infinity];
  for (const { x, y, width, height } of boxes) {
    left = Math.min(left, x);
    top = Math.min(top, y);
    right = Math.max(right, x + width);
    bottom = Math.max(bottom, y + height);
  }
  return left === Infinity
    ? undefined
    : { x: left, y: top, width: right - left, height: bottom - top };
}

/** The places of `placed` that are others than those of `boxes`. */
function moved(boxes: Boxes, placed: Iterable<readonly [string, Point]>): Places {
  const places: Places = {};
  for (const [id, { x, y }] of placed) {
    const was = boxes.get(id);
    if (was && (was.x !== x || was.y !== y)) places[id] = { x, y };
  }
  return places;
}

/** `boxes` lined up along one side, or the middle, of the rectangle around them all. */
export function aligned(boxes: Boxes, by: Alignment): Places {
  const all = around(boxes.values());
  if (!all) return {};
  const place = ({ x, y, width, height }: Box): Point => {
    switch (by) {
      case 'left':
        return { x: all.x, y };
      case 'center':
        return { x: Math.round(all.x + (all.width - width) / 2), y };
      case 'right':
        return { x: all.x + all.width - width, y };
      case 'top':
        return { x, y: all.y };
      case 'middle':
        return { x, y: Math.round(all.y + (all.height - height) / 2) };
      case 'bottom':
        return { x, y: all.y + all.height - height };
    }
  };
  return moved(
    boxes,
    [...boxes].map(([id, box]) => [id, place(box)]),
  );
}

/** `boxes` spread along `axis`, the first and the last where they are, with even room between. */
export function distributed(boxes: Boxes, axis: Axis): Places {
  const side = axis === 'x' ? 'width' : 'height';
  const row = [...boxes].sort(
    ([, one], [, other]) => one[axis] + one[side] / 2 - (other[axis] + other[side] / 2),
  );
  const first = row[0]?.[1];
  const last = row.at(-1)?.[1];
  if (!first || !last || row.length < 3) return {};
  const taken = row.reduce((sum, [, box]) => sum + box[side], 0);
  const gap = (last[axis] + last[side] - first[axis] - taken) / (row.length - 1);
  let at = first[axis];
  return moved(
    boxes,
    row.map(([id, box], index) => {
      const start = index === row.length - 1 ? last[axis] : Math.round(at);
      at += box[side] + gap;
      return [id, { x: box.x, y: box.y, [axis]: start }];
    }),
  );
}

/** What lies wholly within `frame`, which a frame moved takes along. */
export function heldBy(frame: Box, boxes: Boxes): string[] {
  return [...boxes].flatMap(([id, box]) =>
    box !== frame &&
    box.x >= frame.x &&
    box.y >= frame.y &&
    box.x + box.width <= frame.x + frame.width &&
    box.y + box.height <= frame.y + frame.height
      ? [id]
      : [],
  );
}

/** Those of `boxes` that `isOne` names. */
export function boxesOnly(boxes: Boxes, isOne: (id: string) => boolean): Boxes {
  return new Map([...boxes].filter(([id]) => isOne(id)));
}

/** `box`, or where another begins in its very corner, `step` further each time until none does. */
export function freeBox(box: Box, boxes: Boxes, step: number): Box {
  const isTaken = [...boxes.values()].some(({ x, y }) => x === box.x && y === box.y);
  return isTaken ? freeBox({ ...box, x: box.x + step, y: box.y + step }, boxes, step) : box;
}
