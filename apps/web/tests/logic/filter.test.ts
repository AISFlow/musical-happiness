/**
 * The filter of cards: a clause on a property of options, text, people or
 * dates, groups of clauses, and the properties a new card takes from a filter.
 */
import { beforeEach, describe, expect, test, vi } from 'vitest';

import { addDays, calendarDate, dateOfUtc, type CalendarDate } from '$lib/logic/dates.ts';
import { diagnostics } from '$lib/logic/diagnostics.ts';
import {
  applyFilterGroup,
  isClauseMet,
  isFilterGroupMet,
  propertiesThatMeetFilterGroup,
  propertyThatMeetsFilterClause,
} from '$lib/logic/filter.ts';
import {
  createFilterClause,
  createFilterGroup,
  setCardProperty,
  type Card,
  type FilterClause,
  type FilterGroup,
  type PropertyTemplate,
} from '$lib/logic/wire.ts';

import { at } from '../support/zones.ts';

import { createTestBoard, createTestCard } from './support/factory.ts';

// The person reading the board, in a time zone of their own wherever the tests run.
const reader = { timeZone: 'Asia/Seoul' };

type Condition = FilterClause['condition'];

const clause = (condition: Condition, values: string[], propertyId = 'propertyId'): FilterClause =>
  createFilterClause({ propertyId, condition, values });
const group = (operation: 'and' | 'or', ...filters: FilterGroup['filters']): FilterGroup =>
  createFilterGroup({ operation, filters });
const property = (
  type: PropertyTemplate['type'],
  options: PropertyTemplate['options'] = [],
): PropertyTemplate => ({ id: 'propertyId', name: 'myProperty', type, options });

const board = createTestBoard();
board.id = '1';

function card(change?: (made: Card) => void): Card {
  const made = createTestCard(board);
  made.id = '1';
  made.title = 'card1';
  change?.(made);
  return made;
}
const holding = (value: Parameters<typeof setCardProperty>[2]): Card =>
  card((made) => {
    setCardProperty(made, 'propertyId', value);
  });

const card1 = holding('Status');
card1.createdAt = at(reader.timeZone, 2023, 12, 7);
card1.updatedAt = at(reader.timeZone, 2023, 12, 7);
card1.deletedAt = at(reader.timeZone, 2023, 12, 7);

const report = vi.spyOn(diagnostics, 'report').mockImplementation(() => undefined);
beforeEach(() => {
  report.mockClear();
});

describe('a clause on a value of text', () => {
  test.each<[Condition, string[], boolean]>([
    ['isNotEmpty', ['Status'], true],
    ['isEmpty', ['Status'], false],
    ['includes', ['Status'], true],
    ['includes', [], true],
    ['notIncludes', ['Status'], false],
    ['notIncludes', [], true],
  ])('%s %j: %s', (condition, values, met) => {
    expect(isClauseMet(clause(condition, values), [], card1, reader)).toBe(met);
  });
});

describe('a clause on people', () => {
  test.each<[Condition, string[], boolean]>([
    ['isNotEmpty', [], true],
    ['isEmpty', [], false],
    ['includes', [], true],
    ['includes', ['personid1'], true],
    ['includes', ['personid2', 'personid1'], true],
    ['includes', ['personid2'], false],
    ['notIncludes', ['personid2'], true],
    ['notIncludes', ['personid1'], false],
  ])('one person, %s %j: %s', (condition, values, met) => {
    const one = holding('personid1');
    expect(isClauseMet(clause(condition, values), [property('person')], one, reader)).toBe(met);
  });

  test.each<[Condition, string[], boolean]>([
    ['isNotEmpty', [], true],
    ['isEmpty', [], false],
    ['includes', [], true],
    ['includes', ['personid1'], true],
    ['includes', ['personid2'], true],
    ['includes', ['personid3', 'personid1'], true],
    ['includes', ['personid3', 'personid2'], true],
    ['includes', ['personid3'], false],
    ['notIncludes', ['personid3'], true],
    ['notIncludes', ['personid3', 'personid4'], true],
    ['notIncludes', ['personid3', 'personid2'], false],
  ])('several people, %s %j: %s', (condition, values, met) => {
    const two = holding(['personid1', 'personid2']);
    expect(isClauseMet(clause(condition, values), [property('multiPerson')], two, reader)).toBe(
      met,
    );
  });

  test.each<[Condition, string[], boolean]>([
    ['includes', [], true],
    ['includes', ['personid1'], true],
    ['includes', ['personid3', 'personid1'], true],
    ['includes', ['personid3'], false],
    ['notIncludes', ['personid2'], true],
    ['notIncludes', ['personid1'], false],
  ])('who made the card, %s %j: %s', (condition, values, met) => {
    const theirs = card((made) => {
      made.createdBy = 'personid1';
    });
    expect(isClauseMet(clause(condition, values), [property('createdBy')], theirs, reader)).toBe(
      met,
    );
  });
});

