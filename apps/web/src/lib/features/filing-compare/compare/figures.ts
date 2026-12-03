/**
 * The figures of a section and how they changed: each line of a table (its
 * cells parted by tabs, by `|`, or by two spaces or more) or each line
 * `label: amount` whose label has letters and whose cells hold an amount
 * (amounts.ts) is a figure. A table's header names its columns: a column of
 * notes (`주석`) or of years (`만기`) holds no amount and is skipped, and the
 * current year's (`당기`, the latest `FY 2026`, `제57기`) is read before the
 * others, alone: a current year's cell left empty is no amount, never the
 * year before's. With no header, a line's first amount is the year's own (a
 * filing puts its current year first). The figures of the two years are paired by
 * their labels, in order where a label repeats, and each pair gives the
 * prior year's amount (`전기`), the current year's (`당기`), the change
 * (`증감`) and the change in percent (`증감률`), none from nothing.
 *
 * The unit is what the text says above the table (`(단위: 백만원)`,
 * `(in millions)`), each table its own, or what a cell does (`500억원`),
 * and the prior year's amount is read in the
 * current year's unit (units.ts); a change is given in that unit, or none
 * when the units do not convert. A percentage is compared only with one, its
 * change in points.
 */
import { amountOf, formatAmount, formatChange, percentChange, type Amount } from './amounts.ts';
import { sameUnit, unitRatio } from './units.ts';

/** A figure of a section. */
export interface Figure {
  label: string;
  amount: Amount;
  /** The unit the text names above it, for its table; undefined when none. */
  unit: string | undefined;
}

/** A figure of the two years. */
export interface FigureChange {
  label: string;
  prior: Amount | undefined;
  current: Amount | undefined;
  /** In the current year's unit; undefined from nothing, or between units that do not convert. */
  change: number | undefined;
  percent: number | undefined;
  /** The digits after the point of the two years' amounts. */
  decimals: number;
  /** The digits after the point of the change: more when the prior year's unit was the smaller. */
  changeDecimals: number;
  /** The units of the tables it was read from, in each year. */
  units: Units;
}

/** The units the two years name for a figure's amounts. */
export interface Units {
  prior: string | undefined;
  current: string | undefined;
}

/** The most figures one section gives. */
export const MAX_FIGURES = 60;

const LABEL_VALUE = /^(.{2,40}?)\s*[:：]\s*(\S.{0,40})$/;
const HEADER_WORDS =
  /^(?:구\s*분|과\s*목|계정\s*과목|내\s*역|항\s*목|당\s*기|전\s*기|주\s*석|segment|item|description|fy\s*\d{4}|\d{4})$/i;
const UNIT =
  /\(\s*단위\s*[:：]\s*([^)\n]{1,16})\)|\(\s*(in\s+(?:millions|thousands|billions)[^)\n]{0,30})\)/i;

/** What a column of a table holds, by its header: skipped, or amounts ranked by their year. */
type Column = 'skipped' | { rank: number } | undefined;

/** Headers of columns that hold no amount: notes' numbers, years of maturity. */
const SKIPPED_COLUMN = /^(?:주\s*석|notes?|연\s*도|년\s*도|만\s*기(?:\s*일)?|years?|maturity)$/i;
const CURRENT_COLUMN = /^(?:당\s*기(?:\s*말)?|current(?:\s+year)?)$/i;
const PRIOR_COLUMN = /^(?:전\s*기(?:\s*말)?|prior(?:\s+year)?)$/i;
const AMOUNT_COLUMN = /^(?:금\s*액|amounts?)$/i;
/** A year's column: `2026`, `FY 2026`, `2026년`, `2026.12.31`. */
const YEAR_COLUMN = /^(?:fy\s*)?((?:19|20)\d{2})(?:\s*년|[.\-/]\d{1,2}[.\-/]\d{1,2})?$/i;
/** A term's column, as a Korean filing numbers its years: `제57기`, `제57기말`. */
const TERM_COLUMN = /^제\s*(\d{1,3})\s*기(?:\s*말)?$/;

