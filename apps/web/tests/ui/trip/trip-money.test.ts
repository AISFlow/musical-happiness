/**
 * The money pane of a trip: the day a new expense starts on, the list narrowed
 * by its filter, where the money went by kind, and the settlement copied.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ExpensesTab from '$lib/features/trip/ExpensesTab.svelte';
import type { TripFiles } from '$lib/features/trip/trip-files.ts';
import type { TripShown } from '$lib/features/trip/trip-format.ts';
import { settlementText } from '$lib/features/trip/trip-settlement-text.ts';
import type { TripStore } from '$lib/state/trip.svelte.ts';

import { EXPENSES, shownTrip, TRAVELERS } from './trip-shown.ts';

const FILES: TripFiles = { details: vi.fn(), open: vi.fn() };

afterEach(() => {
  cleanup();
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: undefined });
});

function show(
  trip: TripShown = shownTrip(),
  given: { activeDayDate?: string; today?: string } = {},
) {
  const edit = { canEdit: true, snapshot: undefined } as unknown as TripStore;
  const props = { trip, edit, files: FILES, locale: 'en', today: '2031-05-03', ...given };
  return { ...render(ExpensesTab, { props }), props };
}

const titles = (): (string | undefined)[] =>
  screen
    .queryAllByTestId('trip-expense')
    .map((row) => row.querySelector('.row-title')?.textContent.trim());
const kind = (category: string): HTMLElement =>
  screen.getAllByTestId('trip-filter-category').find((one) => one.dataset.category === category) ??
  expect.fail(`no chip of ${category}`);
const result = (): string => screen.getByTestId('trip-filter-result').textContent;

describe('a new expense', () => {
  async function dayOf(given: { activeDayDate?: string; today?: string }): Promise<string> {
    show(shownTrip(), given);
    await fireEvent.click(screen.getByTestId('trip-add-expense'));
    return (await screen.findByTestId<HTMLInputElement>('trip-expense-day')).value;
  }

  it('is of the day open on the screen', async () => {
    expect(await dayOf({ activeDayDate: '2031-05-04' })).toBe('2031-05-04');
  });

  it('is of today on a trip under way, where no day is open', async () => {
    expect(await dayOf({})).toBe('2031-05-03');
  });

  it('is of the first day before the trip', async () => {
    expect(await dayOf({ today: '2031-04-20' })).toBe('2031-05-01');
  });

  it('leaves the day of an expense already there as it is', async () => {
    show(shownTrip(), { activeDayDate: '2031-05-04' });
    await fireEvent.click(screen.getByText('Example Inn'));
    const day = await screen.findByTestId<HTMLInputElement>('trip-expense-day');
    expect(day.value).toBe('2031-05-01');
  });
});

describe('the filter of the expenses', () => {
  it('offers only the kinds there are, and says nothing while it narrows nothing', () => {
    show();
    expect(
      screen.getAllByTestId('trip-filter-category').map((one) => one.dataset.category),
    ).toEqual(['all', 'lodging', 'transport', 'food']);
    expect(kind('all')).toHaveAttribute('aria-pressed', 'true');
    expect(result()).toBe('');
    expect(screen.queryByTestId('trip-filter-clear')).toBeNull();
    expect(titles()).toEqual(['Example Inn', 'Soup', 'Fuel']);
  });

  it('narrows by kind, payer, currency and words, with the count and sums of what is left', async () => {
    show();
    await fireEvent.change(screen.getByTestId('trip-filter-payer'), { target: { value: 'ari' } });
    expect(titles()).toEqual(['Example Inn', 'Fuel']);
    expect(result()).toBe('2 of 3 expenses · ₩260,000');

    await fireEvent.click(kind('transport'));
    expect(kind('transport')).toHaveAttribute('aria-pressed', 'true');
    expect(kind('all')).toHaveAttribute('aria-pressed', 'false');
    expect(titles()).toEqual(['Fuel']);

    await fireEvent.click(screen.getByTestId('trip-filter-clear'));
    expect(titles()).toHaveLength(3);
    expect(result()).toBe('');
    expect(screen.getByTestId<HTMLSelectElement>('trip-filter-payer').value).toBe('');
    // The button is gone with the filter; the focus is still in the bar.
    expect(kind('all')).toHaveFocus();

    await fireEvent.change(screen.getByTestId('trip-filter-currency'), {
      target: { value: 'USD' },
    });
    expect(result()).toBe('1 of 3 expenses · $12.50');
    await fireEvent.click(screen.getByTestId('trip-filter-clear'));

    await fireEvent.input(screen.getByTestId('trip-filter-search'), {
      target: { value: 'WINDOW' },
    });
    expect(titles()).toEqual(['Soup']);
  });

  it('says that nothing matches, apart from a trip without expenses', async () => {
    const { unmount } = show();
    await fireEvent.input(screen.getByTestId('trip-filter-search'), { target: { value: 'taxi' } });
    expect(screen.getByTestId('trip-expenses-none')).toHaveTextContent(
      'No expense matches the filters.',
    );
    expect(result()).toBe('0 of 3 expenses');
    unmount();

    show(shownTrip({ expenses: [] }));
    expect(screen.getByTestId('trip-expenses-none')).toHaveTextContent('No expenses yet.');
    expect(screen.queryByTestId('trip-expense-filters')).toBeNull();
  });

  it('offers a currency only where there are several', () => {
    show(shownTrip({ expenses: EXPENSES.filter((one) => one.currency === 'KRW') }));
    expect(screen.queryByTestId('trip-filter-currency')).toBeNull();
  });

  it('shows every expense again once the last of the kind chosen is deleted', async () => {
    const { rerender, props } = show();
    await fireEvent.click(kind('food'));
    expect(titles()).toEqual(['Soup']);
    await rerender({
      ...props,
      trip: shownTrip({ expenses: EXPENSES.filter((one) => one.id !== 'soup') }),
    });
    expect(titles()).toEqual(['Example Inn', 'Fuel']);
    expect(kind('all')).toHaveAttribute('aria-pressed', 'true');
  });
});

describe('where the money went', () => {
  it('has each kind from the most spent on, in the home currency, with its part', () => {
    show();
    const rows = within(screen.getByTestId('trip-category-breakdown')).getAllByTestId(
      'trip-category-share',
    );
    expect(rows.map((row) => row.textContent.replace(/\s+/g, ' ').trim())).toEqual([
      'Lodging ₩200,000 71.4%',
      'Transport ₩60,000 21.4%',
      'Food ₩20,000 7.1%',
    ]);
    const widths = rows.map((row) =>
      row.querySelector<HTMLElement>('.bar')?.style.getPropertyValue('--share'),
    );
    expect(widths.map((width) => Math.round(Number.parseFloat(width ?? '')))).toEqual([71, 21, 7]);
  });
});

describe('the sums by currency', () => {
  it('have what each comes to at home, but for a currency without a rate', async () => {
    const { rerender, props } = show();
    const sums = (): string[] =>
      within(screen.getByRole('list', { name: 'By currency' }))
        .getAllByRole('listitem')
        .map((line) => line.textContent.replace(/\s+/g, ' ').trim());
    expect(sums()).toEqual(['₩260,000', '$12.50 ≈ ₩20,000']);
    const trip = shownTrip({ settings: { ...shownTrip().settings, exchangeRates: {} } });
    await rerender({ ...props, trip });
    expect(sums()).toEqual(['₩260,000', '$12.50']);
  });
});

describe('copying the settlement', () => {
  it('copies it as a message, and says so', async () => {
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    const trip = shownTrip();
    show(trip);
    await fireEvent.click(screen.getByRole('button', { name: 'Copy settlement summary' }));
    await waitFor(() => {
      expect(screen.getByTestId('trip-settle-copy')).toHaveTextContent('Copied');
    });
    const { settings, settlement } = trip;
    if (!settlement) throw new Error('no settlement');
    expect(writeText).toHaveBeenCalledExactlyOnceWith(
      settlementText({ title: 'Coast Trip', settings, settlement, locale: 'en' }),
    );
    expect(
      screen.getAllByRole('status').some((region) => region.textContent.trim() === 'Copied'),
    ).toBe(true);
    expect(screen.getByTestId('trip-settle-copy-failed').textContent).toBe('');
  });

  it('says that it could not where the browser refuses, until a copy goes through', async () => {
    const writeText = vi
      .fn<() => Promise<void>>()
      .mockRejectedValueOnce(new Error('refused'))
      .mockResolvedValueOnce(undefined);
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    show();
    const button = screen.getByTestId('trip-settle-copy');
    await fireEvent.click(button);
    const failed = screen.getByTestId('trip-settle-copy-failed');
    await waitFor(() => {
      expect(failed).toHaveTextContent('Could not copy.');
    });
    expect(failed).toHaveAttribute('role', 'alert');
    await fireEvent.click(button);
    await waitFor(() => {
      expect(failed.textContent).toBe('');
    });
  });

  it('is not offered before there is an expense, nor where the expenses are not shared', () => {
    const { unmount } = show(shownTrip({ expenses: [] }));
    expect(screen.queryByTestId('trip-settle-copy')).toBeNull();
    unmount();
    show(shownTrip({ expenses: [], travelers: TRAVELERS, settlement: null }));
    expect(screen.queryByTestId('trip-settle-copy')).toBeNull();
  });
});
