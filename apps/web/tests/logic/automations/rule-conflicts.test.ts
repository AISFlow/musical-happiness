/**
 * What of a board's rules is worth a second look (`rule-conflicts.ts`), as the
 * server runs them: a rule's own write sets off no other rule, the actions of a
 * rule and then the rules themselves run in order, and what is written last
 * stays. What is said is by name, in words that hold.
 */
import { describe, expect, it } from 'vitest';

import { noticeText } from '$lib/features/automations/notice-texts.ts';
import {
  draftNotices,
  ruleNotices,
  type ReadRule,
} from '$lib/features/automations/rule-conflicts.ts';
import type { PropertyTemplate, PropertyType } from '$lib/logic/wire.ts';
import type {
  AutomationAction,
  AutomationCondition,
  AutomationTrigger,
} from '$lib/state/board-automation-types.ts';

const property = (id: string, type: PropertyType): PropertyTemplate => ({
  ...{ id, type, name: id.toUpperCase() },
  options: ['a', 'b'].map((option) => ({ id: option, label: option, color: 'blue' })),
});
const PROPERTIES = [
  property('status', 'select'),
  property('phase', 'select'),
  property('tags', 'multiSelect'),
  property('flag', 'checkbox'),
  property('due', 'date'),
  property('team', 'multiPerson'),
];

const changed = (propertyId: string, to?: string): AutomationTrigger => ({
  ...{ type: 'propertyChanged', propertyId },
  ...(to === undefined ? {} : { to }),
});
const set = (propertyId: string, optionId = 'a'): AutomationAction => ({
  ...{ type: 'setProperty', propertyId, value: { kind: 'option', optionId } },
});
const move = (propertyId: string, optionId = 'a'): AutomationAction => ({
  ...{ type: 'moveToColumn', propertyId, optionId },
});
const clear = (propertyId: string): AutomationAction => ({ type: 'clearProperty', propertyId });
const CREATED: AutomationTrigger = { type: 'cardCreated' };

function rule(
  id: string,
  trigger: AutomationTrigger,
  actions: AutomationAction[],
  more: Partial<ReadRule> = {},
): ReadRule {
  return { id, name: id, enabled: true, paused: null, trigger, conditions: [], actions, ...more };
}
const found = (...rules: ReadRule[]): string[] =>
  ruleNotices(rules, PROPERTIES).map(
    ({ kind, ruleIds, propertyIds }) => `${kind} ${ruleIds.join('>')} ${propertyIds.join('+')}`,
  );

describe('a rule that waits for what another writes', () => {
  it('is found by the property, whatever action writes it', () => {
    const waits = rule('B', changed('status'), [clear('due')]);
    for (const action of [set('status'), move('status'), clear('status')]) {
      expect(found(rule('A', CREATED, [action]), waits)).toEqual(['chain A>B status']);
      // From the first that writes to the one that waits, whichever is first in the list.
      expect(found(waits, rule('A', CREATED, [action]))).toEqual(['chain A>B status']);
    }
  });

  it('is found only where the value written is the one waited for', () => {
    const writes = rule('A', CREATED, [set('status', 'a')]);
    expect(found(writes, rule('B', changed('status', 'a'), []))).toHaveLength(1);
    expect(found(writes, rule('B', changed('status', 'b'), []))).toEqual([]);
    // A cleared checkbox is an unchecked one.
    const unticks = rule('A', CREATED, [clear('flag')]);
    expect(found(unticks, rule('B', changed('flag', 'false'), []))).toHaveLength(1);
    expect(found(unticks, rule('B', changed('flag', 'true'), []))).toEqual([]);
  });

  it('is one finding of a cycle where each waits for the other', () => {
    const there = rule('A', changed('status'), [set('phase')]);
    const back = rule('B', changed('phase'), [move('status')]);
    expect(found(there, back)).toEqual(['cycle A>B phase+status']);
  });

  it('is none where a rule waits for its own write, or either does not run', () => {
    const waits = rule('B', changed('status'), [set('phase')]);
    expect(found(rule('A', changed('status'), [move('status')]))).toEqual([]);
    expect(found(rule('A', CREATED, [set('status')], { enabled: false }), waits)).toEqual([]);
    expect(found(rule('A', CREATED, [set('status')], { paused: 'staleSettings' }), waits)).toEqual(
      [],
    );
  });
});