/** The column a header's cell names; undefined for one it does not. */
function columnOf(header: string): Column {
  const cell = header.trim();
  if (SKIPPED_COLUMN.test(cell)) return 'skipped';
  if (CURRENT_COLUMN.test(cell)) return { rank: Number.MAX_SAFE_INTEGER };
  if (PRIOR_COLUMN.test(cell)) return { rank: -1 };
  if (AMOUNT_COLUMN.test(cell)) return { rank: 0 };
  const year = YEAR_COLUMN.exec(cell)?.[1] ?? TERM_COLUMN.exec(cell)?.[1];
  return year === undefined ? undefined : { rank: Number(year) };
}

/** A line's cells, and whether they are a table's (else a label and its amount). */
interface Cells {
  cells: string[];
  table: boolean;
}

/** The cells of a line of a table, or its label and amount; undefined for a line of prose. */
function cellsOf(line: string): Cells | undefined {
  const trimmed = line.trim();
  const split = (cells: string[]): Cells => ({
    cells: cells.map((cell) => cell.trim()),
    table: true,
  });
  if (trimmed.includes('\t')) return split(trimmed.split('\t'));
  if (trimmed.includes('|')) return split(trimmed.replace(/^\|/, '').replace(/\|$/, '').split('|'));
  if (/\S\s{2,}\S/.test(trimmed)) return split(trimmed.split(/\s{2,}/));
  const pair = LABEL_VALUE.exec(trimmed);
  return pair ? { cells: [pair[1] ?? '', pair[2] ?? ''], table: false } : undefined;
}

/**
 * The columns a line of a table names when it is a header: a cell or more names a column, and
 * none holds an amount. A header that names a column in its first cell has no label's column
 * there (`\t2026\t2025`, its first cell cut), so its columns start one later.
 */
function headerOf(cells: readonly string[]): Column[] | undefined {
  const [first = '', ...rest] = cells;
  if (rest.some((cell) => amountOf(cell) !== undefined)) return undefined;
  const named = rest.map(columnOf);
  const firstNamed = columnOf(first);
  if (firstNamed !== undefined) return [undefined, firstNamed, ...named];
  if (named.every((column) => column === undefined)) return undefined;
  return [undefined, ...named];
}

/**
 * The amount of a line's cells in a table's columns: the cell of the column the header ranks
 * highest (the first of those), and none when that cell holds none, never another year's.
 * With no column ranked, the first amount of a column not skipped.
 */
function rankedAmount(cells: readonly string[], columns: readonly Column[]): Amount | undefined {
  let chosen: { at: number; rank: number } | undefined;
  columns.forEach((column, at) => {
    if (at === 0 || column === undefined || column === 'skipped') return;
    if (!chosen || column.rank > chosen.rank) chosen = { at, rank: column.rank };
  });
  if (chosen) return amountOf(cells[chosen.at] ?? '', true);
  for (let at = 1; at < cells.length; at += 1) {
    const amount = columns[at] === 'skipped' ? undefined : amountOf(cells[at] ?? '');
    if (amount) return amount;
  }
  return undefined;
}

/** The figure a line's cells are, in `unit`; undefined for any other, a header among them. */
function figureOf(
  cells: readonly string[],
  columns: readonly Column[] | undefined,
  unit: string | undefined,
): Figure | undefined {
  const label = cells[0] ?? '';
  if (!/\p{L}/u.test(label) || label.length > 60 || HEADER_WORDS.test(label)) return undefined;
  const amount = columns
    ? rankedAmount(cells, columns)
    : cells
        .slice(1)
        .filter((cell) => cell !== '')
        .map((cell) => amountOf(cell))
        .find((found) => found !== undefined);
  return amount && { label: label.replace(/\s+/g, ' ').trim(), amount, unit };
}

/**
 * The figures of a section's text, at most `MAX_FIGURES`: a table's header read for its
 * columns, and each figure in the unit last named above it.
 */
export function figuresOf(text: string): Figure[] {
  const figures: Figure[] = [];
  /** The columns of the table the line is in, while its header holds. */
  let columns: Column[] | undefined;
  /** The unit named last, which the tables under it are written in. */
  let unit: string | undefined;
  for (const line of text.split('\n')) {
    unit = unitOf(line) ?? unit;
    const read = cellsOf(line);
    if (!read?.table) columns = undefined;
    if (!read || read.cells.length < 2) continue;
    const header = read.table ? headerOf(read.cells) : undefined;
    if (header) {
      columns = header;
      continue;
    }
    const figure = figureOf(read.cells, columns, unit);
    if (figure) figures.push(figure);
    if (figures.length >= MAX_FIGURES) break;
  }
  return figures;
}

