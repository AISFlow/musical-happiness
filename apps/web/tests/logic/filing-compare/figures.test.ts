/**
 * The amounts of a filing's tables and how the two years' figures compare:
 * a small amount (0 to 99) is an amount, and only a list of numbers is the
 * notes a cell refers to; a negative in parentheses keeps its percent or
 * unit, and parentheses left open are no amount; a table's column of notes
 * is skipped and its current year's column read by its header, a year there
 * being an amount; amounts in other units (a cell's own `억원`, a section's
 * `(단위: 천원)` one year and `(단위: 백만원)` the next) are compared in the
 * current year's unit; a percentage is compared only with a percentage, its
 * change written in points.
 */
import { describe, expect, it } from 'vitest';

import { amountOf } from '../../../src/lib/features/filing-compare/compare/amounts.ts';
import {
  amountText,
  changeText,
  figureChanges,
  unitsText,
  type FigureChange,
} from '../../../src/lib/features/filing-compare/compare/figures.ts';

/** The only figure two years' texts give. */
function only(prior: string, current: string): FigureChange {
  const figures = figureChanges(prior, current);
  expect(figures).toHaveLength(1);
  const [figure] = figures;
  if (!figure) throw new Error('no figure');
  return figure;
}

describe('an amount', () => {
  it('may be small, and only a list of numbers is the notes a cell refers to', () => {
    for (const value of [0, 5, 42, 85, 99]) {
      expect(amountOf(String(value))).toMatchObject({ value, decimals: 0, percent: false });
    }
    expect(amountOf('1,234')).toMatchObject({ value: 1234 });
    expect(amountOf('5, 14')).toBeUndefined();
    expect(amountOf('3,12')).toBeUndefined();
  });

  it('in parentheses is a negative, its percent or unit inside or after them, and they must close', () => {
    expect(amountOf('(12.5%)')).toEqual({ value: -12.5, decimals: 1, percent: true, suffix: '%' });
    expect(amountOf('(1,234원)')).toEqual({
      value: -1234,
      decimals: 0,
      percent: false,
      suffix: '원',
    });
    expect(amountOf('(1,234)백만원')).toMatchObject({ value: -1234, suffix: '백만원' });
    expect(amountOf('$ (1,284.6)')).toMatchObject({ value: -1284.6, decimals: 1 });
    expect(amountOf('△300')).toMatchObject({ value: -300 });
    expect(amountOf('(-1,234)')).toMatchObject({ value: -1234 });
    expect(amountOf('(△1,234)')).toMatchObject({ value: -1234 });
    expect(amountOf('-$1,000')).toMatchObject({ value: -1000 });
    for (const cell of ['(1,234', '1,234)', '((1,234))', '(1,234))', '()', '(%)']) {
      expect(amountOf(cell), cell).toBeUndefined();
    }
  });

  it('that is a year is one only in a column of amounts', () => {
    expect(amountOf('2026')).toBeUndefined();
    expect(amountOf('2026', true)).toMatchObject({ value: 2026 });
  });
});

describe('the figures of a section', () => {
  it("read a year's small amount from its own column, never the other year's", () => {
    const provision = only('충당부채\t120\t100', '충당부채\t85\t120');
    expect(provision).toMatchObject({ prior: { value: 120 }, current: { value: 85 }, change: -35 });
    expect(provision.percent).toBeCloseTo(-29.17, 2);
    expect(only('현금\t150\t100', '현금\t0\t150')).toMatchObject({
      current: { value: 0 },
      change: -150,
      percent: -100,
    });
  });

  it("skip a table's column of notes, and read the current year's column by its header", () => {
    const head = '구분\t주석\t당기\t전기';
    const cash = only(`${head}\n현금\t5\t2024\t1,000`, `${head}\n현금\t5\t2,100\t2024`);
    expect(cash).toMatchObject({ prior: { value: 2024 }, current: { value: 2100 }, change: 76 });
    const later = only(
      '구분\t전기\t당기\n매출\t900\t1,000',
      '구분\t전기\t당기\n매출\t1,000\t1,500',
    );
    expect(later).toMatchObject({ prior: { value: 1000 }, current: { value: 1500 } });
    const years = only(
      'Segment\tFY 2024\tFY 2025\nCloud\t70\t90',
      'Segment\tFY 2025\tFY 2026\nCloud\t90\t120',
    );
    expect(years).toMatchObject({ prior: { value: 90 }, current: { value: 120 }, change: 30 });
  });

  it("compare amounts written in other units in the current year's unit", () => {
    const sales = only('매출액: 500억원', '매출액: 60,000백만원');
    expect(sales).toMatchObject({ change: 10_000, percent: 20 });
    expect(changeText(sales, 'pp')).toBe('+10,000백만원');
    const prior = '(단위: 천원)\n매출액\t120,000';
    const current = '(단위: 백만원)\n매출액\t150';
    expect(only(prior, current)).toMatchObject({
      change: 30,
      percent: 25,
      units: { prior: '천원', current: '백만원' },
    });
    const revenue = only('(in thousands)\nRevenue\t1,500', '(in millions)\nRevenue\t2.1');
    expect(revenue.change).toBe(0.6);
    expect(revenue.percent).toBeCloseTo(40, 6);
    expect(changeText(revenue, 'pp')).toBe('+0.6');
  });

  it("leave a year's amount out when its column's cell holds none, never reading the other year's", () => {
    const head = '구분\t당기\t전기';
    expect(only(`${head}\n현금\t900\t800`, `${head}\n현금\t\t900`)).toMatchObject({
      prior: { value: 900 },
      current: undefined,
      change: undefined,
    });
    const later = '구분\t전기\t당기';
    expect(only(`${later}\n현금\t800\t900`, `${later}\n현금\t900\t`)).toMatchObject({
      prior: { value: 900 },
      current: undefined,
      change: undefined,
    });
    expect(only(`${head}\n현금\t900\t800`, `${head}\n현금\tn/a\t900`).current).toBeUndefined();
  });

  it('read each table in the unit declared above it, not the first the section names', () => {
    const figures = figureChanges(
      '(단위: 천원)\n매출액\t120,000\n(단위: 원)\n주당배당금\t500',
      '(단위: 백만원)\n매출액\t150\n(단위: 원)\n주당배당금\t600',
    );
    expect(figures.map((figure) => [figure.label, figure.change, figure.percent])).toEqual([
      ['매출액', 30, 25],
      ['주당배당금', 100, 20],
    ]);
    expect(figures.map((figure) => unitsText(figure.units))).toEqual(['천원 → 백만원', '원']);
  });

  it('give no change between a percentage and an amount, nor between units that do not convert', () => {
    expect(only('Margin\t14.2%', 'Margin\t1,420')).toMatchObject({
      change: undefined,
      percent: undefined,
    });
    expect(only('(단위: 주)\n발행주식\t100', '(단위: 천원)\n발행주식\t200')).toMatchObject({
      change: undefined,
      percent: undefined,
    });
  });

  it('write a percentage with its sign, and its change in points', () => {
    const margin = only('Operating margin\t14.2%', 'Operating margin\t12.9%');
    expect(margin.change).toBe(-1.3);
    expect(margin.prior && amountText(margin.prior, margin.decimals)).toBe('14.2%');
    expect(margin.current && amountText(margin.current, margin.decimals)).toBe('12.9%');
    expect(changeText(margin, 'pp')).toBe('-1.3pp');
  });
});
