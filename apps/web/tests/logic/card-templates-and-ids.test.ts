import { describe, expect, it } from 'vitest';

import {
  cardKeyOrNumber,
  cardsNamed,
  formatCardKey,
  isValidCardIdPrefix,
  normalizeCardIdPrefix,
  parseCardKeyQuery,
} from '$lib/logic/card-numbers.ts';
import {
  isValidRecurrenceTime,
  isValidTemplateRecurrence,
  renderCardTemplateTitle,
  sameRecurrence,
} from '$lib/logic/card-template-pattern.ts';
import { reciprocalPropertyId } from '$lib/features/card/property-change.ts';
import { searchFilterCards } from '$lib/logic/search.ts';
import { createBoard, createCard, type PropertyTemplate } from '$lib/logic/wire.ts';

describe('project unique card IDs', () => {
  it('validates and normalizes board card ID prefixes', () => {
    expect(normalizeCardIdPrefix(' lab ')).toBe('LAB');
    expect(isValidCardIdPrefix('LAB')).toBe(true);
    expect(isValidCardIdPrefix('DEV2')).toBe(true);
    expect(isValidCardIdPrefix('A1234567')).toBe(true);
    expect(isValidCardIdPrefix('A')).toBe(false);
    expect(isValidCardIdPrefix('1AB')).toBe(false);
    expect(isValidCardIdPrefix('lab')).toBe(false);
    expect(isValidCardIdPrefix('TOOLONG99')).toBe(false);
    expect(isValidCardIdPrefix('LA-B')).toBe(false);
  });

  it('formats card keys and parses #LAB-42 / LAB- queries', () => {
    expect(formatCardKey('LAB', 42)).toBe('LAB-42');
    expect(formatCardKey(null, 42)).toBeUndefined();
    expect(formatCardKey('LAB', undefined)).toBeUndefined();
    expect(cardKeyOrNumber({ number: 7, cardKey: 'LAB-7' })).toBe('LAB-7');
    expect(cardKeyOrNumber({ number: 7 }, 'DEV')).toBe('DEV-7');
    expect(cardKeyOrNumber({ number: 7 })).toBe('#7');

    expect(parseCardKeyQuery('#LAB-42')).toEqual({ prefix: 'LAB', number: 42 });
    expect(parseCardKeyQuery('lab-0042')).toEqual({ prefix: 'LAB', number: 42 });
    expect(parseCardKeyQuery('#LAB-')).toEqual({ prefix: 'LAB' });
    expect(parseCardKeyQuery('LAB-')).toEqual({ prefix: 'LAB' });
    expect(parseCardKeyQuery('#12')).toBeUndefined();
    expect(parseCardKeyQuery('hello')).toBeUndefined();
  });

  it('matches cards by LAB-42 and LAB- in # autocomplete and view search', () => {
    const cards = [
      createCard({
        id: 'c1',
        containerId: 'b1',
        parentId: '',
        createdBy: 'u1',
        modifiedBy: 'u1',
        type: 'card',
        title: 'Typography Audit',
        fields: { properties: {}, contentOrder: [] },
        createdAt: 1,
        updatedAt: 1,
        number: 1,
        cardKey: 'LAB-1',
      }),
      createCard({
        id: 'c2',
        containerId: 'b1',
        parentId: '',
        createdBy: 'u1',
        modifiedBy: 'u1',
        type: 'card',
        title: 'Spacing Tokens',
        fields: { properties: {}, contentOrder: [] },
        createdAt: 2,
        updatedAt: 2,
        number: 12,
        cardKey: 'LAB-12',
      }),
    ];

    expect(cardsNamed(cards, 'LAB-12').map((c) => c.id)).toEqual(['c2']);
    expect(cardsNamed(cards, 'lab-').map((c) => c.id)).toEqual(['c1', 'c2']);
    expect(searchFilterCards(cards, [], '#LAB-12').map((c) => c.id)).toEqual(['c2']);
    expect(searchFilterCards(cards, [], 'LAB-1').map((c) => c.id)).toEqual(['c1']);
    expect(searchFilterCards(cards, [], 'LAB-').map((c) => c.id)).toEqual(['c1', 'c2']);
  });
});

