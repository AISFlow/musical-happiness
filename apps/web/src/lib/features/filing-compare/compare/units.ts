/**
 * The units a filing's amounts are written in, and how an amount of one
 * year is read in the other's: a section's unit (`(단위: 백만원)`,
 * `(in thousands)`) or a cell's own (`500억원`). Won in their thousands,
 * millions and hundreds of millions convert into one another, as do the
 * thousands, millions and billions an English filing counts in; won never
 * into those, and a unit of no known scale (`주`, `USD`) only into itself.
 * A year that names no unit is read in the other's, as it always was.
 */

/** What a unit multiplies its amounts by, and the money it counts. */
interface Scale {
  factor: number;
  money: 'won' | 'counted';
}

/** Won, by the words of their scales. */
const WON: ReadonlyMap<string, number> = new Map([
  ['원', 1],
  ['천원', 1e3],
  ['백만원', 1e6],
  ['억원', 1e8],
  ['십억원', 1e9],
  ['조원', 1e12],
]);
/** The scales an English filing counts in: `(in millions)`, `(in thousands, except per share data)`. */
const COUNTED: ReadonlyMap<string, number> = new Map([
  ['thousands', 1e3],
  ['millions', 1e6],
  ['billions', 1e9],
]);

/** A unit as compared: its letters and marks, without spaces, in lower case. */
const unitKey = (unit: string): string => unit.normalize('NFKC').replace(/\s+/g, '').toLowerCase();

/** The scale a unit names; undefined for one of no known scale. */
function scaleOf(unit: string): Scale | undefined {
  const won = WON.get(unitKey(unit));
  if (won !== undefined) return { factor: won, money: 'won' };
  const counted = /\b(thousands|millions|billions)\b/i.exec(unit)?.[1]?.toLowerCase();
  const factor = counted === undefined ? undefined : COUNTED.get(counted);
  return factor === undefined ? undefined : { factor, money: 'counted' };
}

/** Whether two units are one: the same words, any spaces or case. */
export const sameUnit = (one: string, other: string): boolean => unitKey(one) === unitKey(other);

/**
 * How many of `current`'s unit one of `prior`'s makes: 100 from `억원` into `백만원`, 0.001
 * from thousands into millions; 1 when they are one, or when either year names none;
 * undefined when they do not convert.
 */
export function unitRatio(
  prior: string | undefined,
  current: string | undefined,
): number | undefined {
  if (prior === undefined || current === undefined || sameUnit(prior, current)) return 1;
  const was = scaleOf(prior);
  const is = scaleOf(current);
  if (was === undefined || is?.money !== was.money) return undefined;
  return was.factor / is.factor;
}
