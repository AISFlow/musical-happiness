/**
 * The rules a question of an intake form is shown by, as its board's admin sets
 * them: none, one, or several taken together all or any; what each kind of
 * question can be asked; and the settings as the editor opens and sends them
 * once a question or an option a rule names is gone, as the server settles them
 * (`contracts/form-condition-vectors.json`).
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { prunedSettings, sentSettings } from '$lib/features/forms/form-settings.ts';
import FormEditorSheet from '$lib/features/forms/FormEditorSheet.svelte';
import FormRulesEditor from '$lib/features/forms/FormRulesEditor.svelte';
import {
  rulesOf,
  shownFields,
  type Answers,
  type Condition,
  type Shown,
  type ShownBy,
} from '$lib/logic/intake-form.ts';
import type { Container, PropertyTemplate } from '$lib/logic/wire.ts';
import type { BoardForm, BoardFormSettings, FormField } from '$lib/state/board-form-types.ts';

afterEach(() => {
  cleanup();
});

const property = (
  id: string,
  type: PropertyTemplate['type'],
  options: string[] = [],
): PropertyTemplate => ({
  id,
  name: id,
  type,
  options: options.map((option) => ({ id: option, label: option.toUpperCase(), color: 'blue' })),
});

const KIND = property('kind', 'select', ['bug', 'idea']);
const TAGS = property('tags', 'multiSelect', ['x', 'y']);
const URGENT = property('urgent', 'checkbox');
const NOTES = property('notes', 'text');
const EARLIER = [KIND, TAGS, URGENT, NOTES].map((one) => ({ label: one.name, property: one }));

/** The editor over what the question says, each change shown as the sheet would show it. */
function edited(shown: Shown, earlier = EARLIER) {
  const onChange = vi.fn<(next: ShownBy) => void>();
  const { rerender } = render(FormRulesEditor, { shown, earlier, onChange });
  return async (act: () => Promise<unknown>): Promise<ShownBy> => {
    onChange.mockClear();
    await act();
    expect(onChange).toHaveBeenCalledOnce();
    const next = onChange.mock.calls[0]?.[0];
    if (!next) throw new Error('nothing changed');
    await rerender({ shown: next, earlier, onChange });
    return next;
  };
}

const pick = (testId: string, value: string, at = 0) => {
  const select = screen.getAllByTestId(testId)[at];
  if (!select) throw new Error(`no ${testId} at ${String(at)}`);
  return fireEvent.change(select, { target: { value } });
};
const optionsOf = (testId: string, at = 0): string[] =>
  [...(screen.getAllByTestId<HTMLSelectElement>(testId)[at]?.options ?? [])].map(
    (option) => option.text,
  );

