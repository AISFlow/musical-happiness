/**
 * A rule as a sentence (`rule-summary.ts`), in English and in Korean: every
 * kind of part said as what the server does with it, the actions in their
 * order, and what is not chosen or gone from the board said to be so.
 */
import { afterEach, describe, expect, it } from 'vitest';

import { ruleSentence, type RuleParts } from '$lib/features/automations/rule-summary.ts';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import type { PropertyTemplate, PropertyType } from '$lib/logic/wire.ts';
import type {
  AutomationAction,
  AutomationCondition,
  AutomationTrigger,
} from '$lib/state/board-automation-types.ts';

const property = (
  id: string,
  name: string,
  type: PropertyType,
  options: string[] = [],
): PropertyTemplate => ({
  id,
  name,
  type,
  options: options.map((label) => ({ id: label.toLowerCase(), label, color: 'blue' })),
});

const PROPERTIES = [
  property('status', 'Status', 'select', ['Todo', 'Done']),
  property('tags', 'Tags', 'multiSelect', ['UI', 'API']),
  property('owner', 'Owner', 'person'),
  property('helpers', 'Helpers', 'multiPerson'),
  property('on', 'Completed', 'date'),
  property('paid', 'Paid', 'checkbox'),
  property('note', 'Note', 'text'),
];
const PEOPLE: Record<string, string> = { u1: 'Hana', u2: 'Duri', u3: 'Sena', u4: 'Nari', u5: 'Bo' };

const said = (rule: Partial<RuleParts>, locale = 'en'): string =>
  ruleSentence(
    {
      trigger: { type: 'cardCreated' },
      conditions: [],
      actions: [{ type: 'clearProperty', propertyId: 'note' }],
      ...rule,
    },
    { properties: PROPERTIES, personName: (id) => PEOPLE[id] ?? 'Unknown user', locale },
  );
const doing = (...actions: AutomationAction[]): string =>
  said({ actions }).replace('When a card is created, ', '');

afterEach(() => {
  void setLocale('en', { reload: false });
});

