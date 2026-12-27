/** What the formula and rollup builders offer of a board, and where they write it. */
import { describe, expect, it } from 'vitest';

import {
  errorPlace,
  formulaPresets,
  formulaProperties,
  FUNCTION_CHIPS,
  insertCall,
  insertText,
  propertyReference,
} from '$lib/logic/computed-formula.ts';
import { rollupProperties, rollupToStore } from '$lib/logic/computed-rollup.ts';
import type { PropertyTemplate, PropertyType } from '$lib/logic/wire.ts';

const property = (id: string, type: PropertyType, name = id): PropertyTemplate => ({
  id,
  name,
  type,
  options: [],
});
const ids = (properties: readonly PropertyTemplate[]) => properties.map(({ id }) => id);

describe('the formula builder', () => {
  it('names a property as the server finds it, and none a formula does not read', () => {
    const board = [
      property('a', 'number', 'Say "hi" \\'),
      property('b', 'text', 'Twice'),
      property('c', 'relation', 'Twice'),
      property('people', 'person'),
      property('self', 'formula'),
    ];
    expect(ids(formulaProperties(board, 'self'))).toEqual(['a', 'b']);
    expect(board.slice(0, 2).map((of) => propertyReference(of, board))).toEqual([
      String.raw`prop("Say \"hi\" \\")`,
      'prop("b")',
    ]);
    // Nothing names a property of a shared name whose identifier is another's name: its
    // own is written, which the server refuses, and not what reads the other.
    const taken = [...board, property('d', 'number', 'b')];
    expect(taken.slice(1, 3).map((of) => propertyReference(of, taken))).toEqual([
      'prop("Twice")',
      'prop("c")',
    ]);
  });

  it('puts a chip in place of the selection, which becomes the first argument of a call', () => {
    const dateAdd = FUNCTION_CHIPS.find(({ name }) => name === 'dateAdd');
    if (!dateAdd) throw new Error('no dateAdd');
    expect(insertText({ text: '1 + x', start: 4, end: 5 }, 'abc').text).toBe('1 + abc');
    expect(insertCall({ text: '', start: 0, end: 0 }, dateAdd)).toEqual({
      text: 'dateAdd(, 1, "days")',
      start: 8,
      end: 8,
    });
    expect(insertCall({ text: 'd', start: 0, end: 1 }, dateAdd).text).toBe('dateAdd(d, 1, "days")');
  });

  it('finds the character of an error past letters that take two units, and the end', () => {
    expect(errorPlace('"😀" + x', 6)).toMatchObject({ found: 'x', start: 7, end: 8 });
    expect(errorPlace('1 +', 9)).toMatchObject({ before: '1 +', found: '', start: 3, end: 3 });
  });

  it('writes the ready-made formulas of the properties whose names fit, and none without them', () => {
    const words = { late: 'Late', onTime: 'Fine' };
    const board = [
      property('n', 'number', '지출'),
      property('m', 'number', '예산'),
      property('start', 'date', 'Start'),
      property('due', 'date', 'Due'),
    ];
    const formulas = Object.fromEntries(
      formulaPresets({ all: board, ownId: 'own' }, words).map(({ id, formula }) => [id, formula]),
    );
    expect(formulas).toEqual({
      countdown: 'daysUntil(prop("Due"))',
      overdue: 'if(empty(prop("Due")), "", if(isOverdue(prop("Due")), "Late", "Fine"))',
      variance: 'prop("예산") - prop("지출")',
      leadTime: 'daysBetween(prop("Start"), prop("Due"))',
    });
    expect(formulaPresets({ all: [], ownId: 'own' }, words).every(({ formula }) => !formula)).toBe(
      true,
    );
  });
});

describe('the rollup settings', () => {
  it('reads of linked cards only what their board stores, and stores only what is read', () => {
    const board = [property('n', 'number'), property('d', 'date'), property('f', 'formula')];
    const read = (source: 'subCards' | 'relation', aggregate: 'sum' | 'max') =>
      ids(rollupProperties({ source, aggregate }, board, 'own'));
    expect(read('subCards', 'max')).toEqual(['n', 'd', 'f']);
    expect(read('relation', 'max')).toEqual(['n', 'd']);
    expect(read('relation', 'sum')).toEqual(['n']);
    const chosen = { aggregate: 'count', propertyId: 'n', relationPropertyId: 'r' } as const;
    expect(rollupToStore({ source: 'relation', ...chosen })).toEqual({
      source: 'relation',
      aggregate: 'count',
      relationPropertyId: 'r',
    });
    expect(rollupToStore({ source: 'subCards', ...chosen })).toEqual({
      source: 'subCards',
      aggregate: 'count',
    });
  });
});
