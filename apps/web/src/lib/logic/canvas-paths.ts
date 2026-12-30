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
  /** Where it starts, the two points it is bent by, and where it ends. */
  readonly points: readonly [Point, Point, Point, Point];
}

/** The curve between the points `s` and `t`, bent by the handles `a` and `b`. */
function bezier(s: Point, a: Point, b: Point, t: Point): Curve {
  const mid = (axis: 'x' | 'y') => (s[axis] + 3 * a[axis] + 3 * b[axis] + t[axis]) / 8;
  return {
    path: `M${s.x} ${s.y} C${a.x} ${a.y} ${b.x} ${b.y} ${t.x} ${t.y}`,
    middle: { x: mid('x'), y: mid('y') },
    points: [s, a, b, t],
  };
}

/** In how many straight pieces a curve is gone along that leave it nowhere by more than `most`. */
function piecesOf([s, a, b, t]: Curve['points'], most: number): number {
  const bend = (one: Point, two: Point, three: Point): number =>
    Math.hypot(one.x - 2 * two.x + three.x, one.y - 2 * two.y + three.y);
  // A straight piece leaves a curve by an eighth of how fast it turns there, at most.
  return Math.max(1, Math.ceil(Math.sqrt((6 * Math.max(bend(s, a, b), bend(a, b, t))) / 8 / most)));
}

/** The curve up to `part` of its way, and the rest of it, each by the points it is bent by. */
function cut([s, a, b, t]: Curve['points'], part: number): [Curve['points'], Curve['points']] {
  const between = (one: Point, two: Point): Point => ({
    x: one.x + (two.x - one.x) * part,
    y: one.y + (two.y - one.y) * part,
  });
  const [sa, ab, bt] = [between(s, a), between(a, b), between(b, t)];
  const [first, second] = [between(sa, ab), between(ab, bt)];
  const on = between(first, second);
  return [
    [s, sa, first, on],
    [on, second, bt, t],
  ];
}

/** Whether `at` is farther than `reach` from the box of the four points, which a curve lies among. */
function isOutOfReach([s, a, b, t]: Curve['points'], at: Point, reach: number): boolean {
  return (
    at.x < Math.min(s.x, a.x, b.x, t.x) - reach ||
    at.x > Math.max(s.x, a.x, b.x, t.x) + reach ||
    at.y < Math.min(s.y, a.y, b.y, t.y) - reach ||
    at.y > Math.max(s.y, a.y, b.y, t.y) + reach
  );
}

/** Whether `at` is no farther than `reach` from the curve. */
export function isNearCurve({ points }: Curve, at: Point, reach: number): boolean {
  // The whole curve lies among its four points.
  if (isOutOfReach(points, at, reach)) return false;
  const [xs, ys] = [points.map(({ x }) => x), points.map(({ y }) => y)];
  const along = ([s = 0, a = 0, b = 0, t = 0]: number[], part: number): number => {
    const left = 1 - part;
    return left ** 3 * s + 3 * left ** 2 * part * a + 3 * left * part ** 2 * b + part ** 3 * t;
  };
  const pieces = piecesOf(points, reach / 12);
  /** Whether `at` is near one of the straight pieces `from` to `to`, which are the part `of`. */
  const isNear = (of: Curve['points'], from: number, to: number): boolean => {
    // No piece of a part leaves the box of its points: a pixel more is for what is lost in reckoning them.
    if (isOutOfReach(of, at, reach + 1)) return false;
    if (to - from > 1) {
      const half = from + Math.floor((to - from) / 2);
      const [first, second] = cut(of, (half - from) / (to - from));
      return isNear(first, from, half) || isNear(second, half, to);
    }
    const [x, y] = [along(xs, from / pieces), along(ys, from / pieces)];
    const [dx, dy] = [along(xs, to / pieces) - x, along(ys, to / pieces) - y];
    const part = ((at.x - x) * dx + (at.y - y) * dy) / (dx * dx + dy * dy || 1);
    const on = Math.min(1, Math.max(0, part));
    return Math.hypot(at.x - x - on * dx, at.y - y - on * dy) <= reach;
  };
  return isNear(points, 0, pieces);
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