describe('a rule as a sentence', () => {
  it('says when, for which cards, and what in its order', () => {
    const rule: RuleParts = {
      trigger: { type: 'propertyChanged', propertyId: 'status', to: 'done' },
      conditions: [{ type: 'isTopLevel' }, { type: 'propertyEmpty', propertyId: 'on' }],
      actions: [
        { type: 'setProperty', propertyId: 'on', value: { kind: 'today', days: 0 } },
        { type: 'notifyUsers', userIds: ['u1'], assignees: true },
      ],
    };
    expect(said(rule)).toBe(
      'When “Status” changes to “Done”, if it is a top-level card and “Completed” is empty, ' +
        "set “Completed” to today, then notify Hana and the card's assignees.",
    );
    void setLocale('ko', { reload: false });
    expect(said(rule, 'ko')).toBe(
      '‘Status’ 속성이 ‘Done’ 값으로 바뀌면, 최상위에 있는, ‘Completed’ 속성이 비어 있는 카드일 때만 ' +
        '‘Completed’ 속성을 오늘 날짜로 설정합니다. 이어서 Hana 및 카드 담당자에게 알립니다.',
    );
  });

  it.each<[AutomationTrigger, string]>([
    [{ type: 'cardCreated', from: 'form' }, 'When a card comes in through an intake form'],
    [{ type: 'propertyChanged', propertyId: 'note', to: null }, 'When “Note” changes'],
    [
      { type: 'propertyChanged', propertyId: 'paid', to: 'true' },
      'When “Paid” changes to “Checked”',
    ],
    // Of a property of several options, one is added to those the card has.
    [{ type: 'propertyChanged', propertyId: 'tags', to: 'ui' }, 'When “UI” is added to “Tags”'],
    [{ type: 'propertyChanged', propertyId: 'tags', to: null }, 'When “Tags” changes'],
    [{ type: 'assigned', propertyId: null }, 'When someone is assigned'],
    [{ type: 'assigned', propertyId: 'owner' }, 'When someone is assigned in “Owner”'],
    [{ type: 'unassigned' }, 'When someone is unassigned'],
    [{ type: 'unassigned', propertyId: 'owner' }, 'When someone is unassigned in “Owner”'],
    [{ type: 'dueReached' }, 'When the due date is reached'],
    [{ type: 'commentAdded' }, 'When a comment is added'],
  ])('says what fires it: %j', (trigger, clause) => {
    expect(said({ trigger })).toBe(`${clause}, clear “Note”.`);
  });

  it('says an option added in Korean as well', () => {
    void setLocale('ko', { reload: false });
    expect(said({ trigger: { type: 'propertyChanged', propertyId: 'tags', to: 'ui' } }, 'ko')).toBe(
      '‘Tags’ 속성에 ‘UI’ 값이 추가되면 ‘Note’ 속성을 비웁니다.',
    );
  });

  it.each<[AutomationCondition, string]>([
    [{ type: 'propertyEquals', propertyId: 'status', value: 'todo' }, '“Status” is “Todo”'],
    [{ type: 'propertyEquals', propertyId: 'tags', value: 'ui' }, '“Tags” has “UI”'],
    [{ type: 'propertyNotEmpty', propertyId: 'note' }, '“Note” is not empty'],
    [{ type: 'assigneeIncludes', userId: 'u1' }, 'Hana is an assignee'],
    [{ type: 'assigneeIncludes', propertyId: 'owner', userId: 'u1' }, '“Owner” includes Hana'],
    [{ type: 'isChild' }, 'it is a sub-card'],
  ])('says which cards: %j', (condition, clause) => {
    expect(said({ conditions: [condition] })).toBe(
      `When a card is created, if ${clause}, clear “Note”.`,
    );
  });

  it.each<[AutomationAction, string]>([
    [
      { type: 'moveToColumn', propertyId: 'status', optionId: 'done' },
      'move it to “Done” in “Status”',
    ],
    [
      { type: 'setProperty', propertyId: 'status', value: { kind: 'option', optionId: 'done' } },
      'set “Status” to “Done”',
    ],
    // The server keeps the options and the people a property of several holds, and adds to them.
    [
      { type: 'setProperty', propertyId: 'tags', value: { kind: 'option', optionId: 'api' } },
      'add “API” to “Tags”',
    ],
    [{ type: 'addAssignee', propertyId: 'helpers', userId: 'u1' }, 'add Hana to “Helpers”'],
    [{ type: 'addAssignee', propertyId: 'owner', userId: 'u1' }, 'set “Owner” to Hana'],
    [{ type: 'removeAssignee', propertyId: 'owner', userId: 'u1' }, 'remove Hana from “Owner”'],
    [
      { type: 'setProperty', propertyId: 'on', value: { kind: 'now' } },
      'set “Completed” to the current time',
    ],
    [
      { type: 'setProperty', propertyId: 'on', value: { kind: 'today', days: 1 } },
      'set “Completed” to 1 day after today',
    ],
    [
      { type: 'setProperty', propertyId: 'on', value: { kind: 'today', days: -3 } },
      'set “Completed” to 3 days before today',
    ],
    [
      { type: 'setProperty', propertyId: 'paid', value: { kind: 'text', text: 'true' } },
      'check “Paid”',
    ],
    [
      { type: 'setProperty', propertyId: 'paid', value: { kind: 'text', text: 'false' } },
      'uncheck “Paid”',
    ],
    [
      { type: 'setProperty', propertyId: 'note', value: { kind: 'text', text: '' } },
      'clear “Note”',
    ],
    [{ type: 'addComment', text: ' Closed.\nThanks ' }, 'comment “Closed. Thanks”'],
  ])('says what it does: %j', (action, clause) => {
    expect(doing(action)).toBe(`${clause}.`);
  });

  it('names a few people and counts the others', () => {
    const tell = (...userIds: string[]) => doing({ type: 'notifyUsers', userIds });
    expect(tell('u1', 'u2', 'u3', 'u4')).toBe('notify Hana, Duri, Sena, and Nari.');
    expect(tell('u1', 'u2', 'u3', 'u4', 'u5')).toBe('notify Hana, Duri, Sena, and 2 others.');
  });

  it('says what is not chosen yet and what is gone, never an identifier', () => {
    expect(said({ trigger: { type: 'propertyChanged', propertyId: '' } })).toContain(
      'When “(not set yet)” changes',
    );
    expect(doing({ type: 'addComment', text: ' ' })).toBe('comment “(not set yet)”.');
    expect(doing({ type: 'notifyUsers', userIds: [] })).toBe('notify (not set yet).');
    expect(doing({ type: 'addAssignee', propertyId: 'owner', userId: '' })).toBe(
      'set “Owner” to (not set yet).',
    );
    // A days field holding what is no number yet.
    expect(
      doing({ type: 'setProperty', propertyId: 'on', value: { kind: 'today', days: Number.NaN } }),
    ).toBe('set “Completed” to “(not set yet)”.');
    expect(doing({ type: 'moveToColumn', propertyId: 'status', optionId: 'deleted' })).toBe(
      'move it to “(no longer on the board)” in “Status”.',
    );
    expect(doing({ type: 'clearProperty', propertyId: 'deleted' })).toBe(
      'clear “(no longer on the board)”.',
    );
  });

  it('never shows the identifier of an option whose property is gone', () => {
    const GONE = '“(no longer on the board)”';
    const ID = '0193f0c2-option';
    for (const propertyId of ['deleted', 'on']) {
      // “Completed” is a date: an option it once had is as gone as that of a property deleted.
      const property = propertyId === 'on' ? '“Completed”' : GONE;
      expect(said({ trigger: { type: 'propertyChanged', propertyId, to: ID } })).toBe(
        `When ${property} changes to ${GONE}, clear “Note”.`,
      );
      expect(said({ conditions: [{ type: 'propertyEquals', propertyId, value: ID }] })).toBe(
        `When a card is created, if ${property} is ${GONE}, clear “Note”.`,
      );
      expect(
        doing({ type: 'setProperty', propertyId, value: { kind: 'option', optionId: ID } }),
      ).toBe(`set ${property} to ${GONE}.`);
      expect(doing({ type: 'moveToColumn', propertyId, optionId: ID })).toBe(
        `move it to ${GONE} in ${property}.`,
      );
    }
    // A property of text holds no option, whatever the rule says it sets.
    expect(
      doing({ type: 'setProperty', propertyId: 'note', value: { kind: 'option', optionId: ID } }),
    ).toBe(`set “Note” to ${GONE}.`);
  });

  it('says a value is not chosen yet where there is none, of a property gone or not chosen', () => {
    const UNSET = '“(not set yet)”';
    for (const propertyId of ['status', 'deleted', '']) {
      const text = doing({
        type: 'setProperty',
        propertyId,
        value: { kind: 'option', optionId: '' },
      });
      expect(text, propertyId).toContain(` to ${UNSET}.`);
      expect(
        said({ conditions: [{ type: 'propertyEquals', propertyId, value: ' ' }] }),
        propertyId,
      ).toContain(` is ${UNSET}, `);
    }
    expect(doing({ type: 'moveToColumn', propertyId: '', optionId: 'done' })).toBe(
      `move it to ${UNSET} in ${UNSET}.`,
    );
  });

  it('cuts a long comment, never inside a character', () => {
    const family = '👨‍👩‍👧';
    const text = doing({ type: 'addComment', text: family.repeat(100) });
    expect(text).toBe(`comment “${family.repeat(80)}…”.`);
  });
});
