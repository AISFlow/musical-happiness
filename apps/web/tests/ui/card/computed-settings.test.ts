/**
 * Settings for computed (`formula`, `rollup`) and deadline (`date`) properties:
 * rollup aggregate switches drop incompatible date properties, `min`/`max`
 * include `createdTime`/`updatedTime`, existing formulas can be cleared back to
 * empty, and refused saves keep the panel open with an inline error.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ComputedSettings from '$lib/features/card/ComputedSettings.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { BackendError } from '$lib/state/backend.ts';
import type { Computed, FormulaError, FormulaErrorKind } from '$lib/state/computed-types.ts';

import { openFirstBoard } from '../../state/support.ts';

afterEach(() => {
  cleanup();
  void setLocale('en', { reload: false });
});

async function setupBoard() {
  const made = await openFirstBoard();
  await made.board.changeBoard((current) => ({
    ...current,
    cardProperties: [
      ...current.cardProperties,
      { id: 'est', name: 'Estimate', type: 'number', options: [] },
      { id: 'due', name: 'Due', type: 'date', options: [] },
      { id: 'created', name: 'Created', type: 'createdTime', options: [] },
      { id: 'updated', name: 'Updated', type: 'updatedTime', options: [] },
      { id: 'calc', name: 'Calc', type: 'formula', options: [], formula: 'prop("Estimate") * 2' },
      {
        id: 'roll',
        name: 'Roll',
        type: 'rollup',
        options: [],
        rollup: { source: 'subCards', aggregate: 'min', propertyId: 'due' },
      },
    ],
  }));
  const template = (id: string) => {
    const found = made.board.board?.cardProperties.find((p) => p.id === id);
    if (!found) throw new Error(`missing property ${id}`);
    return found;
  };
  return { ...made, template };
}

describe('ComputedSettings', () => {
  it('offers createdTime/updatedTime for min/max and clears incompatible date property when switching to sum', async () => {
    const { board, template } = await setupBoard();
    const onDone = vi.fn();
    render(ComputedSettings, { board, template: template('roll'), onDone });

    const propertySelect = screen.getByTestId('rollup-property');
    expect(propertySelect).toHaveTextContent('Due');
    expect(propertySelect).toHaveTextContent('Created');
    expect(propertySelect).toHaveTextContent('Updated');
    expect(screen.getByTestId('rollup-save')).not.toBeDisabled();

    await fireEvent.change(screen.getByTestId('rollup-aggregate'), { target: { value: 'sum' } });
    expect(screen.getByTestId<HTMLSelectElement>('rollup-property').value).toBe('');
    expect(screen.getByTestId('rollup-save')).toBeDisabled();
  });

  it('gathers linked cards by a relation, and offers what the linked board stores', async () => {
    const { board, template } = await setupBoard();
    const own = board.board;
    if (!own) throw new Error('no board');
    const stored = { id: 'made', name: 'Made there', type: 'createdTime' as const, options: [] };
    const total = { id: 'total', name: 'Total there', type: 'formula' as const, options: [] };
    const linked = { ...own, id: 'linked', cardProperties: [stored, total] };
    board.workspace.containers = [...board.workspace.containers, linked];
    await board.changeBoard((current) => ({
      ...current,
      cardProperties: [
        ...current.cardProperties,
        { id: 'rel', name: 'Tasks', type: 'relation', options: [], pairedBoardId: linked.id },
      ],
    }));
    render(ComputedSettings, { board, template: template('roll'), onDone: vi.fn() });
    const choose = (id: string, value: string) =>
      fireEvent.change(screen.getByTestId(`rollup-${id}`), { target: { value } });

    await choose('source', 'relation');
    expect(screen.getByTestId<HTMLSelectElement>('rollup-relation').value).toBe('rel');
    await choose('aggregate', 'max');
    expect(screen.getByTestId('rollup-save')).toBeDisabled();
    expect(screen.getByTestId('rollup-property').textContent.trim()).toBe('Made there');
    await choose('property', stored.id);
    await fireEvent.click(screen.getByTestId('rollup-save'));
    await waitFor(() => {
      expect(template('roll').rollup).toEqual({
        source: 'relation',
        aggregate: 'max',
        propertyId: stored.id,
        relationPropertyId: 'rel',
      });
    });
  });

  it('writes a formula by its chips, and shows it on up to three cards or where it is wrong', async () => {
    const { board, backend, template } = await setupBoard();
    const told: { error?: FormulaError } = {};
    const values = Object.fromEntries(
      board.cards.slice(0, 4).map(({ id }) => [id, { type: 'number' as const, value: 7 }]),
    );
    const preview = vi.fn<Computed['preview']>(() =>
      Promise.resolve(told.error ? { values: {}, ...told } : { values, valueType: 'number' }),
    );
    Object.assign(backend, {
      computed: () => Promise.resolve({ values: () => Promise.resolve({}), preview }),
    });
    render(ComputedSettings, { board, template: template('calc'), onDone: vi.fn() });
    const field = screen.getByTestId<HTMLTextAreaElement>('formula-text');
    const chip = (name: string) => screen.getByRole('button', { name });

    await fireEvent.click(chip(m.formula_preset_countdown()));
    expect(field.value).toMatch(/^daysUntil\(prop\(".+"\)\)$/);
    field.setSelectionRange(0, field.value.length);
    await fireEvent.click(chip('round'));
    expect(field.value).toMatch(/^round\(daysUntil\(.+\), 1\)$/);
    const samples = await screen.findByTestId('formula-samples');
    expect(samples.querySelectorAll('li')).toHaveLength(3);

    // In another time zone the days are others: the text is tried again as it stands.
    const tried = preview.mock.calls.length;
    board.workspace.settings = { ...board.workspace.settings, timeZone: 'Pacific/Kiritimati' };
    await waitFor(() => {
      expect(preview.mock.calls.slice(tried).map(([, , text]) => text)).toEqual([field.value]);
    });

    told.error = { kind: 'unknownFunction', at: 4 };
    await fireEvent.input(field, { target: { value: '1 + wat(2)' } });
    const place = await screen.findByTestId('formula-error-place');
    expect(place.querySelector('mark')).toHaveTextContent('w');
    await fireEvent.click(place);
    await waitFor(() => {
      expect([field.selectionStart, field.selectionEnd]).toEqual([4, 5]);
    });
    expect(screen.queryByTestId('formula-samples')).toBeNull();
  });

  it('allows clearing an existing formula back to empty', async () => {
    const { board, template } = await setupBoard();
    const onDone = vi.fn();
    render(ComputedSettings, { board, template: template('calc'), onDone });

    await fireEvent.input(screen.getByTestId('formula-text'), { target: { value: '' } });
    const save = screen.getByTestId('formula-save');
    expect(save).not.toBeDisabled();
    await fireEvent.click(save);
    await waitFor(() => {
      expect(onDone).toHaveBeenCalledOnce();
    });
    expect(template('calc').formula).toBeUndefined();
  });

  it('keeps the settings open and shows an inline error when saving fails', async () => {
    const { board, backend, template } = await setupBoard();
    const onDone = vi.fn();
    render(ComputedSettings, { board, template: template('due'), onDone });

    backend.failNext('patchContainer', new BackendError(403));
    await fireEvent.click(screen.getByTestId('deadline-mode-aoe'));
    await waitFor(() => {
      expect(screen.getByTestId('computed-save-error').textContent.trim()).toBe(
        m.app_problem_save(),
      );
    });
    expect(onDone).not.toHaveBeenCalled();
  });

  it('surfaces reasonLine inline for board-problem and thrown BackendError without leaking stale earlier problems', async () => {
    const { board, backend, template } = await setupBoard();
    const onDone = vi.fn();

    // Seed an earlier unrelated save problem so we verify stale errors never leak.
    board.workspace.report('save', new BackendError(409, { reason: 'version_conflict' }));

    const first = render(ComputedSettings, { board, template: template('due'), onDone });
    // Generic refusal without a mapped reason must fall back to app_problem_save, not stale version_conflict.
    backend.failNext('patchContainer', new BackendError(400));
    await fireEvent.click(screen.getByTestId('deadline-mode-utc'));
    await waitFor(() => {
      expect(screen.getByTestId('computed-save-error').textContent.trim()).toBe(
        m.app_problem_save(),
      );
    });
    expect(onDone).not.toHaveBeenCalled();

    // Mapped reason captured via board.changeBoard -> workspace.problems surfaces reasonLine inline.
    backend.failNext(
      'patchContainer',
      new BackendError(422, { reason: 'too_many_computed_properties' }),
    );
    await fireEvent.click(screen.getByTestId('deadline-mode-aoe'));
    await waitFor(() => {
      expect(screen.getByTestId('computed-save-error').textContent.trim()).toBe(
        m.problem_too_many_computed_properties(),
      );
    });
    first.unmount();

    // Direct thrown BackendError from changeBoard also resolves via reasonLine.
    vi.spyOn(board, 'changeBoard').mockRejectedValueOnce(
      new BackendError(403, { reason: 'plan_limit' }),
    );
    render(ComputedSettings, { board, template: template('due'), onDone });
    await fireEvent.click(screen.getByTestId('deadline-mode-aoe'));
    await waitFor(() => {
      expect(screen.getByTestId('computed-save-error').textContent.trim()).toBe(m.problem_plan());
    });
    expect(onDone).not.toHaveBeenCalled();
  });

  it('attributes errors strictly to its own mutation so a concurrent unrelated save problem cannot leak', async () => {
    const { board, backend, template } = await setupBoard();
    const onDone = vi.fn();
    render(ComputedSettings, { board, template: template('due'), onDone });

    let rejectPatch!: (reason?: unknown) => void;
    vi.spyOn(backend, 'patchContainer').mockImplementationOnce(
      () =>
        new Promise((_resolve, reject) => {
          rejectPatch = reject;
        }),
    );

    await fireEvent.click(screen.getByTestId('deadline-mode-utc'));

    // Land an unrelated save problem right after ComputedSettings' 400 is reported
    // so it is the newest save problem in workspace.problems when changeBoard resolves.
    const originalReport = board.workspace.report.bind(board.workspace);
    const reportSpy = vi.spyOn(board.workspace, 'report').mockImplementation((action, error) => {
      originalReport(action, error);
      if (action === 'save' && error instanceof BackendError && error.status === 400) {
        reportSpy.mockRestore();
        originalReport('save', new BackendError(409, { reason: 'version_conflict' }));
      }
    });

    // ComputedSettings' own mutation fails with an unmapped 400.
    rejectPatch(new BackendError(400));

    await waitFor(() => {
      expect(screen.getByTestId('computed-save-error').textContent.trim()).toBe(
        m.app_problem_save(),
      );
    });
    expect(board.workspace.problems.at(-1)?.error).toMatchObject({
      status: 409,
      reason: 'version_conflict',
    });
    expect(screen.getByTestId('computed-save-error').textContent).not.toContain(
      m.problem_version_conflict(),
    );
    expect(onDone).not.toHaveBeenCalled();
  });

  it('words every formula error kind in both languages, with no server prose fallback', async () => {
    const { board, backend, template } = await setupBoard();
    let error: FormulaError = { kind: 'typeMismatch', at: 18, expected: 'number', found: 'text' };
    const computed: Computed = {
      values: () => Promise.resolve({}),
      preview: () => Promise.resolve({ values: {}, error }),
    };
    Object.assign(backend, { computed: () => Promise.resolve(computed) });
    const exact: [FormulaError, 'en' | 'ko', string][] = [
      [error, 'en', 'Here a number is expected, not text (at character 19)'],
      [error, 'ko', '이 자리에는 숫자 값이 와야 합니다(지금은 텍스트) (19번째 글자)'],
      [
        { kind: 'typeMismatch', at: 3, found: 'bool' },
        'en',
        'Here true or false does not fit (at character 4)',
      ],
      [
        { kind: 'typeMismatch', at: 3, found: 'bool' },
        'ko',
        '이 자리에는 참 또는 거짓 값을 쓸 수 없습니다 (4번째 글자)',
      ],
      [
        { kind: 'cycle', at: 0 },
        'en',
        'Formulas would read each other in a circle (at character 1)',
      ],
      [{ kind: 'cycle', at: 0 }, 'ko', '수식들이 서로를 돌아가며 읽게 됩니다 (1번째 글자)'],
      [
        { kind: 'futureKind' as FormulaErrorKind, at: 0 },
        'en',
        'The formula could not be checked. (at character 1)',
      ],
      [
        {
          kind: 'typeMismatch',
          at: 0,
          expected: 'futureType' as FormulaError['expected'],
          found: 'text',
        },
        'en',
        'Here text does not fit (at character 1)',
      ],
    ];
    for (const [told, locale, words] of exact) {
      error = told;
      await setLocale(locale, { reload: false });
      render(ComputedSettings, { board, template: template('calc'), onDone: vi.fn() });
      await waitFor(() => {
        expect(screen.getByTestId('formula-preview').textContent.trim()).toBe(words);
      });
      cleanup();
    }

    const everyKind: FormulaErrorKind[] = [
      'tooLong',
      'syntax',
      'tooDeep',
      'tooManyNodes',
      'unknownFunction',
      'arity',
      'unknownProperty',
      'ambiguousProperty',
      'unsupportedProperty',
      'typeMismatch',
      'cycle',
    ];
    const hangul = /[가-힣]/;
    for (const kind of everyKind) {
      error = { kind, at: 2 };
      await setLocale('en', { reload: false });
      render(ComputedSettings, { board, template: template('calc'), onDone: vi.fn() });
      let english = '';
      await waitFor(() => {
        english = screen.getByTestId('formula-preview').textContent.trim();
        expect(english).toContain('3');
      });
      cleanup();

      await setLocale('ko', { reload: false });
      render(ComputedSettings, { board, template: template('calc'), onDone: vi.fn() });
      let korean = '';
      await waitFor(() => {
        korean = screen.getByTestId('formula-preview').textContent.trim();
        expect(korean).toContain('3');
      });
      cleanup();

      expect(english, kind).not.toMatch(hangul);
      expect(korean, kind).toMatch(hangul);
    }
  }, 30_000);
});
