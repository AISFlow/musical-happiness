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

/**
 * The degrees of freedom the effects take, the constant included: the sum
 * of their levels less one for each effect after the first, exact for one
 * effect and for two whose levels are connected (firm and year).
 */
export function absorbedDegrees(effects: readonly Levels[]): number {
  if (effects.length === 0) return 0;
  return effects.reduce((total, levels) => total + levels.count, 0) - (effects.length - 1);
}
