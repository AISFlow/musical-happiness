/**
 * The money pane of a trip: the day a new expense starts on, the list narrowed
 * by its filter, where the money went by kind, and the settlement copied.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import ExpensesTab from '$lib/features/trip/ExpensesTab.svelte';
import type { TripFiles } from '$lib/features/trip/trip-files.ts';
import type { TripShown } from '$lib/features/trip/trip-format.ts';
import { settlementText } from '$lib/features/trip/trip-settlement-text.ts';
import type { TripExpense } from '$lib/state/trip-types.ts';
import type { TripStore } from '$lib/state/trip.svelte.ts';

import { expense } from '../../logic/support/trip-fixtures.ts';
import { EXPENSES, shownTrip, TRAVELERS } from './trip-shown.ts';

const FILES: TripFiles = { details: vi.fn(), open: vi.fn() };

beforeEach(() => {
  Element.prototype.scrollIntoView = vi.fn();
});
afterEach(() => {
  cleanup();
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: undefined });
});

/** A store of a trip that may be changed, its settlement as given. */
function editing(fields: object = {}): TripStore {
  return {
    canEdit: true,
    snapshot: undefined,
    settlementState: 'current',
    ...fields,
  } as unknown as TripStore;
}

function show(
  trip: TripShown = shownTrip(),
  given: { activeDayDate?: string; today?: string; edit?: TripStore } = {},
) {
  const edit = editing();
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

describe('a filter whose expenses are gone', () => {
  const without = (...ids: string[]): TripShown =>
    shownTrip({ expenses: EXPENSES.filter((one) => !ids.includes(one.id)) });
  const chooseWon = () =>
    fireEvent.change(screen.getByTestId('trip-filter-currency'), { target: { value: 'KRW' } });

  it('does not come back with the next expense of another currency', async () => {
    const { rerender, props } = show();
    await chooseWon();
    await rerender({ ...props, trip: without('soup') });
    expect(screen.queryByTestId('trip-filter-currency')).toBeNull();
    await rerender({ ...props, trip: shownTrip() });
    expect(titles()).toEqual(['Example Inn', 'Soup', 'Fuel']);
    expect(screen.getByTestId<HTMLSelectElement>('trip-filter-currency').value).toBe('');
  });

  it('is kept while a deletion is on its way, and applies again when that is refused', async () => {
    const { rerender, props } = show();
    await chooseWon();
    const edit = editing({ settlementState: 'updating' });
    await rerender({ ...props, edit, trip: without('soup') });
    expect(screen.queryByTestId('trip-filter-clear')).toBeNull();
    await rerender({ ...props, trip: shownTrip() });
    expect(titles()).toEqual(['Example Inn', 'Fuel']);
    expect(screen.getByTestId<HTMLSelectElement>('trip-filter-currency').value).toBe('KRW');
  });

  it('keeps the focus in the bar when the control that has it goes', async () => {
    const { rerender, props } = show();
    screen.getByTestId('trip-filter-currency').focus();
    await rerender({ ...props, trip: without('soup') });
    await waitFor(() => {
      expect(kind('all')).toHaveFocus();
    });

    kind('transport').focus();
    await rerender({ ...props, trip: without('soup', 'fuel') });
    await waitFor(() => {
      expect(kind('all')).toHaveFocus();
    });
    screen.getByTestId('trip-filter-payer').focus();
    await rerender({ ...props, trip: { ...without('soup', 'fuel'), travelers: [] } });
    await waitFor(() => {
      expect(kind('all')).toHaveFocus();
    });
  });

  it('keeps the focus at the list when its last expense is deleted elsewhere', async () => {
    const { rerender, props } = show();
    const heading = screen.getByRole('heading', { name: 'Expenses' });
    for (const held of [
      () => screen.getByTestId('trip-filter-search'),
      () => screen.getByText('Example Inn').closest('button') ?? expect.fail('no row'),
    ]) {
      held().focus();
      await rerender({ ...props, trip: shownTrip({ expenses: [] }) });
      await waitFor(() => {
        expect(heading).toHaveFocus();
      });
      await rerender({ ...props, trip: shownTrip() });
    }
    // The button beside the heading stays, and the focus with it.
    screen.getByTestId('trip-add-expense').focus();
    await rerender({ ...props, trip: shownTrip({ expenses: [] }) });
    await tick();
    expect(screen.getByTestId('trip-add-expense')).toHaveFocus();
  });

  it('leaves the focus where it is while its control stays', async () => {
    const { rerender, props } = show();
    screen.getByTestId('trip-filter-payer').focus();
    await rerender({ ...props, trip: without('soup') });
    await tick();
    expect(screen.getByTestId('trip-filter-payer')).toHaveFocus();
    // Nor is it taken from elsewhere on the page.
    screen.getByTestId('trip-add-expense').focus();
    await rerender({ ...props, trip: shownTrip() });
    await tick();
    expect(screen.getByTestId('trip-add-expense')).toHaveFocus();
  });
});

describe('an expense added while the list is narrowed', () => {
  async function add(made: Partial<TripExpense>): Promise<void> {
    const added = { ...EXPENSES[2], id: 'made', ...made } as TripExpense;
    const add = vi.fn(() => Promise.resolve(added));
    const { rerender, props } = show(shownTrip(), { edit: editing({ add }) });
    await fireEvent.click(kind('transport'));
    await fireEvent.click(screen.getByTestId('trip-add-expense'));
    await fireEvent.input(await screen.findByTestId('trip-expense-title'), {
      target: { value: 'Made' },
    });
    await fireEvent.input(screen.getByTestId('trip-expense-amount'), { target: { value: '10' } });
    const form = screen.getByTestId('trip-expense-title').closest('form');
    if (!form) throw new Error('no form');
    await fireEvent.submit(form);
    await waitFor(() => {
      expect(add).toHaveBeenCalledOnce();
      expect(screen.queryByTestId('trip-expense-title')).toBeNull();
    });
    await rerender({ ...props, trip: shownTrip({ expenses: [...EXPENSES, added] }) });
  }

  it('is shown, though the filter would hide it', async () => {
    await add({ title: 'Made', category: 'shopping' });
    expect(titles()).toEqual(['Example Inn', 'Soup', 'Fuel', 'Made']);
    expect(kind('all')).toHaveAttribute('aria-pressed', 'true');
  });

  it('leaves a filter that shows it as it is', async () => {
    await add({ title: 'Made', category: 'transport' });
    expect(titles()).toEqual(['Fuel', 'Made']);
    expect(kind('transport')).toHaveAttribute('aria-pressed', 'true');
  });
});

describe('where the money went', () => {
  const pressed = (): string[] =>
    [...screen.getByTestId('trip-spend').querySelectorAll('[aria-pressed="true"]')].map((one) =>
      (one.ariaLabel ?? one.textContent).replace(/\s+/g, ' ').trim(),
    );

  it('has every kind from the most spent on, in the home currency, with its part', () => {
    show();
    const rows = within(screen.getByTestId('trip-category-breakdown')).getAllByTestId(
      'trip-category-share',
    );
    expect(rows.map((row) => row.textContent.replace(/\s+/g, ' ').trim())).toEqual([
      'Lodging ₩200,000 71.4%',
      'Transport ₩60,000 21.4%',
      'Food ₩20,000 7.1%',
      ...['Tickets', 'Shopping', 'Insurance', 'Other'].map((name) => `${name} ₩0 0%`),
    ]);
    const widths = rows.map((row) =>
      Math.round(
        Number.parseFloat(
          row.querySelector<HTMLElement>('.bar')?.style.getPropertyValue('--share') ?? '',
        ),
      ),
    );
    expect(widths).toEqual([71, 21, 7, 0, 0, 0, 0]);
    expect(rows.filter((row) => row.querySelector('button'))).toHaveLength(3);
  });

  it('narrows the list to a day or a kind pressed, whatever else narrowed it, and back', async () => {
    show(shownTrip({ settings: { ...shownTrip().settings, budgetHomeMinor: 500_000 } }));
    expect(screen.getByTestId('trip-pace-words')).toHaveTextContent(
      'Average ₩93,333 a day · Budget ₩100,000 a day',
    );
    await fireEvent.click(kind('lodging'));
    const second = screen.getByRole('button', { name: '5/2: ₩80,000' });
    await fireEvent.click(second);
    expect(titles()).toEqual(['Soup', 'Fuel']);
    expect(result()).toBe('5/2 · 2 of 3 expenses · ₩60,000 · $12.50');
    expect(screen.getByRole('heading', { name: 'Expenses' })).toHaveFocus();
    expect(pressed()).toEqual(['5/2: ₩80,000']);
    await fireEvent.click(screen.getByRole('button', { name: /^Lodging ₩/ }));
    expect(titles()).toEqual(['Example Inn']);
    expect(pressed()).toEqual(['Lodging ₩200,000 71.4%']);
    await fireEvent.click(screen.getByRole('button', { name: /^Lodging ₩/ }));
    expect(titles()).toHaveLength(3);
    expect(
      screen.getByRole('button', { name: '5/1: ₩200,000, over the day’s budget' }),
    ).toBeVisible();
  });
});

describe('the budget', () => {
  const withBudget = (
    budgetHomeMinor: number | null,
    exchangeRates: Record<string, number> = { USD: 1_600 },
  ) => shownTrip({ settings: { ...shownTrip().settings, budgetHomeMinor, exchangeRates } });

  it.each([
    [400_000, 280_000, '₩280,000 of ₩400,000 spent (70%)', '₩120,000 left'],
    [200_000, 200_000, '₩280,000 of ₩200,000 spent (140%)', '₩80,000 over'],
  ])('of %i is a gauge, in words too', (budget, now, words, left) => {
    show(withBudget(budget));
    const meter = screen.getByRole('meter', { name: 'Budget used' });
    expect(meter).toHaveAttribute('aria-valuemin', '0');
    expect(meter).toHaveAttribute('aria-valuemax', String(budget));
    expect(meter).toHaveAttribute('aria-valuenow', String(now));
    expect(meter).toHaveAttribute('aria-valuetext', words);
    expect(screen.getByTestId('trip-budget-left')).toHaveTextContent(left);
    expect(screen.queryByTestId('trip-spend-unmapped')).toBeNull();
  });

  it('names what its sums leave out, and brings a day of that alone into view', async () => {
    const euro = expense({ id: 'e', amountMinor: 1, currency: 'EUR', expenseDate: '2031-06-20' });
    show(shownTrip({ expenses: [...EXPENSES, { ...euro, title: 'Late fee' }] }));
    expect(screen.queryByRole('meter')).toBeNull();
    expect(screen.getByTestId('trip-spend-unmapped')).toHaveTextContent('EUR expenses');
    expect(screen.getAllByTestId('trip-pace-unknown')).toHaveLength(1);
    await fireEvent.click(screen.getByRole('button', { name: /^6\/20: not converted/ }));
    expect(titles()).toEqual(['Late fee']);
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
    expect(screen.getByTestId('trip-rate-missing')).toHaveTextContent('USD has no rate to KRW');
  });

  it('keep what was converted of a currency with a rate, and say that the rest is left out', () => {
    // At 1,600 won the second comes to more than an amount may be: it alone is left out.
    const huge = expense({ id: 'huge', amountMinor: 900_000_000_000_000, currency: 'USD' });
    const trip = shownTrip({ expenses: [...EXPENSES, huge] });
    expect(trip.settlement?.unmappedCurrencies).toEqual(['USD']);
    show(trip);
    const [, dollars] = within(screen.getByRole('list', { name: 'By currency' })).getAllByRole(
      'listitem',
    );
    expect(dollars).toHaveTextContent('≈ ₩20,000');
    expect(screen.queryByTestId('trip-rate-missing')).toBeNull();
    expect(screen.getByTestId('trip-rate-partial')).toHaveTextContent(
      'USD expenses that could not be converted to KRW are left out of the totals.',
    );
  });
});

describe('a rate just saved', () => {
  it('is not told as one that converts nothing while the sums are behind it', async () => {
    const without = shownTrip({ settings: { ...shownTrip().settings, exchangeRates: {} } });
    const { rerender, props } = show(without);
    expect(screen.getByTestId('trip-rate-missing')).toBeVisible();
    // The rate shows at once; the settlement is still the one worked out without it.
    const ahead = { ...without, settings: shownTrip().settings };
    for (const settlementState of ['updating', 'unread'] as const) {
      await rerender({ ...props, trip: ahead, edit: editing({ settlementState }) });
      expect(screen.queryByTestId('trip-rate-missing')).toBeNull();
      expect(screen.queryByTestId('trip-rate-partial')).toBeNull();
    }
    await rerender({ ...props, trip: shownTrip(), edit: editing() });
    expect(screen.queryByTestId('trip-rate-partial')).toBeNull();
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

  it('waits while the settlement is behind the expenses, and offers to read it again', async () => {
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    const load = vi.fn();
    const { rerender, props } = show(shownTrip(), {
      edit: editing({ settlementState: 'updating' }),
    });
    const button = screen.getByTestId('trip-settle-copy');
    expect(button).toBeDisabled();
    expect(button).toHaveTextContent('Updating the settlement…');
    expect(screen.getByTestId('trip-spend')).toHaveAttribute('aria-busy', 'true');
    expect(screen.queryByTestId('trip-spend-stale')).toBeNull();
    // As a person presses it: an event made by hand reaches a disabled button, a press does not.
    button.click();
    expect(writeText).not.toHaveBeenCalled();
    expect(screen.queryByTestId('trip-settle-unread')).toBeNull();

    await rerender({ ...props, edit: editing({ settlementState: 'unread', load }) });
    expect(button).toBeDisabled();
    expect(screen.getByTestId('trip-settle-unread')).toHaveTextContent('Could not read the latest');
    expect(screen.getByTestId('trip-spend-stale')).toHaveTextContent('before the latest change');
    await fireEvent.click(screen.getByTestId('trip-settle-reread'));
    expect(load).toHaveBeenCalledOnce();
    expect(screen.getByRole('heading', { name: 'Settle up' })).toHaveFocus();

    await rerender({ ...props, edit: editing() });
    expect(button).toBeEnabled();
    expect(button).toHaveTextContent('Copy settlement summary');
    expect(screen.queryByTestId('trip-settle-unread')).toBeNull();
  });

  it('is offered on a trip that is only read', async () => {
    const { rerender, props } = show();
    await rerender({ ...props, edit: undefined });
    expect(screen.getByTestId('trip-settle-copy')).toBeEnabled();
  });

  it('is not offered before there is an expense, nor where the expenses are not shared', () => {
    const { unmount } = show(shownTrip({ expenses: [] }));
    expect(screen.queryByTestId('trip-settle-copy')).toBeNull();
    unmount();
    show(shownTrip({ expenses: [], travelers: TRAVELERS, settlement: null }));
    expect(screen.queryByTestId('trip-settle-copy')).toBeNull();
  });
});
