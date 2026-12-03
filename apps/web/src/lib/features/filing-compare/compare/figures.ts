/**
 * The figures of a section and how they changed: each line of a table (its
 * cells parted by tabs, by `|`, or by two spaces or more) or each line
 * `label: amount` whose label has letters and whose cells hold an amount
 * (amounts.ts) is a figure, its first amount the year's own (a filing puts
 * its current year first). The figures of the two years are paired by
 * their labels, in order where a label repeats, and each pair gives the
 * prior year's amount (`전기`), the current year's (`당기`), the change
 * (`증감`) and the change in percent (`증감률`), none from nothing.
 *
 * The unit is what the section says (`(단위: 백만원)`, `(in millions)`).
 */
import { amountOf, percentChange, type Amount } from './amounts.ts';

/** A figure of a section. */
export interface Figure {
  label: string;
  amount: Amount;
}

/** A figure of the two years. */
export interface FigureChange {
  label: string;
  prior: Amount | undefined;
  current: Amount | undefined;
  change: number | undefined;
  percent: number | undefined;
  decimals: number;
}

/** The most figures one section gives. */
export const MAX_FIGURES = 60;

const LABEL_VALUE = /^(.{2,40}?)\s*[:：]\s*(\S.{0,40})$/;
const HEADER_WORDS =
  /^(?:구\s*분|과\s*목|계정\s*과목|내\s*역|항\s*목|당\s*기|전\s*기|주\s*석|segment|item|description|fy\s*\d{4}|\d{4})$/i;
const UNIT =
  /\(\s*단위\s*[:：]\s*([^)\n]{1,16})\)|\(\s*(in\s+(?:millions|thousands|billions)[^)\n]{0,30})\)/i;

/** The cells of a line of a table, or its label and amount; undefined for a line of prose. */
function cellsOf(line: string): string[] | undefined {
  const trimmed = line.trim();
  if (trimmed.includes('\t')) return trimmed.split('\t').map((cell) => cell.trim());
  if (trimmed.includes('|')) {
    return trimmed
      .replace(/^\|/, '')
      .replace(/\|$/, '')
      .split('|')
      .map((cell) => cell.trim());
  }
  if (/\S\s{2,}\S/.test(trimmed)) return trimmed.split(/\s{2,}/);
  const pair = LABEL_VALUE.exec(trimmed);
  return pair ? [pair[1] ?? '', pair[2] ?? ''] : undefined;
}

/** The figure a line is; undefined for any other line, a header among them. */
function figureOf(line: string): Figure | undefined {
  const cells = cellsOf(line)?.filter((cell) => cell !== '');
  if (!cells || cells.length < 2) return undefined;
  const [label = '', ...rest] = cells;
  if (!/\p{L}/u.test(label) || label.length > 60 || HEADER_WORDS.test(label.trim()))
    return undefined;
  for (const cell of rest) {
    const amount = amountOf(cell);
    if (amount) return { label: label.replace(/\s+/g, ' ').trim(), amount };
  }
  return undefined;
}

/** The figures of a section's text, at most `MAX_FIGURES`. */
export function figuresOf(text: string): Figure[] {
  const figures: Figure[] = [];
  for (const line of text.split('\n')) {
    const figure = figureOf(line);
    if (figure) figures.push(figure);
    if (figures.length >= MAX_FIGURES) break;
  }
  return figures;
}

/** The unit a section names for its amounts. */
export function unitOf(text: string): string | undefined {
  const found = UNIT.exec(text);
  return (found?.[1] ?? found?.[2])?.trim();
}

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

/** How the figures of a section changed from the prior year's text to the current year's. */
export function figureChanges(prior: string, current: string): FigureChange[] {
  const before = keyed(figuresOf(prior));
  const after = keyed(figuresOf(current));
  const keys = [...after.keys(), ...[...before.keys()].filter((key) => !after.has(key))];
  return keys.slice(0, MAX_FIGURES).map((key) => {
    const was = before.get(key);
    const is = after.get(key);
    const both = was && is;
    const decimals = Math.max(was?.amount.decimals ?? 0, is?.amount.decimals ?? 0);
    return {
      label: (is ?? was)?.label ?? '',
      prior: was?.amount,
      current: is?.amount,
      // Rounded to the digits the amounts have: 1,231.5 less 1,190.2 is 41.3, not 41.29999.
      change: both ? Number((is.amount.value - was.amount.value).toFixed(decimals)) : undefined,
      percent: both ? percentChange(was.amount.value, is.amount.value) : undefined,
      decimals,
    };
  });
}
