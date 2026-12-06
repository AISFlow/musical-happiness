/**
 * A rule as the builder edits it: each kind of part starts on a property of the
 * board that fits it, a rule is sent only once every part that needs words or a
 * choice has one, and its summary names the board's properties, options and
 * people, and what a run did, by their names.
 */
import { describe, expect, it } from 'vitest';

import {
  ACTION_TYPES,
  actionOf,
  CONDITION_TYPES,
  conditionOf,
  daysOf,
  effectText,
  kindOf,
  namesOf,
  newRule,
  NOTIFY_MAX,
  ruleReady,
  ruleSummary,
  TRIGGER_TYPES,
  triggerOf,
} from '$lib/features/automations/rule-draft.ts';
import type { PropertyTemplate } from '$lib/logic/wire.ts';
import type { AutomationSettings } from '$lib/state/board-automation-types.ts';

const select = (id: string, options: string[]): PropertyTemplate => ({
  id,
  name: id.toUpperCase(),
  type: 'select',
  options: options.map((option) => ({ id: option, label: `${option} label`, color: 'blue' })),
});

const PROPERTIES: PropertyTemplate[] = [
  { id: 'made', name: 'Made', type: 'createdTime', options: [] },
  { id: 'due', name: 'Due', type: 'date', options: [] },
  select('status', ['todo', 'done']),
  { id: 'owner', name: 'Owner', type: 'person', options: [] },
  { id: 'note', name: 'Note', type: 'text', options: [] },
];

const names = namesOf(PROPERTIES, (id) => (id === 'user-1' ? 'Hana' : 'Unknown'));

describe('a part of a rule as its kind is chosen', () => {
  it('starts on the first property that fits, never one the server keeps', () => {
    expect(triggerOf('propertyChanged', PROPERTIES)).toEqual({
      type: 'propertyChanged',
      propertyId: 'due',
    });
    expect(conditionOf('propertyEquals', PROPERTIES, 'user-1')).toEqual({
      type: 'propertyEquals',
      propertyId: 'status',
      value: 'todo',
    });
    expect(actionOf('moveToColumn', PROPERTIES, 'user-1')).toEqual({
      type: 'moveToColumn',
      propertyId: 'status',
      optionId: 'todo',
    });
    expect(actionOf('setProperty', PROPERTIES, 'user-1')).toEqual({
      type: 'setProperty',
      propertyId: 'due',
      value: { kind: 'today', days: 0 },
    });
    expect(actionOf('addAssignee', PROPERTIES, 'user-1')).toEqual({
      type: 'addAssignee',
      propertyId: 'owner',
      userId: 'user-1',
    });
  });

  it('is a part of every kind the builder offers', () => {
    for (const type of TRIGGER_TYPES) expect(triggerOf(type, PROPERTIES).type).toBe(type);
    for (const type of CONDITION_TYPES) {
      expect(conditionOf(type, PROPERTIES, 'user-1').type).toBe(type);
    }
    for (const type of ACTION_TYPES) expect(actionOf(type, PROPERTIES, 'user-1').type).toBe(type);
    expect(kindOf(ACTION_TYPES, 'addComment')).toBe('addComment');
    expect(kindOf(ACTION_TYPES, 'dropTable')).toBeUndefined();
  });
});

describe('a rule that may be sent', () => {
  const rule = (change: Partial<AutomationSettings>): AutomationSettings => ({
    ...newRule('Asia/Seoul'),
    name: 'Triage',
    ...change,
  });

  it('has a name and an action, each with what it needs', () => {
    expect(newRule('Asia/Seoul').timeZone).toBe('Asia/Seoul');
    expect(ruleReady(rule({ actions: [{ type: 'addComment', text: 'Seen.' }] }))).toBe(true);
    expect(ruleReady(rule({ name: '  ', actions: [{ type: 'addComment', text: 'x' }] }))).toBe(
      false,
    );
    expect(ruleReady(rule({ actions: [] }))).toBe(false);
    expect(ruleReady(rule({ actions: [{ type: 'addComment', text: ' ' }] }))).toBe(false);
    expect(ruleReady(rule({ actions: [{ type: 'notifyUsers', userIds: [] }] }))).toBe(false);
    expect(ruleReady(rule({ actions: [{ type: 'notifyUsers', assignees: true }] }))).toBe(true);
    expect(
      ruleReady(
        rule({
          actions: [
            {
              type: 'notifyUsers',
              userIds: Array.from({ length: NOTIFY_MAX }, (_, i) => `u-${i}`),
            },
          ],
        }),
      ),
    ).toBe(true);
    expect(
      ruleReady(
        rule({
          actions: [
            {
              type: 'notifyUsers',
              userIds: Array.from({ length: NOTIFY_MAX + 1 }, (_, i) => `u-${i}`),
            },
          ],
        }),
      ),
    ).toBe(false);
    expect(
      ruleReady(rule({ actions: [{ type: 'moveToColumn', propertyId: 'status', optionId: '' }] })),
    ).toBe(false);
    expect(
      ruleReady(
        rule({
          trigger: { type: 'propertyChanged', propertyId: '' },
          actions: [{ type: 'addComment', text: 'x' }],
        }),
      ),
    ).toBe(false);
  });
});

