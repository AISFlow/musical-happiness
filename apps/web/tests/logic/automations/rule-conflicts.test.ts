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
  property('owner', 'person'),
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
const add = (propertyId: string, userId: string) =>
  ({ type: 'addAssignee', propertyId, userId }) as const;
const remove = (propertyId: string, userId: string) =>
  ({ type: 'removeAssignee', propertyId, userId }) as const;
const CREATED: AutomationTrigger = { type: 'cardCreated' };

function rule(
  id: string,
  trigger: AutomationTrigger,
  actions: AutomationAction[],
  more: Partial<ReadRule> = {},
): ReadRule {
  const state = { enabled: true, paused: null, timeZone: 'UTC' };
  return { id, name: id, ...state, trigger, conditions: [], actions, ...more };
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
    // Of two values one after the other, the last is what the card is left with.
    const twice = rule('A', CREATED, [set('status', 'a'), set('status', 'b')]);
    expect(found(twice, rule('B', changed('status', 'a'), []))).toEqual(['contradiction A status']);
    expect(found(twice, rule('B', changed('status', 'b'), []))).toContain('chain A>B status');
    // A cleared checkbox is an unchecked one.
    const unticks = rule('A', CREATED, [clear('flag')]);
    expect(found(unticks, rule('B', changed('flag', 'false'), []))).toHaveLength(1);
    expect(found(unticks, rule('B', changed('flag', 'true'), []))).toEqual([]);
  });

  it('is found by whom it assigns or takes away, of the person property waited for or any', () => {
    const chained = (action: AutomationAction, trigger: AutomationTrigger): string[] =>
      found(rule('A', CREATED, [action]), rule('B', trigger, []));
    for (const propertyId of ['owner', null]) {
      const assigned = { type: 'assigned', propertyId } as const;
      const unassigned = { type: 'unassigned', propertyId } as const;
      expect(chained(add('owner', 'u1'), assigned)).toEqual(['chain A>B owner']);
      expect(chained(remove('owner', 'u1'), unassigned)).toEqual(['chain A>B owner']);
      expect(chained(clear('owner'), unassigned)).toEqual(['chain A>B owner']);
      expect(chained(add('owner', 'u1'), unassigned)).toEqual(['chain A>B owner']);
      expect(chained(clear('owner'), assigned)).toEqual([]);
      expect(chained(clear('status'), unassigned)).toEqual([]);
      expect(chained(add('team', 'u1'), unassigned)).toEqual([]);
    }
    expect(chained(add('team', 'u1'), { type: 'assigned', propertyId: 'owner' })).toEqual([]);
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

  it('adds a person and takes the same one away, or everyone', () => {
    for (const propertyId of ['owner', 'team']) {
      const how = (...actions: AutomationAction[]) =>
        ruleNotices([rule('A', CREATED, [add(propertyId, 'u1'), ...actions])], PROPERTIES);
      expect(how(remove(propertyId, 'u1'))).toMatchObject([{ how: 'taken' }]);
      expect(how(clear(propertyId))).toMatchObject([{ how: 'cleared' }]);
      expect(how(remove(propertyId, 'u2'))).toEqual([]);
    }
  });

  it('does not where nothing is lost', () => {
    for (const actions of [
      [set('status', 'a'), move('status', 'a')],
      // Several values are held side by side; cleared first, they start over.
      [set('tags', 'a'), set('tags', 'b')],
      [clear('tags'), set('tags', 'a')],
      [add('team', 'u1'), add('team', 'u2')],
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

const assignedTo = (propertyId?: string): AutomationTrigger => ({
  type: 'assigned',
  ...(propertyId && { propertyId }),
});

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
  });

  it('are those one thing may set off, what a trigger leaves open being any', () => {
    const anyone = { type: 'assigned' } as const;
    const owner = { type: 'assigned', propertyId: 'owner' } as const;
    const both = (one: AutomationTrigger, other: AutomationTrigger): boolean =>
      found(rule('A', one, [set('phase', 'a')]), rule('B', other, [set('phase', 'b')])).length > 0;
    for (const [one, other, may] of [
      [CREATED, { type: 'cardCreated', from: 'form' }, true],
      [changed('status'), changed('status', 'a'), true],
      [changed('status', 'a'), changed('status', 'b'), false],
      // One write may add both tags, or change two properties.
      [changed('tags', 'a'), changed('tags', 'b'), true],
      [changed('status', 'a'), changed('phase', 'b'), true],
      [anyone, owner, true],
      [{ ...owner, propertyId: 'team' }, owner, true],
      [owner, { type: 'unassigned', propertyId: 'team' }, true],
      // One write that puts another person in the place of someone does both, of several too.
      [anyone, { type: 'unassigned' }, true],
      [{ ...owner, propertyId: 'team' }, { type: 'unassigned' }, true],
      [changed('owner'), owner, true],
      [changed('team'), { type: 'unassigned' }, true],
      [changed('team'), owner, true],
      [changed('status'), anyone, true],
      // Nobody is ever assigned by a property that holds no people.
      [changed('status'), { ...owner, propertyId: 'status' }, false],
      [{ type: 'commentAdded' }, anyone, false],
      [{ type: 'commentAdded' }, { type: 'commentAdded' }, true],
      [CREATED, anyone, true],
      [CREATED, { type: 'unassigned' }, false],
      [CREATED, changed('due'), false],
    ] satisfies [AutomationTrigger, AutomationTrigger, boolean][]) {
      expect([one, other, both(one, other)]).toEqual([one, other, may]);
      expect(both(other, one)).toBe(may);
    }
  });

  it('do not where the second leaves what the first did', () => {
    const two = (one: AutomationAction, other: AutomationAction, timeZone = 'UTC'): string[] =>
      found(rule('A', CREATED, [one]), rule('B', CREATED, [other], { timeZone }));
    expect(two(set('status', 'a'), move('status', 'a'))).toEqual([]);
    expect(two(add('owner', 'u1'), remove('owner', 'u2'))).toEqual([]);
    expect(two(add('owner', 'u1'), remove('owner', 'u1'))).toEqual(['overlap A>B owner']);
    expect(two(add('team', 'u1'), clear('team'))).toEqual(['overlap A>B team']);
    // Today is not the same day everywhere.
    expect(two(dueIn(1), dueIn(1))).toEqual([]);
    expect(two(dueIn(1), dueIn(1), 'Asia/Seoul')).toEqual(['overlap A>B due']);
  });

  it('do not where no card meets the conditions of both', () => {
    const equals = (propertyId: string, value: string): AutomationCondition => ({
      ...{ type: 'propertyEquals', propertyId, value },
    });
    const empty = (propertyId: string) => ({ type: 'propertyEmpty', propertyId }) as const;
    expect(overlap([{ type: 'isChild' }], [{ type: 'isTopLevel' }])).toEqual([]);
    // Nor where one of the two never runs.
    expect(overlap([{ type: 'isChild' }, { type: 'isTopLevel' }], [])).toEqual([]);
    const ada = { type: 'assigneeIncludes', propertyId: 'owner', userId: 'ada' } as const;
    expect(overlap([empty('owner')], [ada])).toEqual([]);
    expect(overlap([empty('phase')], [equals('phase', 'false')])).toEqual([]);
    expect(overlap([equals('phase', 'a')], [equals('phase', 'b')])).toEqual([]);
    // What a trigger says of the card counts as well: who was assigned is there.
    const [nobody, owned, anyone] = [empty('owner'), assignedTo('owner'), assignedTo()];
    const both = (other: AutomationTrigger) =>
      found(
        rule('A', CREATED, [set('phase', 'a')], { conditions: [nobody] }),
        rule('B', other, [set('phase', 'b')]),
      );
    expect(both(owned)).toEqual([]);
    expect(both(anyone)).toHaveLength(1);
    // A card may hold both tags, and an empty checkbox is an unchecked one.
    expect(overlap([equals('tags', 'a')], [equals('tags', 'b')])).toHaveLength(1);
    expect(overlap([equals('flag', 'false')], [empty('flag')])).toHaveLength(1);
  });
});

it('reads a rule being written among the others, a new one as the last to run', () => {
  const others = [
    rule('A', CREATED, [set('status', 'a')]),
    rule('B', changed('phase'), [set('status'), clear('status')]),
  ];
  const { id: _, paused: __, ...draft } = rule('', CREATED, [move('status', 'b')]);
  // Only what the draft is part of: the contradiction of B is none of its own.
  expect(draftNotices(draft, undefined, others, PROPERTIES)).toEqual([
    { kind: 'overlap', ruleIds: ['A', ''], propertyIds: ['status'], ordered: true },
  ]);
  // In the place of the rule it changes: with A gone from the list, nothing overlaps.
  expect(draftNotices(draft, 'A', others, PROPERTIES)).toEqual([]);
});

it('says each finding by name, and of what sets a rule off just what holds', () => {
  const names = { rule: (id: string) => `Rule ${id}`, property: (id: string) => id.toUpperCase() };
  const said = (...rules: ReadRule[]): string[] =>
    ruleNotices(rules, PROPERTIES).map((notice) => noticeText(notice, names));
  // One change of the status sets off both, and B runs right after A: not that it never does.
  const [there, waits] = [changed('status'), rule('B', changed('status'), [set('phase')])];
  expect(said(rule('A', there, [move('status', 'b')]), waits)).toEqual([
    '“Rule A” changes “STATUS”, which “Rule B” waits for. What a rule writes sets off no other rule, so what “Rule A” writes does not itself set off “Rule B”.',
  ]);
  const due = (id: string, timeZone: string, optionId: string): ReadRule =>
    rule(id, { type: 'dueReached' }, [set('status', optionId)], { timeZone });
  expect(said(due('A', 'UTC', 'a'), due('B', 'UTC', 'b'))[0]).toContain('what “Rule B” writes');
  expect(said(due('A', 'UTC', 'a'), due('B', 'Asia/Seoul', 'b'))).toEqual([
    '“Rule A” and “Rule B” run when a card is due, each in its own time zone, and write the same property (STATUS). Where both run on a card, what the later one writes stays.',
  ]);
  const back = rule('B', changed('phase'), [set('status'), clear('status')]);
  expect(said(rule('A', there, [set('phase')]), back)).toEqual([
    '“Rule B” both sets and clears “STATUS”. Only the last of these stays.',
    '“Rule A” → “Rule B” → “Rule A”: each changes what the other waits for (PHASE, STATUS). What each rule writes sets off no other rule, so they do not loop.',
  ]);
});