describe('the rules a question is shown by', () => {
  it('are none until one is added, on the nearest question no rule asks of', async () => {
    const after = edited({});
    expect(screen.getByTestId('form-rules-none')).toHaveTextContent('Always');
    const add = () => fireEvent.click(screen.getByTestId('form-rule-add'));
    expect(await after(add)).toEqual({
      showWhen: { propertyId: 'notes', equalsOptionId: '', operator: 'isNotEmpty' },
    });
    expect(screen.queryByTestId('form-rules-none')).toBeNull();
    expect(screen.queryByTestId('form-rule-mode')).toBeNull();
    expect(await after(add)).toEqual({
      conditions: [
        { propertyId: 'notes', equalsOptionId: '', operator: 'isNotEmpty' },
        { propertyId: 'urgent', equalsOptionId: 'true' },
      ],
    });
    expect(await after(() => pick('form-rule-mode', 'any'))).toHaveProperty('conditionMode', 'any');
    const left = await after(() => {
      const [remove] = screen.getAllByTestId('form-rule-remove');
      if (!remove) throw new Error('no rule to remove');
      return fireEvent.click(remove);
    });
    expect(left).toEqual({ showWhen: { propertyId: 'urgent', equalsOptionId: 'true' } });
  });

  it('ask of each kind of question what its answer can be', async () => {
    const after = edited({ showWhen: { propertyId: 'kind', equalsOptionId: 'idea' } });
    expect(optionsOf('form-rule-operator')).toEqual([
      'is',
      'is not',
      'is answered',
      'is not answered',
    ]);
    expect(screen.getByTestId('form-rule-value')).toHaveValue('idea');
    // The value stays while the operator compares, and goes where it does not.
    expect(await after(() => pick('form-rule-operator', 'notEquals'))).toEqual({
      showWhen: { propertyId: 'kind', equalsOptionId: 'idea', operator: 'notEquals' },
    });
    expect(await after(() => pick('form-rule-operator', 'isEmpty'))).toEqual({
      showWhen: { propertyId: 'kind', equalsOptionId: '', operator: 'isEmpty' },
    });
    expect(screen.queryByTestId('form-rule-value')).toBeNull();
    expect(await after(() => pick('form-rule-question', 'tags'))).toEqual({
      showWhen: { propertyId: 'tags', equalsOptionId: 'x', operator: 'includes' },
    });
    expect(optionsOf('form-rule-operator')).toEqual(['includes', 'is answered', 'is not answered']);
    expect(await after(() => pick('form-rule-value', 'y'))).toEqual({
      showWhen: { propertyId: 'tags', equalsOptionId: 'y', operator: 'includes' },
    });
    await after(() => pick('form-rule-question', 'urgent'));
    expect(optionsOf('form-rule-operator')).toEqual(['is', 'is not']);
    expect(optionsOf('form-rule-value')).toEqual(['checked', 'not checked']);
  });

  it('are five at most, and compare a choice without options with nothing', async () => {
    const rule = { propertyId: 'kind', equalsOptionId: 'bug' };
    edited({ conditions: [rule, rule, rule, rule, rule] });
    expect(screen.queryByTestId('form-rule-add')).toBeNull();
    cleanup();
    const bare = property('bare', 'select');
    const after = edited({}, [{ label: 'Bare', property: bare }]);
    expect(await after(() => fireEvent.click(screen.getByTestId('form-rule-add')))).toEqual({
      showWhen: { propertyId: 'bare', equalsOptionId: '', operator: 'isNotEmpty' },
    });
  });
});

const field = (propertyId: string, shown: Shown = {}): FormField => ({
  propertyId,
  label: '',
  helpText: '',
  required: false,
  ...(shown as Partial<FormField>),
});
const settings = (fields: FormField[]): BoardFormSettings => ({
  title: 'Report',
  description: '',
  enabled: true,
  submitLabel: '',
  thankYouMessage: '',
  titleFieldLabel: '',
  fields,
  defaultProperties: {},
  consentRequired: false,
  consentText: '',
});

describe('the rules as the editor opens them', () => {
  it('lose the ones that name what is gone, and keep the others', () => {
    const live = { propertyId: 'tags', equalsOptionId: 'x', operator: 'includes' as const };
    const stale = settings([
      field('kind'),
      field('tags'),
      field('notes', {
        conditionMode: 'any',
        conditions: [
          { propertyId: 'kind', equalsOptionId: 'gone' },
          live,
          { propertyId: 'went', equalsOptionId: '', operator: 'isEmpty' },
          { propertyId: 'kind', equalsOptionId: '', operator: 'includes' },
        ],
      }),
    ]);
    const [, , notes] = prunedSettings(stale, [KIND, TAGS, NOTES]).fields;
    expect(notes).toEqual(field('notes', { showWhen: live }));
    // With no rule left that an answer could meet, it is not shown to everyone instead.
    const without = [KIND, property('tags', 'text'), NOTES];
    expect(prunedSettings(stale, without).fields[2]).toBe(stale.fields[2]);
    expect(sentSettings(stale, without).fields.map((one) => one.propertyId)).toEqual([
      'kind',
      'tags',
    ]);
  });
});

