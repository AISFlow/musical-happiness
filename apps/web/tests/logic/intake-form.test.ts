/**
 * What an intake form shows and sends: a question waits for earlier answers, by
 * the rules the server reads the same way (`contracts/form-condition-vectors.json`,
 * which its tests run too), a hidden one sends nothing, blanks send nothing, and
 * moving a question takes away a rule that would wait for a later one.
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { describe, expect, test } from 'vitest';

import {
  conditionCandidates,
  isAskedType,
  isBlank,
  keepingRules,
  movedField,
  operatorsOf,
  rulesOf,
  shownBy,
  shownFields,
  submittedValues,
  type Answer,
  type Condition,
  type ConditionalField,
} from '$lib/logic/intake-form.ts';
import type { PropertyType } from '$lib/logic/wire.ts';

const VECTORS = JSON.parse(
  readFileSync(
    path.resolve(import.meta.dirname, '../../../../contracts/form-condition-vectors.json'),
    'utf8',
  ),
) as {
  properties: { id: string; type: PropertyType }[];
  cases: {
    name: string;
    fields: Omit<ConditionalField, 'type'>[];
    answers: Record<string, Answer>;
    shown: string[];
    sent: Record<string, unknown>;
  }[];
};

describe('the rules, as the server reads them', () => {
  const typeOf = new Map(VECTORS.properties.map(({ id, type }) => [id, type]));

  test.each(VECTORS.cases)('$name', ({ fields, answers, shown, sent }) => {
    const typed = fields.map((field) => {
      const type = typeOf.get(field.propertyId);
      if (!type) throw new Error(`no property ${field.propertyId}`);
      return { ...field, type };
    });
    expect([...shownFields(typed, answers)]).toEqual(shown);
    expect(submittedValues(typed, answers)).toEqual(sent);
  });
});

const FIELDS: ConditionalField[] = [
  { propertyId: 'kind', type: 'select' },
  { propertyId: 'steps', type: 'text', showWhen: { propertyId: 'kind', equalsOptionId: 'bug' } },
  { propertyId: 'urgent', type: 'checkbox' },
  { propertyId: 'mail', type: 'email', showWhen: { propertyId: 'urgent', equalsOptionId: 'true' } },
  {
    propertyId: 'calm',
    type: 'text',
    showWhen: { propertyId: 'urgent', equalsOptionId: 'false' },
  },
  { propertyId: 'when', type: 'date' },
  { propertyId: 'tags', type: 'multiSelect' },
];

test('a question is shown while the earlier one it waits for has its answer', () => {
  expect([...shownFields(FIELDS, {})]).toEqual(['kind', 'urgent', 'calm', 'when', 'tags']);
  expect([...shownFields(FIELDS, { kind: 'bug', urgent: 'true' })]).toEqual([
    'kind',
    'steps',
    'urgent',
    'mail',
    'when',
    'tags',
  ]);
});

test('a condition on a later or hidden question shows nothing', () => {
  const later: ConditionalField[] = [
    { propertyId: 'steps', type: 'text', showWhen: { propertyId: 'kind', equalsOptionId: 'bug' } },
    { propertyId: 'kind', type: 'select' },
  ];
  expect([...shownFields(later, { kind: 'bug' })]).toEqual(['kind']);
  const chained: ConditionalField[] = [
    { propertyId: 'kind', type: 'select' },
    {
      propertyId: 'urgent',
      type: 'checkbox',
      showWhen: { propertyId: 'kind', equalsOptionId: 'bug' },
    },
    {
      propertyId: 'mail',
      type: 'email',
      showWhen: { propertyId: 'urgent', equalsOptionId: 'true' },
    },
  ];
  expect([...shownFields(chained, { kind: 'idea', urgent: 'true' })]).toEqual(['kind']);
});

test('only what is shown and says something is sent, as a card keeps it', () => {
  const values = submittedValues(FIELDS, {
    kind: 'idea',
    steps: 'hidden now',
    urgent: 'false',
    calm: '  fine  ',
    when: '2026-12-04',
    tags: ['x', 'x', 'y'],
  });
  expect(values).toEqual({
    kind: 'idea',
    calm: '  fine  ',
    when: { from: '2026-12-04' },
    tags: ['x', 'y'],
  });
});

test('blanks say nothing', () => {
  expect(isBlank('text', '   ')).toBe(true);
  expect(isBlank('checkbox', 'false')).toBe(true);
  expect(isBlank('multiSelect', [])).toBe(true);
  expect(isBlank('select', 'bug')).toBe(false);
  expect(isAskedType('person')).toBe(false);
  expect(isAskedType('phone')).toBe(true);
});

test('a question waits only for an earlier one, of whose answer something can be asked', () => {
  expect(conditionCandidates(FIELDS, 4).map((field) => field.propertyId)).toEqual([
    'kind',
    'steps',
    'urgent',
    'mail',
  ]);
  expect(conditionCandidates(FIELDS, 0)).toEqual([]);
  expect(operatorsOf('person')).toEqual([]);
  expect(operatorsOf('checkbox')).not.toContain('isEmpty');
  expect(operatorsOf('multiSelect')).not.toContain('equals');
});

test('one rule is said as it was before there were several, and a mode only of several', () => {
  const [bug, urgent]: Condition[] = [
    { propertyId: 'kind', equalsOptionId: 'bug' },
    { propertyId: 'urgent', equalsOptionId: 'true' },
  ];
  if (!bug || !urgent) throw new Error('two rules');
  expect(shownBy([], 'any')).toEqual({});
  expect(shownBy([bug], 'any')).toEqual({ showWhen: bug });
  expect(shownBy([bug, urgent], 'any')).toEqual({
    conditions: [bug, urgent],
    conditionMode: 'any',
  });
  expect(shownBy([bug, urgent], 'all')).toEqual({ conditions: [bug, urgent] });
  const both = { showWhen: bug, conditions: [urgent] };
  expect(rulesOf(both)).toEqual([bug, urgent]);
  expect(keepingRules(both, () => true)).toBe(both);
  expect(keepingRules(both, (rule) => rule === urgent)).toEqual({ showWhen: urgent });
});

test('moving a question above the one it waits for takes its condition away', () => {
  const moved = movedField(FIELDS, 1, 0);
  expect(moved.map((field) => field.propertyId).slice(0, 2)).toEqual(['steps', 'kind']);
  expect(moved[0]?.showWhen).toBeUndefined();
  expect(moved[3]?.showWhen).toEqual({ propertyId: 'urgent', equalsOptionId: 'true' });
});

test('moving a question keeps the rules on questions that are still before it', () => {
  const several: ConditionalField[] = [
    { propertyId: 'kind', type: 'select' },
    { propertyId: 'urgent', type: 'checkbox' },
    {
      propertyId: 'steps',
      type: 'text',
      conditionMode: 'any',
      conditions: [
        { propertyId: 'kind', equalsOptionId: 'bug' },
        { propertyId: 'urgent', equalsOptionId: 'true' },
      ],
    },
  ];
  const [, steps] = movedField(several, 2, 1);
  expect(steps).toEqual({
    propertyId: 'steps',
    type: 'text',
    showWhen: { propertyId: 'kind', equalsOptionId: 'bug' },
  });
});

test('moving a question keeps a rule on one the form no longer asks, which shows it to nobody', () => {
  const waiting: ConditionalField[] = [
    { propertyId: 'urgent', type: 'checkbox' },
    { propertyId: 'tags', type: 'multiSelect' },
    { propertyId: 'steps', type: 'text', showWhen: { propertyId: 'went', equalsOptionId: 'x' } },
  ];
  expect(movedField(waiting, 1, 0)[2]).toBe(waiting[2]);
});

test('white space the server passes over says nothing here either', () => {
  expect(isBlank('text', '\u0085\u00a0\u3000')).toBe(true);
  expect(isBlank('text', '\u200b')).toBe(false);
  expect(isBlank('text', '\ufeff')).toBe(false);
});
