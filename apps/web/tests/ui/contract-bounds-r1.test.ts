/**
 * Component regression tests for Wave 31 W1 R1 review fixes:
 * - FsrsSourcePicker exponent & max-bound page parsing
 * - ExpenseDrawer & TripSettingsDrawer amount max and currency pattern guards
 * - ProductStatsTab immediate privacy description rendering using contract-bounds fallback
 * - KeyResultFormDialog start/target value min/max bounds
 * - RelationPairingConfig code-point length guard on Apply
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { CONTAINERS, FSRS, GOALS, PRODUCT_STATS } from '$lib/api/contract-bounds.ts';
import RelationPairingConfig from '$lib/features/card/RelationPairingConfig.svelte';
import FsrsSourcePicker from '$lib/features/fsrs/FsrsSourcePicker.svelte';
import KeyResultFormDialog from '$lib/features/goals/KeyResultFormDialog.svelte';
import ProductStatsTab from '$lib/features/operator-admin/ProductStatsTab.svelte';
import ExpenseDrawer from '$lib/features/trip/ExpenseDrawer.svelte';
import TripSettingsDrawer from '$lib/features/trip/TripSettingsDrawer.svelte';
import type { TripShown } from '$lib/features/trip/trip-format.ts';
import type { PropertyTemplate } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import type { FsrsSourceAnchor } from '$lib/state/fsrs-types.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import type { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';
import type { TripStore } from '$lib/state/trip.svelte.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(cleanup);

function makeTripEdit() {
  const add = vi.fn(async () => undefined);
  const patch = vi.fn(async () => undefined);
  const remove = vi.fn(async () => undefined);
  const putSettings = vi.fn(async () => undefined);
  const edit = {
    snapshot: undefined,
    add,
    patch,
    remove,
    putSettings,
  } as unknown as TripStore;
  return { edit, add, patch, remove, putSettings };
}

describe('FsrsSourcePicker page number parsing and bounds', () => {
  it('parses scientific notation as its integer value and clears out-of-range or fractional pages', async () => {
    const { world, readerId } = seedWorld([]);
    const backend = new MemoryBackend(world, readerId);
    const workspace = new Workspace({ backend, locale: () => 'en-US' });
    const changes: (FsrsSourceAnchor | null)[] = [];
    const source: FsrsSourceAnchor = {
      kind: 'paper',
      containerId: null,
      targetId: 'paper-1',
      pageNumber: null,
      sectionAnchor: '',
      quote: '',
    };

    render(FsrsSourcePicker, {
      props: {
        workspace,
        source,
        onChange: (next: FsrsSourceAnchor | null) => {
          changes.push(next);
        },
      },
    });

    const pageInput = screen.getByTestId<HTMLInputElement>('fsrs-source-page-input');
    expect(pageInput.min).toBe(String(FSRS.sourcePageMin));
    expect(pageInput.max).toBe(String(FSRS.sourcePageMax));

    await fireEvent.input(pageInput, { target: { value: '1e4' } });
    expect(changes.at(-1)?.pageNumber).toBe(10_000);

    for (const invalid of ['0', String(FSRS.sourcePageMax + 1), '1e6', '1.5', '']) {
      await fireEvent.input(pageInput, { target: { value: invalid } });
      expect(changes.at(-1)?.pageNumber, `input "${invalid}"`).toBeNull();
    }
  });
});

describe('Trip expense and settings drawers reject over-max amounts and invalid currencies', () => {
  it('rejects 10000000000000.01 USD and US1 currency in ExpenseDrawer before submission', async () => {
    const { edit, add } = makeTripEdit();
    render(ExpenseDrawer, {
      props: {
        open: true,
        expense: undefined,
        travelers: [],
        day: '2026-07-01',
        currency: 'USD',
        edit,
        files: { upload: vi.fn(), url: () => undefined, revoke: vi.fn() } as never,
        returnFocus: () => null,
      },
    });

    const title = screen.getByTestId<HTMLInputElement>('trip-expense-title');
    const amount = screen.getByTestId<HTMLInputElement>('trip-expense-amount');
    const currency = screen.getByTestId<HTMLInputElement>('trip-expense-currency');
    const save = screen.getByTestId('trip-expense-save');

    await fireEvent.input(title, { target: { value: 'Hotel' } });
    await fireEvent.input(amount, { target: { value: '10000000000000.01' } });
    await fireEvent.click(save);
    expect(add).not.toHaveBeenCalled();
    expect(screen.getByTestId('trip-expense-invalid')).toBeVisible();

    await fireEvent.input(amount, { target: { value: '10.00' } });
    await fireEvent.input(currency, { target: { value: 'US1' } });
    await fireEvent.click(save);
    expect(add).not.toHaveBeenCalled();
    expect(currency).toHaveAttribute('aria-invalid', 'true');
  });

  it('rejects 10000000000000.01 USD budget and US1 currency in TripSettingsDrawer', async () => {
    const { edit, putSettings } = makeTripEdit();
    const trip = {
      settings: {
        startDate: '2026-07-01',
        endDate: '2026-07-05',
        homeCurrency: 'USD',
        defaultTripCurrency: 'USD',
        exchangeRates: {},
        budgetHomeMinor: null,
        shareHideExpenses: false,
        shareHideSensitiveNotes: false,
        allowExternalGeo: false,
      },
      geoStatus: undefined,
    } as unknown as TripShown;

    render(TripSettingsDrawer, {
      props: {
        open: true,
        trip,
        edit,
        own: false,
        returnFocus: () => null,
      },
    });

    const homeCurrency = screen.getByTestId<HTMLInputElement>('trip-home-currency');
    const budget = screen.getByTestId<HTMLInputElement>('trip-budget');
    const save = screen.getByTestId('trip-settings-save');

    await fireEvent.input(budget, { target: { value: '10000000000000.01' } });
    await fireEvent.click(save);
    expect(putSettings).not.toHaveBeenCalled();
    expect(screen.getByTestId('trip-budget-invalid')).toBeVisible();

    await fireEvent.input(budget, { target: { value: '500' } });
    await fireEvent.input(homeCurrency, { target: { value: 'US1' } });
    await fireEvent.click(save);
    expect(putSettings).not.toHaveBeenCalled();
    expect(homeCurrency).toHaveAttribute('aria-invalid', 'true');
  });
});

describe('ProductStatsTab privacy description fallback', () => {
  it('renders the privacy description immediately with contract-bounds threshold before stats load', () => {
    const store = {
      plans: {
        stats: undefined,
        statsError: undefined,
        statsLoading: true,
        statsDays: 30,
        loadStats: vi.fn(async () => undefined),
      },
    } as unknown as OperatorAdminStore;

    render(ProductStatsTab, { props: { store, locale: 'en-US' } });
    const desc = screen.getByTestId('operator-stats-description');
    expect(desc).toBeVisible();
    expect(desc.textContent).toContain(String(PRODUCT_STATS.suppressionThreshold));
  });
});

describe('KeyResultFormDialog value bounds', () => {
  it('binds min/max and disables save when start or target exceeds GOALS bounds', async () => {
    const onSave = vi.fn(async () => true);
    render(KeyResultFormDialog, {
      props: {
        open: true,
        boards: [],
        saving: false,
        onSave,
      },
    });

    const title = screen.getByTestId<HTMLInputElement>('key-result-form-title');
    const start = screen.getByTestId<HTMLInputElement>('key-result-form-start');
    const target = screen.getByTestId<HTMLInputElement>('key-result-form-target');
    const save = screen.getByTestId<HTMLButtonElement>('key-result-form-save');

    expect(start.min).toBe(String(GOALS.keyResultValueMin));
    expect(start.max).toBe(String(GOALS.keyResultValueMax));
    expect(target.min).toBe(String(GOALS.keyResultValueMin));
    expect(target.max).toBe(String(GOALS.keyResultValueMax));

    await fireEvent.input(title, { target: { value: 'Ship bounds' } });
    expect(save).not.toBeDisabled();

    await fireEvent.input(target, { target: { value: String(GOALS.keyResultValueMax + 1) } });
    expect(save).toBeDisabled();

    await fireEvent.input(target, { target: { value: '100' } });
    await fireEvent.input(start, { target: { value: String(GOALS.keyResultValueMin - 1) } });
    expect(save).toBeDisabled();
    expect(onSave).not.toHaveBeenCalled();
  });
});

describe('RelationPairingConfig reciprocal name length guard', () => {
  it('disables Apply when trimmed reciprocalName exceeds CONTAINERS.propertyNameMaxChars', async () => {
    const template: PropertyTemplate = {
      id: 'prop-1',
      name: 'Related',
      type: 'relation',
      options: [],
      pairedBoardId: 'board-2',
      pairedPropertyId: 'prop-2',
    };
    const board = {
      boardId: 'board-1',
      board: {
        id: 'board-1',
        title: 'Source',
        kind: 'board',
        isTemplate: false,
        cardProperties: [template],
      },
      workspace: {
        containers: [
          {
            id: 'board-1',
            title: 'Source',
            kind: 'board',
            isTemplate: false,
            cardProperties: [template],
          },
          {
            id: 'board-2',
            title: 'Target',
            kind: 'board',
            isTemplate: false,
            cardProperties: [{ id: 'prop-2', name: 'Backlink', type: 'relation', options: [] }],
          },
        ],
      },
    } as unknown as BoardStore;

    render(RelationPairingConfig, { props: { board, template } });
    const nameInput = screen.getByTestId<HTMLInputElement>('relation-reciprocal-name');
    expect(nameInput.maxLength).toBe(CONTAINERS.propertyNameMaxChars);

    await fireEvent.input(nameInput, {
      target: { value: 'a'.repeat(CONTAINERS.propertyNameMaxChars + 1) },
    });
    const applyButton = screen.getByTestId<HTMLButtonElement>('relation-apply-pairing');
    expect(applyButton).toBeDisabled();
    expect(nameInput).toHaveAttribute('aria-invalid', 'true');
  });
});