describe('the rules as they are sent once the board changed, as the server settles them', () => {
  const { properties, changes } = JSON.parse(
    readFileSync(
      path.resolve(import.meta.dirname, '../../../../../contracts/form-condition-vectors.json'),
      'utf8',
    ),
  ) as {
    properties: { id: string; type: PropertyTemplate['type']; options: string[] }[];
    changes: {
      name: string;
      options: string[];
      properties: string[];
      fields: (Shown & { propertyId: string })[];
      left: { propertyId: string; rules: Condition[] }[];
      answered: { answers: Answers; shown: string[] }[];
    }[];
  };

  it.each(changes)('$name', (change) => {
    const board = properties
      .filter(({ id }) => !change.properties.includes(id))
      .map(({ id, type, options }) =>
        property(
          id,
          type,
          options.filter((option) => !change.options.includes(option)),
        ),
      );
    const stored = settings(
      change.fields.map(({ propertyId, ...shown }) => field(propertyId, shown)),
    );
    const sent = sentSettings(stored, board).fields;
    expect(sent.map((one) => ({ propertyId: one.propertyId, rules: rulesOf(one) }))).toEqual(
      change.left,
    );
    // Opened first, as the editor does, it is sent alike.
    expect(sentSettings(prunedSettings(stored, board), board).fields).toEqual(sent);
    const typed = sent.map((one) => ({
      ...one,
      type: board.find(({ id }) => id === one.propertyId)?.type ?? 'text',
    }));
    for (const { answers, shown } of change.answered) {
      expect([...shownFields(typed, answers)]).toEqual(shown);
    }
  });
});

describe('a form whose title alone is changed once an option went', () => {
  const BUG = { propertyId: 'kind', equalsOptionId: 'bug' };
  const NOT_BUG = { ...BUG, operator: 'notEquals' as const };
  const IF_URGENT = { propertyId: 'urgent', equalsOptionId: 'true' };
  /** The board without `bug`. */
  const BOARD = [property('kind', 'select', ['idea']), URGENT, NOTES];

  /** The editor of a form that asks `fields`, and what it sends once its title is changed. */
  function opened(fields: FormField[]) {
    const onSave = vi.fn<(sent: BoardFormSettings) => Promise<void>>(() => Promise.resolve());
    const form = { ...settings(fields), id: 'form-1' } as unknown as BoardForm;
    const board = { id: 'board-1', cardProperties: BOARD } as unknown as Container;
    render(FormEditorSheet, { open: true, form, board, onSave });
    return async (): Promise<FormField[]> => {
      await fireEvent.input(await screen.findByTestId('form-editor-title'), {
        target: { value: 'Another title' },
      });
      await fireEvent.click(screen.getByTestId('form-editor-save'));
      await waitFor(() => {
        expect(onSave).toHaveBeenCalledOnce();
      });
      const sent = onSave.mock.calls[0]?.[0];
      expect(sent?.title).toBe('Another title');
      return sent?.fields ?? [];
    };
  }

  it('asks nobody what waited on all of its rules, one of which nothing meets', async () => {
    const steps = { ...field('notes', { conditions: [BUG, IF_URGENT] }), required: true };
    const save = opened([field('kind'), field('urgent'), steps]);
    expect(await screen.findByTestId('form-question-unreachable')).toHaveTextContent(
      'No answer can show this question any more',
    );
    expect(screen.getAllByTestId('form-rule-value')[0]).toHaveDisplayValue(
      'No longer on the board',
    );
    expect((await save()).map((one) => one.propertyId)).toEqual(['kind', 'urgent']);
  });

  it('keeps such a question whose rule its admin mends', async () => {
    const steps = field('notes', { conditions: [BUG, IF_URGENT] });
    const save = opened([field('kind'), field('urgent'), steps]);
    await screen.findByTestId('form-question-unreachable');
    await pick('form-rule-value', 'idea');
    expect(screen.queryByTestId('form-question-unreachable')).toBeNull();
    expect(rulesOf((await save())[2] ?? {})).toEqual([
      { propertyId: 'kind', equalsOptionId: 'idea' },
      IF_URGENT,
    ]);
  });

  it('asks as before what any of its rules shows, the shown question it waits on among them', async () => {
    const steps = field('notes', { conditionMode: 'any', conditions: [BUG, NOT_BUG] });
    const save = opened([field('urgent'), field('kind', { showWhen: IF_URGENT }), steps]);
    await screen.findByTestId('form-editor-title');
    expect(screen.queryByTestId('form-question-unreachable')).toBeNull();
    const sent = await save();
    expect(rulesOf(sent[2] ?? {})).toEqual([NOT_BUG]);
  });
});