describe('the summary of a rule', () => {
  it('names what it names', () => {
    const summary = ruleSummary(
      {
        ...newRule('UTC'),
        name: 'Done',
        trigger: { type: 'propertyChanged', propertyId: 'status', to: 'done' },
        conditions: [{ type: 'assigneeIncludes', userId: 'user-1' }, { type: 'isTopLevel' }],
        actions: [
          { type: 'moveToColumn', propertyId: 'status', optionId: 'todo' },
          { type: 'addComment', text: 'Reopened' },
        ],
      },
      names,
    );
    expect(summary.when).toContain('STATUS');
    expect(summary.when).toContain('done label');
    expect(summary.if).toContain('Hana');
    expect(summary.if.split(' · ')).toHaveLength(2);
    expect(summary.then).toContain('todo label');
    expect(summary.then).toContain('“Reopened”');
  });

  it('says what a run did by name', () => {
    const said = effectText(
      { type: 'set', propertyId: 'owner', before: null, after: 'user-1' },
      names,
    );
    expect(said).toContain('Owner');
    expect(said).toContain('Hana');
    expect(
      effectText({ type: 'set', propertyId: 'status', before: 'todo', after: 'done' }, names),
    ).toContain('todo label');
    expect(effectText({ type: 'notified', userIds: ['a', 'b'] }, names)).toContain('2');
    expect(effectText({ type: 'notified', userIds: ['a'] }, names)).toBe('People notified: 1');
  });

  it('names the person property of assigneeIncludes and formats empty arrays, checkboxes, and dates', () => {
    const context = { locale: 'en-US', timeZone: 'UTC', hourCycle: 'h23' as const };
    const rich = namesOf(
      [...PROPERTIES, { id: 'flag', name: 'Flag', type: 'checkbox', options: [] }],
      (id) => (id === 'user-1' ? 'Hana' : 'Unknown'),
      context,
    );
    const summary = ruleSummary(
      {
        ...newRule('UTC'),
        name: 'Targeted',
        conditions: [{ type: 'assigneeIncludes', propertyId: 'owner', userId: 'user-1' }],
        actions: [{ type: 'addComment', text: 'Hi' }],
      },
      rich,
    );
    expect(summary.if).toContain('Owner');
    expect(summary.if).toContain('Hana');
    expect(rich.value('status', [])).toBe('(empty)');
    expect(rich.value('flag', true)).toBe('Checked');
    expect(rich.value('flag', 'false')).toBe('Not checked');
    expect(rich.value('due', { from: Date.UTC(2026, 5, 10, 9, 30) })).toContain('09:30');
  });
});

describe('the days after today', () => {
  it('are a whole number the server takes, written as one', () => {
    expect(['-3', '0', '5', ' 12 ', '-3650', '3650'].map(daysOf)).toEqual([
      -3, 0, 5, 12, -3650, 3650,
    ]);
    expect(['', '-', '3.5', '1e3', '3651', '-3651', 'five'].map(daysOf)).toEqual(
      Array.from({ length: 7 }, () => undefined),
    );
  });

  it('that are no such number keep the rule from being sent', () => {
    const rule = (days: number | undefined): AutomationSettings => ({
      ...newRule('UTC'),
      name: 'Due',
      actions: [
        {
          type: 'setProperty',
          propertyId: 'due',
          value: days === undefined ? { kind: 'today' } : { kind: 'today', days },
        },
      ],
    });
    expect(ruleReady(rule(-3))).toBe(true);
    expect(ruleReady(rule(undefined))).toBe(true);
    expect(ruleReady(rule(Number.NaN))).toBe(false);
    expect(ruleReady(rule(3651))).toBe(false);
  });
});

describe('a value compared with or set', () => {
  const done: PropertyTemplate = { id: 'done', name: 'Done', type: 'checkbox', options: [] };

  it('starts as one its select shows: checked, for a checkbox', () => {
    expect(conditionOf('propertyEquals', [done], 'user-1')).toEqual({
      type: 'propertyEquals',
      propertyId: 'done',
      value: 'true',
    });
    expect(actionOf('setProperty', [done], 'user-1')).toEqual({
      type: 'setProperty',
      propertyId: 'done',
      value: { kind: 'text', text: 'true' },
    });
  });

  it('that is none keeps the rule from being sent, as does a condition without its choice', () => {
    const ruleWith = (rule: Partial<AutomationSettings>): AutomationSettings => ({
      ...newRule('UTC'),
      name: 'Check',
      actions: [{ type: 'addComment', text: 'Seen.' }],
      ...rule,
    });
    expect(
      ruleReady(
        ruleWith({ conditions: [{ type: 'propertyEquals', propertyId: 'done', value: 'true' }] }),
      ),
    ).toBe(true);
    for (const condition of [
      { type: 'propertyEquals', propertyId: 'done', value: '' },
      { type: 'propertyEquals', propertyId: '', value: 'todo' },
      { type: 'propertyEmpty', propertyId: '' },
      { type: 'assigneeIncludes', userId: '' },
    ] as const) {
      expect(ruleReady(ruleWith({ conditions: [condition] })), condition.type).toBe(false);
    }
    expect(
      ruleReady(
        ruleWith({
          actions: [
            { type: 'setProperty', propertyId: 'status', value: { kind: 'option', optionId: '' } },
          ],
        }),
      ),
    ).toBe(false);
  });
});
