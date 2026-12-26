/**
 * The row above a calendar (features/views/calendar/Toolbar.svelte, TodayButton.svelte,
 * CopySchedule.svelte): "Today" while today is in view and out of it, the copy of
 * the period in view, and what its narrow buttons say; then the calendar itself
 * over the real store, with the clock held.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import type { ComponentProps } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import Calendar from '$lib/features/views/calendar/Calendar.svelte';
import { shownDays } from '$lib/features/views/calendar/period-title.ts';
import Toolbar from '$lib/features/views/calendar/Toolbar.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { weeksOfMonth } from '$lib/logic/calendar.ts';
import { startOfDay, type CalendarDate } from '$lib/logic/dates.ts';

import { openFirstBoard, setup } from '../../state/support.ts';
import { fakeClipboard, PLAN, viewCalled } from '../views/plan-seed.ts';

const day = (text: string): CalendarDate => text as CalendarDate;

afterEach(async () => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  await setLocale('en', { reload: false });
});

const props = (over: Partial<ComponentProps<typeof Toolbar>> = {}) => ({
  title: 'December 2026',
  scale: 'month' as const,
  today: day('2026-12-16'),
  shown: { first: day('2026-12-01'), last: day('2026-12-31') },
  locale: 'en',
  schedule: () => ({ text: '### Plan', count: 0 }),
  onscale: vi.fn(),
  onstep: vi.fn(),
  ontoday: vi.fn(),
  undated: 0,
  undatedOpen: false,
  onundated: vi.fn(),
  ...over,
});
const today = (): HTMLElement => screen.getByTestId('calendar-today');

describe('the row above a calendar', () => {
  it('has "Today" stand out and say its day only while today is out of view', async () => {
    const { rerender } = render(Toolbar, { props: props() });
    expect(today()).not.toHaveAttribute('data-away');
    expect(today()).toHaveAccessibleName('Today');

    const january = { first: day('2027-01-01'), last: day('2027-01-31') };
    const ontoday = vi.fn();
    await rerender(props({ shown: january, ontoday }));
    expect(today()).toHaveAttribute('data-away');
    expect(today()).toHaveAccessibleName('Today, go to December 16');
    expect(today()).toHaveClass('bg-primary');
    await fireEvent.click(today());
    expect(ontoday).toHaveBeenCalledOnce();

    await setLocale('ko', { reload: false });
    cleanup();
    render(Toolbar, { props: props({ shown: january, locale: 'ko' }) });
    expect(today()).toHaveAccessibleName('오늘, 12월 16일(으)로 이동');
  });

  it('omits aria-pressed on the narrow dynamic-label time-grid action button', () => {
    render(Toolbar, { props: props({ scale: 'week-time', narrow: true }) });
    const toggle = screen.getByTestId('calendar-timegrid-toggle');
    expect(toggle.getAttribute('aria-pressed')).toBeNull();
  });
});

describe('the days in view', () => {
  it('are those of the month alone, or of the one row of any other scale', () => {
    const december = { year: 2026, month: 12 };
    const weeks = weeksOfMonth(december, 7);
    // The first week shown begins in November.
    expect(weeks[0]?.[0]).toBe('2026-11-29');
    expect(shownDays('month', weeks, december)).toEqual({
      first: '2026-12-01',
      last: '2026-12-31',
    });
    expect(shownDays('week', weeks, december)).toEqual({
      first: '2026-11-29',
      last: '2026-12-05',
    });
  });
});

describe('a calendar', () => {
  beforeEach(() => {
    // Late on the 15th in UTC, the 16th in Seoul; only the clock is held.
    vi.useFakeTimers({ toFake: ['Date'], now: Date.UTC(2026, 11, 15, 20) });
  });

  async function mount(): Promise<void> {
    const { board } = await openFirstBoard(setup([PLAN]));
    const view = viewCalled(board, 'Calendar');
    render(Calendar, {
      props: { board, view, cards: board.cards, cardHref: (id: string) => id, onOpenCard: vi.fn() },
    });
  }

  it('comes back to today from another month', async () => {
    await mount();
    expect(screen.getByTestId('calendar-period')).toHaveTextContent('December 2026');
    await fireEvent.click(screen.getByTestId('calendar-next'));
    expect(today()).toHaveAttribute('data-away');
    await fireEvent.click(today());
    expect(screen.getByTestId('calendar-period')).toHaveTextContent('December 2026');
    expect(today()).not.toHaveAttribute('data-away');
  });

  it('goes to the new day as soon as it is midnight for the reader', async () => {
    vi.useRealTimers();
    // 15 seconds before December ends in the reader's time zone, which is the device's here.
    const { timeZone } = Intl.DateTimeFormat().resolvedOptions();
    const midnight = startOfDay(day('2027-01-01'), timeZone);
    vi.useFakeTimers({ now: midnight - 15_000, shouldAdvanceTime: true });
    await mount();
    expect(today()).not.toHaveAttribute('data-away');
    await vi.advanceTimersByTimeAsync(20_000);
    expect(today()).toHaveAttribute('data-away');
    await fireEvent.click(today());
    expect(screen.getByTestId('calendar-period')).toHaveTextContent('January 2027');
  });

  it('copies the dated cards of the month in view, and says so', async () => {
    const writeText = fakeClipboard();
    await mount();
    await fireEvent.click(screen.getByTestId('copy-schedule'));
    await waitFor(() => {
      expect(screen.getByTestId('copy-schedule-status')).toHaveTextContent(
        'Schedule copied as Markdown. Cards: 2',
      );
    });
    expect(screen.getByTestId('copy-schedule-status')).toHaveAttribute('role', 'status');
    const copied = (writeText.mock.calls[0]?.[0] ?? '').replace(/[^\S\n]/g, ' ');
    expect(copied.split('\n')).toEqual([
      '### Plan · Calendar · December 1 – 31, 2026',
      '',
      '- **December 14 – 18** Alpha',
      '- **December 16** =1+1 \\| Beta',
    ]);

    await fireEvent.click(screen.getByTestId('calendar-next'));
    await fireEvent.click(screen.getByTestId('calendar-next'));
    await fireEvent.click(screen.getByTestId('copy-schedule'));
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledTimes(2);
    });
    expect(writeText.mock.calls[1]?.[0]).toMatch(/\n\nNo dated cards\.$/);
  });
});
