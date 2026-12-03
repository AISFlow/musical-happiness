/**
 * The studio fits its models on the page, in one go, so the work it takes on
 * is bounded: rows × variables × models, each model's cost growing with the
 * square of its width (the QR of its columns). Past the budget it fits
 * nothing and says so (a 100,000-row file with 99 variables in 8 models would
 * hold the tab for a minute); within it, a normal study is as fast as before.
 */
import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import TablePanel from '$lib/features/academic/TablePanel.svelte';
import { exampleCsv } from '$lib/features/academic/data/example.ts';
import { StudioState } from '$lib/features/academic/studio.svelte.ts';
import {
  REGRESSION_WORK_LIMIT,
  regressionWork,
  studioNumbers,
  studioTable,
} from '$lib/features/academic/table-words.ts';
import type { ModelSpec } from '$lib/features/academic/table/regression-table.ts';

afterEach(() => {
  cleanup();
});

let made = 0;
const model = (regressors: number, fixedEffects = 0): ModelSpec => ({
  id: `model-${String((made += 1))}`,
  dependent: 'y',
  regressors: Array.from({ length: regressors }, (_, at) => `x${at}`),
  fixedEffects: Array.from({ length: fixedEffects }, (_, at) => `g${at}`),
});

/**
 * A studio on a dataset that says it has `rows` rows and holds none of them:
 * fitting it is instant, so a fit that should not have run shows as a table.
 */
function studioOf(rows: number, models: ModelSpec[]): StudioState {
  const studio = new StudioState();
  studio.raw = { rows, columns: [] };
  studio.setKind('regression');
  studio.models = models;
  return studio;
}

describe('the work of a set of models', () => {
  it('is the rows times each model’s width (its variables, effects and constant), squared', () => {
    expect(regressionWork(0, [model(3)])).toBe(0);
    expect(regressionWork(1000, [])).toBe(0);
    expect(regressionWork(1000, [model(3)])).toBe(1000 * 4 ** 2);
    expect(regressionWork(1000, [model(3), model(9, 2)])).toBe(1000 * (4 ** 2 + 12 ** 2));
  });
});

describe('the studio before it fits', () => {
  it('fits nothing for 100,000 rows, 99 variables and 8 models, and says it is too large', () => {
    const studio = studioOf(
      100_000,
      Array.from({ length: 8 }, () => model(99)),
    );
    const numbers = studioNumbers(studio);
    expect(numbers).toEqual({ kind: 'too-large' });
    expect(studioTable(studio, numbers)).toBeUndefined();
  });

  it('refuses one model that is wide enough alone, though no more than one is asked', () => {
    expect(studioNumbers(studioOf(100_000, [model(99)]))?.kind).toBe('too-large');
  });

  it('takes work up to the limit and refuses what is past it by one row', () => {
    const rows = Math.floor(REGRESSION_WORK_LIMIT / 4 ** 2);
    expect(studioNumbers(studioOf(rows, [model(3)]))?.kind).toBe('regression');
    expect(studioNumbers(studioOf(rows + 1, [model(3)]))?.kind).toBe('too-large');
  });

  it('fits a normal study as before: the example, with three models and fixed effects', () => {
    const studio = new StudioState();
    expect(studio.load(exampleCsv(), 'example.csv')).toBe(true);
    studio.setKind('regression');
    studio.addModel();
    studio.addModel();
    const first = studio.models[0];
    if (first) first.fixedEffects = ['industry'];
    const numbers = studioNumbers(studio);
    expect(numbers?.kind).toBe('regression');
    expect(studioTable(studio, numbers)?.failed).toEqual([]);
  });

  it('takes a long file of a modest model: 100,000 rows and 24 variables is 62.5 million, well within', () => {
    expect(studioNumbers(studioOf(100_000, [model(24)]))?.kind).toBe('regression');
  });
});

describe('the table tab, over the budget', () => {
  it('says the table is too large, and offers no table, while the models stay to be cut down', () => {
    const studio = studioOf(
      100_000,
      Array.from({ length: 8 }, () => model(99)),
    );
    render(TablePanel, { props: { studio, editor: undefined, onSaid: vi.fn() } });
    const note = screen.getByTestId('academic-reg-too-large');
    expect(note).toHaveAttribute('role', 'alert');
    expect(note.textContent).toMatch(/too large/i);
    expect(screen.queryByTestId('academic-table-actions')).toBeNull();
  });
});