describe('card template patterns and recurrence validation', () => {
  it('renders {{date}} and {{week}} in the requested IANA timezone', () => {
    // 2026-04-06T00:00:00Z == 2026-04-06 09:00 Asia/Seoul (Monday, 2026-W15)
    const instant = new Date('2026-04-06T00:00:00.000Z');
    expect(
      renderCardTemplateTitle('주간 회의록 {{date}} ({{week}})', '기본', instant, 'Asia/Seoul'),
    ).toBe('주간 회의록 2026-04-06 (2026-W15)');
    expect(renderCardTemplateTitle('', 'Fallback Name', instant, 'UTC')).toBe('Fallback Name');
  });

  it('validates HH:MM times and recurrence bounds', () => {
    expect(isValidRecurrenceTime('09:00')).toBe(true);
    expect(isValidRecurrenceTime('23:59')).toBe(true);
    expect(isValidRecurrenceTime('24:00')).toBe(false);
    expect(isValidRecurrenceTime('9:00')).toBe(false);
    expect(
      isValidTemplateRecurrence({ kind: 'weekly', day: 1, time: '09:00', tz: 'Asia/Seoul' }),
    ).toBe(true);
    expect(
      isValidTemplateRecurrence({ kind: 'weekly', day: 8, time: '09:00', tz: 'Asia/Seoul' }),
    ).toBe(false);
    expect(isValidTemplateRecurrence({ kind: 'monthly', day: 28, time: '09:00', tz: 'UTC' })).toBe(
      true,
    );
    // As the server takes them: the 31st falls on the last day of a shorter month.
    expect(isValidTemplateRecurrence({ kind: 'monthly', day: 31, time: '09:00', tz: 'UTC' })).toBe(
      true,
    );
    expect(isValidTemplateRecurrence({ kind: 'monthly', day: 32, time: '09:00', tz: 'UTC' })).toBe(
      false,
    );
  });

  it('tells a schedule that changed from one sent again as it was', () => {
    const daily = { kind: 'daily', time: '09:00', tz: 'UTC' } as const;
    expect(sameRecurrence(daily, { ...daily })).toBe(true);
    expect(sameRecurrence(daily, { ...daily, time: '09:30' })).toBe(false);
    expect(sameRecurrence(undefined, undefined)).toBe(true);
    expect(sameRecurrence(daily, undefined)).toBe(false);
  });
});

describe('two-way relation pairing', () => {
  const relation = (id: string, paired: Partial<PropertyTemplate> = {}): PropertyTemplate => ({
    id,
    name: 'Epics',
    type: 'relation',
    options: [],
    ...paired,
  });

  it('pairs again the half a pairing turned off left on the target board', () => {
    const issues = {
      ...createBoard(),
      id: 'issues',
      cardProperties: [relation('left-behind', { pairedBoardId: 'epics' })],
    };
    const turnedOff = relation('to-issues', { pairedBoardId: 'issues' });
    expect(reciprocalPropertyId(turnedOff, 'epics', issues, 'Epics')).toBe('left-behind');
    expect(reciprocalPropertyId(turnedOff, 'epics', issues, 'Other')).not.toBe('left-behind');
  });

  it('keeps the half a pair has and makes a new one for another board', () => {
    const issues = { ...createBoard(), id: 'issues', cardProperties: [] };
    const paired = relation('to-issues', { pairedBoardId: 'issues', pairedPropertyId: 'half' });
    expect(reciprocalPropertyId(paired, 'epics', issues, 'Epics')).toBe('half');
    const people = { ...createBoard(), id: 'people', cardProperties: [] };
    expect(reciprocalPropertyId(paired, 'epics', people, 'Epics')).not.toBe('half');
  });
});