describe('a rule that contradicts itself', () => {
  it('sets and clears a property, or sets it twice to different values, even when off', () => {
    const off = { enabled: false };
    expect(found(rule('A', CREATED, [set('status'), clear('status')], off))).toHaveLength(1);
    expect(ruleNotices([rule('A', CREATED, [clear('due'), dueIn(1)])], PROPERTIES)).toEqual([
      { kind: 'contradiction', ruleIds: ['A'], propertyIds: ['due'], how: 'cleared' },
    ]);
    expect(ruleNotices([rule('A', CREATED, [dueIn(0), dueIn(3)])], PROPERTIES)).toEqual([
      { kind: 'contradiction', ruleIds: ['A'], propertyIds: ['due'], how: 'twice' },
    ]);
  });

  it('does not where nothing is lost', () => {
    const person = (userId: string): AutomationAction => ({
      ...{ type: 'addAssignee', propertyId: 'team', userId },
    });
    for (const actions of [
      [set('status', 'a'), move('status', 'a')],
      // Several values are held side by side; cleared first, they start over.
      [set('tags', 'a'), set('tags', 'b')],
      [clear('tags'), set('tags', 'a')],
      [person('u1'), person('u2')],
      // Not chosen yet.
      [set('', 'a'), set('', 'b')],
    ]) {
      expect(found(rule('A', CREATED, actions))).toEqual([]);
    }
    expect(found(rule('A', CREATED, [set('tags', 'a'), clear('tags')]))).toHaveLength(1);
  });
});

/** Sets "due" to the day `days` after today. */
function dueIn(days: number): AutomationAction {
  return { type: 'setProperty', propertyId: 'due', value: { kind: 'today', days } };
}

describe('two rules set off alike', () => {
  const overlap = (some: AutomationCondition[], others: AutomationCondition[]): string[] =>
    found(
      rule('A', CREATED, [set('status', 'a')], { conditions: some }),
      rule('B', { type: 'cardCreated', from: 'anywhere' }, [move('status', 'b'), set('phase')], {
        conditions: others,
      }),
    );

  it('overlap in the properties both write', () => {
    expect(overlap([], [])).toEqual(['overlap A>B status']);
    expect(
      found(rule('A', changed('due'), [set('tags')]), rule('B', changed('due'), [set('tags')])),
    ).toEqual([]);
    expect(
      found(rule('A', CREATED, [set('phase')]), rule('B', changed('due'), [set('phase')])),
    ).toEqual([]);
  });

  it('do not where no card meets the conditions of both', () => {
    const equals = (propertyId: string, value: string): AutomationCondition => ({
      ...{ type: 'propertyEquals', propertyId, value },
    });
    expect(overlap([{ type: 'isChild' }], [{ type: 'isTopLevel' }])).toEqual([]);
    expect(overlap([equals('phase', 'a')], [equals('phase', 'b')])).toEqual([]);
    expect(
      overlap([equals('phase', 'a')], [{ type: 'propertyEmpty', propertyId: 'phase' }]),
    ).toEqual([]);
    // A card may hold both tags, and an empty checkbox is an unchecked one.
    expect(overlap([equals('tags', 'a')], [equals('tags', 'b')])).toHaveLength(1);
    expect(
      overlap([equals('flag', 'false')], [{ type: 'propertyEmpty', propertyId: 'flag' }]),
    ).toHaveLength(1);
  });
});

it('reads a rule being written among the others, a new one as the last to run', () => {
  const others = [
    rule('A', CREATED, [set('status', 'a')]),
    rule('B', changed('phase'), [set('status'), clear('status')]),
  ];
  const { id: _, paused: __, ...draft } = rule('', CREATED, [move('status', 'b')]);
  const settings = { ...draft, timeZone: 'UTC' };
  // Only what the draft is part of: the contradiction of B is none of its own.
  expect(draftNotices(settings, undefined, others, PROPERTIES)).toEqual([
    { kind: 'overlap', ruleIds: ['A', ''], propertyIds: ['status'] },
  ]);
  // In the place of the rule it changes: with A gone from the list, nothing overlaps.
  expect(draftNotices(settings, 'A', others, PROPERTIES)).toEqual([]);
});

it('says each finding by name, and never that rules set each other off', () => {
  const names = { rule: (id: string) => `Rule ${id}`, property: (id: string) => id.toUpperCase() };
  const said = ruleNotices(
    [
      rule('A', changed('status'), [set('phase')]),
      rule('B', changed('phase'), [set('status'), clear('status')]),
    ],
    PROPERTIES,
  ).map((notice) => noticeText(notice, names));
  expect(said).toEqual([
    '“Rule B” both sets and clears “STATUS”. Only the last of these stays.',
    '“Rule A” → “Rule B” → “Rule A”: each changes what the other waits for (PHASE, STATUS). A rule’s own change sets off no other rule, so they do not loop, and neither runs after the other.',
  ]);
});