/** The first unit a text names for its amounts. */
export function unitOf(text: string): string | undefined {
  const found = UNIT.exec(text);
  return (found?.[1] ?? found?.[2])?.trim();
}

/** The digits after the point a number needs, as JavaScript writes it (at most six here). */
const fractionDigits = (value: number): number => String(value).split('.')[1]?.length ?? 0;

/** What figures are paired by: the label's letters and numbers, without a mark it starts with. */
const figureKey = (label: string): string =>
  label
    .normalize('NFKC')
    .toLowerCase()
    .replace(/^(?:\(\d+\)|\d+[.)]|[가-하][.)])\s*/, '')
    .replace(/[^\p{L}\p{N}]/gu, '');

/** The figures by their keys, each with the times its key came before. */
function keyed(figures: readonly Figure[]): Map<string, Figure> {
  const seen = new Map<string, number>();
  const by = new Map<string, Figure>();
  for (const figure of figures) {
    const key = figureKey(figure.label);
    const times = seen.get(key) ?? 0;
    seen.set(key, times + 1);
    by.set(`${key}#${times}`, figure);
  }
  return by;
}

/**
 * The change from the prior year's amount, read in the current year's unit, and the digits it
 * is written with; undefined when they do not compare.
 */
function compared(was: Amount, is: Amount, units: Units) {
  if (was.percent !== is.percent) return undefined;
  const ratio = was.percent ? 1 : unitRatio(was.suffix ?? units.prior, is.suffix ?? units.current);
  if (ratio === undefined) return undefined;
  const prior = was.value * ratio;
  // From thousands into millions, 1,500 is 1.500: up to three more digits after the point.
  const converted = Math.max(0, was.decimals - Math.round(Math.log10(ratio)));
  const decimals = Math.min(6, Math.max(is.decimals, converted));
  // Rounded to the digits the amounts have: 1,231.5 less 1,190.2 is 41.3, not 41.29999.
  const change = Number((is.value - prior).toFixed(decimals));
  return {
    change,
    percent: percentChange(prior, is.value),
    // As many as the amounts are written with, and more only where the change needs them.
    decimals: Math.max(was.decimals, is.decimals, fractionDigits(change)),
  };
}

/** How the figures of a section changed from the prior year's text to the current year's. */
export function figureChanges(prior: string, current: string): FigureChange[] {
  const before = keyed(figuresOf(prior));
  const after = keyed(figuresOf(current));
  const keys = [...after.keys(), ...[...before.keys()].filter((key) => !after.has(key))];
  return keys.slice(0, MAX_FIGURES).map((key) => {
    const units = { prior: before.get(key)?.unit, current: after.get(key)?.unit };
    const was = before.get(key)?.amount;
    const is = after.get(key)?.amount;
    const decimals = Math.max(was?.decimals ?? 0, is?.decimals ?? 0);
    const both = was && is ? compared(was, is, units) : undefined;
    return {
      label: (after.get(key) ?? before.get(key))?.label ?? '',
      prior: was,
      current: is,
      change: both?.change,
      percent: both?.percent,
      decimals,
      changeDecimals: both?.decimals ?? decimals,
      units,
    };
  });
}

/** The units of two years as a reader is told them: `백만원`, or `천원 → 백만원` when they differ. */
export function unitsText(units: Units): string | undefined {
  const { prior, current } = units;
  if (prior !== undefined && current !== undefined && !sameUnit(prior, current)) {
    return `${prior} → ${current}`;
  }
  return current ?? prior;
}

/** An amount as written, with its percent or unit: `14.2%`, `500억원`, `1,231.5`. */
export const amountText = (amount: Amount, decimals: number): string =>
  `${formatAmount(amount.value, decimals)}${amount.suffix ?? ''}`;

/** A figure's change with its sign, in points (`points`) for a percentage, in its unit for an amount with one. */
export function changeText(figure: FigureChange, points: string): string {
  if (figure.change === undefined) return '—';
  const text = formatChange(figure.change, figure.changeDecimals);
  return `${text}${figure.current?.percent ? points : (figure.current?.suffix ?? '')}`;
}

/** A figure's change in percent, one digit after the point. */
export const percentText = (figure: FigureChange): string =>
  figure.percent === undefined ? '—' : `${formatChange(figure.percent, 1)}%`;
