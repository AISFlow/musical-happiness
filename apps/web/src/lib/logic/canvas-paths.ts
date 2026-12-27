/**
 * The lines of a canvas: the curve from one element to another, between the
 * sides that face, and the outlines of its shapes. The screen and a picture
 * saved of it draw the same ones.
 */
import type { Box, DrawnEdge, ShapeKind } from './canvas-items.ts';
import type { Point } from './viewport.ts';

/** A line from one element to another, and the middle of it, where its label is. */
export interface Curve {
  readonly path: string;
  readonly middle: Point;
}

/** The curve between the points `s` and `t`, bent by the handles `a` and `b`. */
function bezier(s: Point, a: Point, b: Point, t: Point): Curve {
  const mid = (axis: 'x' | 'y') => (s[axis] + 3 * a[axis] + 3 * b[axis] + t[axis]) / 8;
  return {
    path: `M${s.x} ${s.y} C${a.x} ${a.y} ${b.x} ${b.y} ${t.x} ${t.y}`,
    middle: { x: mid('x'), y: mid('y') },
  };
}

/** The curve from `from` to `to`, sideways where one is beside the other, else down or up. */
export function curveBetween(from: Box, to: Box): Curve {
  const rightward = to.x >= from.x + from.width / 2;
  const leftward = to.x + to.width / 2 <= from.x;
  if (rightward || leftward) {
    const s = { x: rightward ? from.x + from.width : from.x, y: from.y + from.height / 2 };
    const t = { x: rightward ? to.x : to.x + to.width, y: to.y + to.height / 2 };
    const bend = Math.max(40, Math.abs(t.x - s.x) / 2) * (rightward ? 1 : -1);
    return bezier(s, { x: s.x + bend, y: s.y }, { x: t.x - bend, y: t.y }, t);
  }
  const downward = to.y >= from.y;
  const s = { x: from.x + from.width / 2, y: downward ? from.y + from.height : from.y };
  const t = { x: to.x + to.width / 2, y: downward ? to.y : to.y + to.height };
  const bend = Math.max(30, Math.abs(t.y - s.y) / 2) * (downward ? 1 : -1);
  return bezier(s, { x: s.x, y: s.y + bend }, { x: t.x, y: t.y - bend }, t);
}

/** Which ends of a drawn edge show an arrow: its end, where it says nothing. */
export function arrowsOf(edge: Pick<DrawnEdge, 'fromEnd' | 'toEnd'>): {
  start: boolean;
  end: boolean;
} {
  return { start: edge.fromEnd === 'arrow', end: edge.toEnd !== 'none' };
}

/** How much of a callout's height its tail takes. */
const TAIL = 0.18;

/** The outline of a shape `width` by `height`, from the origin. */
export function shapePath(shape: ShapeKind, width: number, height: number): string {
  const [w, h] = [width, height];
  switch (shape) {
    case 'ellipse':
      return `M0 ${h / 2} A${w / 2} ${h / 2} 0 1 1 ${w} ${h / 2} A${w / 2} ${h / 2} 0 1 1 0 ${h / 2} Z`;
    case 'diamond':
      return `M${w / 2} 0 L${w} ${h / 2} L${w / 2} ${h} L0 ${h / 2} Z`;
    case 'callout': {
      const r = Math.min(12, w / 4, h / 4);
      const body = h * (1 - TAIL);
      const corner = (x: number, y: number) => `A${r} ${r} 0 0 1 ${x} ${y}`;
      return [
        `M${r} 0 L${w - r} 0 ${corner(w, r)} L${w} ${body - r} ${corner(w - r, body)}`,
        `L${w * 0.42} ${body} L${w * 0.22} ${h} L${w * 0.24} ${body}`,
        `L${r} ${body} ${corner(0, body - r)} L0 ${r} ${corner(r, 0)} Z`,
      ].join(' ');
    }
    case 'rect': {
      const r = Math.min(8, w / 4, h / 4);
      const corner = (x: number, y: number) => `A${r} ${r} 0 0 1 ${x} ${y}`;
      return `M${r} 0 L${w - r} 0 ${corner(w, r)} L${w} ${h - r} ${corner(w - r, h)} L${r} ${h} ${corner(0, h - r)} L0 ${r} ${corner(r, 0)} Z`;
    }
  }
}
