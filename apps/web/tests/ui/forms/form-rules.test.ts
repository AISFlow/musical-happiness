/**
 * The rules a question of an intake form is shown by, as its board's admin sets
 * them: none, one, or several taken together all or any; what each kind of
 * question can be asked; and the settings as the editor opens them once a
 * question or an option a rule names is gone.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { prunedSettings } from '$lib/features/forms/form-settings.ts';
import FormRulesEditor from '$lib/features/forms/FormRulesEditor.svelte';
import type { Shown, ShownBy } from '$lib/logic/intake-form.ts';
import type { PropertyTemplate } from '$lib/logic/wire.ts';
import type { BoardFormSettings, FormField } from '$lib/state/board-form-types.ts';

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

describe('the rules as the editor opens them', () => {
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
    const [, , always] = prunedSettings(stale, [KIND, property('tags', 'text'), NOTES]).fields;
    expect(always).toEqual(field('notes'));
  });
});