describe('a clause on a date', () => {
  /** Days are counted from `first`; a clause with no day has no value. */
  const meets = (
    type: 'date' | 'createdTime',
    on: Card,
    first: CalendarDate,
    [condition, days]: [Condition, number?],
  ): boolean => {
    const values = days === undefined ? [] : [addDays(first, days).toString()];
    return isClauseMet(clause(condition, values), [property(type)], on, reader);
  };

  // A date property holds a calendar day, and so does a date filter.
  const today = dateOfUtc(Date.now());

  test.each<[Condition, number | undefined, boolean]>([
    ['isSet', undefined, true],
    ['isNotSet', undefined, false],
    ['isBefore', 1, true],
    ['isBefore', -1, false],
    ['isAfter', -1, true],
    ['isAfter', 1, false],
    ['is', 0, true],
    ['is', -1, false],
  ])('one day, %s day %s: %s', (condition, day, met) => {
    expect(meets('date', holding({ from: today }), today, [condition, day])).toBe(met);
  });

  // The range is days 0 to 2.
  test.each<[Condition, number | undefined, boolean]>([
    ['isBefore', undefined, true],
    ['isBefore', -1, false],
    ['isBefore', 1, true],
    ['isBefore', 3, true],
    ['isAfter', undefined, true],
    ['isAfter', 3, false],
    ['isAfter', 1, true],
    ['isAfter', -1, true],
    ['is', undefined, true],
    ['is', -1, false],
    ['is', 1, true],
    ['is', 3, false],
  ])('a range, %s day %s: %s', (condition, day, met) => {
    const range = holding({ from: today, to: addDays(today, 2) });
    expect(meets('date', range, today, [condition, day])).toBe(met);
  });

  // The filter compares calendar days in the reader's time zone, so these cases
  // hold in every time zone: the card was made on 7 December 2023, for the reader.
  test.each<[Condition, number | undefined, boolean]>([
    ['isSet', undefined, true],
    ['isNotSet', undefined, false],
    ['isBefore', 1, true],
    ['isBefore', 0, false],
    ['isAfter', -1, true],
    ['isAfter', 0, false],
    // On that date regardless of time.
    ['is', 0, true],
    ['is', -1, false],
    ['is', 1, false],
  ])('when the card was made, %s day %s: %s', (condition, day, met) => {
    expect(meets('createdTime', card1, calendarDate(2023, 12, 7), [condition, day])).toBe(met);
  });
});

