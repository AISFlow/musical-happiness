/**
 * Fixed effects absorbed by demeaning (the within transformation): each
 * variable minus its mean within each level of each fixed effect, repeated
 * over the effects until nothing moves (the method of alternating
 * projections, as `reghdfe` does). One effect needs one pass; two or more
 * converge geometrically. By Frisch–Waugh–Lovell the slopes, residuals and
 * heteroskedasticity-robust variances that follow are those of the
 * regression with a dummy for every level.
 */
import type { Column } from './linalg.ts';

/** How far a pass may still move a value, relative to the variable's size, when the passes stop. */
const TOLERANCE = 1e-12;
const MAX_PASSES = 10_000;

/** The levels of one fixed effect, as indexes from 0, per kept row. */
export interface Levels {
  codes: Int32Array;
  count: number;
}

/** The levels of `values` (one per kept row), coded in the order first seen. */
export function levelsOf(values: readonly string[]): Levels {
  const seen = new Map<string, number>();
  const codes = new Int32Array(values.length);
  values.forEach((value, row) => {
    let code = seen.get(value);
    if (code === undefined) {
      code = seen.size;
      seen.set(value, code);
    }
    codes[row] = code;
  });
  return { codes, count: seen.size };
}

/** Takes from `column` its mean within each level; gives the largest change made. */
function demeanOnce(column: Column, levels: Levels): number {
  const sums = new Float64Array(levels.count);
  const counts = new Float64Array(levels.count);
  for (let row = 0; row < column.length; row += 1) {
    const code = levels.codes[row] ?? 0;
    sums[code] = (sums[code] ?? 0) + (column[row] ?? 0);
    counts[code] = (counts[code] ?? 0) + 1;
  }
  let moved = 0;
  for (let row = 0; row < column.length; row += 1) {
    const code = levels.codes[row] ?? 0;
    const shift = (sums[code] ?? 0) / (counts[code] ?? 1);
    column[row] = (column[row] ?? 0) - shift;
    moved = Math.max(moved, Math.abs(shift));
  }
  return moved;
}

/** `column` with every one of `effects` absorbed, as a new column. */
export function absorb(column: Column, effects: readonly Levels[]): Column {
  const result = Float64Array.from(column);
  const size = result.reduce((largest, value) => Math.max(largest, Math.abs(value)), 0) || 1;
  for (let pass = 0; pass < MAX_PASSES; pass += 1) {
    let moved = 0;
    for (const levels of effects) moved = Math.max(moved, demeanOnce(result, levels));
    if (effects.length === 1 || moved <= TOLERANCE * size) break;
  }
  return result;
}

/** Whether every level of `fine` lies within one level of `coarse`: then `coarse` adds nothing to `fine`. */
function nestedIn(fine: Levels, coarse: Levels): boolean {
  const within = new Int32Array(fine.count).fill(-1);
  for (let row = 0; row < fine.codes.length; row += 1) {
    const code = fine.codes[row] ?? 0;
    const outer = coarse.codes[row] ?? 0;
    if ((within[code] ?? -1) === -1) within[code] = outer;
    else if (within[code] !== outer) return false;
  }
  return true;
}

/** The groups of rows two effects connect: a level of either joins the rows it holds. */
function connectedGroups(a: Levels, b: Levels): number {
  const parent = Int32Array.from({ length: a.count + b.count }, (_, node) => node);
  const root = (node: number): number => {
    let at = node;
    while (parent[at] !== at) {
      const up = parent[parent[at] ?? at] ?? at;
      parent[at] = up;
      at = up;
    }
    return at;
  };
  for (let row = 0; row < a.codes.length; row += 1) {
    const left = root(a.codes[row] ?? 0);
    const right = root(a.count + (b.codes[row] ?? 0));
    if (left !== right) parent[left] = right;
  }
  let groups = 0;
  for (let node = 0; node < parent.length; node += 1) if (root(node) === node) groups += 1;
  return groups;
}

/**
 * The degrees of freedom the effects take, the constant included: the rank
 * of their dummies. An effect whose every level lies within one level of
 * another (an industry over its firms, the same column twice) adds nothing
 * and is left out first. The two first of the rest take their levels less
 * one for each group of rows they connect, exactly (firm and year, however
 * unbalanced); each further effect its levels less one, which is exact when
 * it is connected to those before and otherwise counts a little too many,
 * as `reghdfe` does past two effects.
 */
export function absorbedDegrees(effects: readonly Levels[]): number {
  const kept = effects.filter(
    (effect, index) =>
      !effects.some(
        (other, at) =>
          at !== index &&
          nestedIn(other, effect) &&
          // Of two that hold the same groups, the first is kept.
          !(at > index && nestedIn(effect, other)),
      ),
  );
  const [first, second, ...rest] = kept;
  if (!first) return 0;
  if (!second) return first.count;
  const two = first.count + second.count - connectedGroups(first, second);
  return rest.reduce((total, levels) => total + levels.count - 1, two);
}