describe('a group of clauses', () => {
  const met = clause('isNotEmpty', ['Status']);
  const alsoMet = clause('includes', ['Status']);
  const unmet = clause('notIncludes', ['Status']);
  const alsoUnmet = clause('isEmpty', ['Status']);

  test.each<[string, FilterGroup, boolean]>([
    ['nothing', group('and'), true],
    ['one met or one not', group('or', unmet, met), true],
    ['the same, a group down', group('or', group('or', unmet, met)), true],
    ['neither of two', group('or', unmet, alsoUnmet), false],
    ['one met and one not', group('and', unmet, met), false],
    ['both of two', group('and', alsoMet, met), true],
    ['one met and one not, a group down', group('and', group('and', unmet, met)), false],
  ])('asks for %s', (_, filter, expected) => {
    expect(isFilterGroupMet(filter, [], card1, reader)).toBe(expected);
  });

  test.each<[string, FilterGroup, Card[]]>([
    ['one clause of two that is met', group('or', unmet, met), [card1]],
    ['its title in another case', group('and', clause('contains', ['Card1'], 'title')), [card1]],
    ['a title it must not have', group('and', clause('notContains', ['card1'], 'title')), []],
  ])('leaves the cards that have %s', (_, filter, left) => {
    expect(applyFilterGroup(filter, [], [card1], reader)).toEqual(left);
  });
});

describe('the value that meets a clause', () => {
  const option = { id: 'idOption', label: '', color: 'default' as const };

  test('is none for a property the board does not have, which is reported', () => {
    const { id } = propertyThatMeetsFilterClause(clause('isNotEmpty', ['Status']), []);
    expect(report).toHaveBeenCalledTimes(1);
    expect(id).toBe('propertyId');
  });

  test.each<[string, FilterClause, PropertyTemplate, string | undefined]>([
    ['text, not empty', clause('isNotEmpty', ['Status']), property('text'), undefined],
    [
      'a select, not empty',
      clause('isNotEmpty', ['Status']),
      property('select', [option]),
      'idOption',
    ],
    ['a select of no options', clause('isNotEmpty', ['Status']), property('select'), undefined],
    ['a value included', clause('includes', ['Status']), property('text'), 'Status'],
    ['no value included', clause('includes', []), property('text'), undefined],
    ['a value left out', clause('notIncludes', []), property('text'), undefined],
    ['text, empty', clause('isEmpty', []), property('text'), undefined],
    ['who made it', clause('is', []), property('createdBy'), undefined],
  ])('%s', (_, filter, template, value) => {
    const result = propertyThatMeetsFilterClause(filter, [template]);
    expect(result.id).toBe('propertyId');
    if (value === undefined) expect(result.value).toBeFalsy();
    else expect(result.value).toBe(value);
    expect(report).not.toHaveBeenCalled();
  });
});

describe('the values a new card takes from a filter', () => {
  const both = [clause('includes', ['Status']), clause('isNotEmpty', ['Status'])];

  test.each<[string, FilterGroup | undefined]>([
    ['no filter', undefined],
    ['an empty one', group('and')],
    ['an "or" on a property the board does not have', group('or', ...both)],
    ['an "and" on a property the board does not have', group('and', ...both)],
  ])('are none for %s', (_, filter) => {
    expect(propertiesThatMeetFilterGroup(filter, [])).toEqual({});
  });

  test.each(['or', 'and'] as const)('are the value included, for an "%s"', (operation) => {
    const values = propertiesThatMeetFilterGroup(group(operation, ...both), [property('text')]);
    expect(values.propertyId).toBe('Status');
  });

  describe('look into the groups of the filter', () => {
    const templates = ['status', 'phase', 'kind'].map((id) => ({ ...property('select'), id }));
    const includes = (id: string, value: string) => clause('includes', [value], id);
    const todo = includes('status', 'todo');
    const build = includes('phase', 'build');

    test.each<[string, FilterGroup, Record<string, string>]>([
      // A group the editor makes: the same condition, one level down.
      ['one a level down', group('and', group('or', todo)), { status: 'todo' }],
      [
        'every part of an "and"',
        group('and', todo, group('and', build)),
        { status: 'todo', phase: 'build' },
      ],
      // Of an "or" the first part alone, a group or not: enough to meet it.
      [
        'the first of an "or"',
        group('or', group('and', todo, build), includes('kind', 'bug')),
        { status: 'todo', phase: 'build' },
      ],
    ])('%s', (_, filter, values) => {
      expect(propertiesThatMeetFilterGroup(filter, templates)).toEqual(values);
    });
  });
});
