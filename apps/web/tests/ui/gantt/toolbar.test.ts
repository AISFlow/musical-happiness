/**
 * The row above a Gantt chart (features/views/gantt/Toolbar.svelte), and the days in
 * sight it is told of (days-in-sight.svelte.ts): "Today" and the copy follow where
 * the chart is scrolled to, and "Auto-shift" looks pressed in light and in dark.
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import type { ComponentProps } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import Gantt from '$lib/features/views/gantt/Gantt.svelte';
import Toolbar from '$lib/features/views/gantt/Toolbar.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { startOfDay, type CalendarDate } from '$lib/logic/dates.ts';

import { openFirstBoard, setup } from '../../state/support.ts';
import { contrast, over, parseOklch, type Color } from '../../support/color.ts';
import { fakeClipboard, PLAN, viewCalled } from '../views/plan-seed.ts';

const day = (text: string): CalendarDate => text as CalendarDate;

afterEach(async () => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  await setLocale('en', { reload: false });
});

const props = (over: Partial<ComponentProps<typeof Toolbar>> = {}) => ({
  today: day('2026-12-16'),
  shown: undefined,
  locale: 'en',
  schedule: () => ({ text: '', count: 0 }),
  ontoday: vi.fn(),
  related: true,
  late: 0,
  onlate: vi.fn(),
  loops: 0,
  onloop: vi.fn(),
  zoom: 'week' as const,
  onzoom: vi.fn(),
  undated: 2,
  undatedOpen: false,
  onundated: vi.fn(),
  undatedCard: undefined,
  ...over,
});
const today = (): HTMLElement => screen.getByTestId('gantt-today');

describe('Gantt Toolbar Auto-shift toggle', () => {
  it('renders only when writable AND related, in English and Korean', async () => {
    const onAutoShift = vi.fn();

    const readOnly = render(Toolbar, { props: props({ writable: false, onAutoShift }) });
    expect(readOnly.queryByTestId('gantt-autoshift')).toBeNull();
    readOnly.unmount();

    const unrelated = render(Toolbar, {
      props: props({ writable: true, related: false, onAutoShift }),
    });
    expect(unrelated.queryByTestId('gantt-autoshift')).toBeNull();
    unrelated.unmount();

    const editable = render(Toolbar, {
      props: props({ writable: true, autoShift: false, onAutoShift }),
    });
    const button = screen.getByTestId('gantt-autoshift');
    expect(button).toHaveAttribute('aria-pressed', 'false');
    expect(button).toHaveTextContent('Auto-shift');
    await fireEvent.click(button);
    expect(onAutoShift).toHaveBeenCalledExactlyOnceWith(true);
    editable.unmount();

    await setLocale('ko', { reload: false });
    render(Toolbar, { props: props({ writable: true, autoShift: true, onAutoShift }) });
    const koButton = screen.getByTestId('gantt-autoshift');
    expect(koButton).toHaveAttribute('aria-pressed', 'true');
    expect(koButton).toHaveTextContent('연쇄 이동');
  });

  describe('pressed', () => {
    const css = readFileSync(
      path.resolve(import.meta.dirname, '../../../src/styles/app.css'),
      'utf8',
    );
    /** A colour token of the light (`:root`) or the dark (`.dark`) theme. */
    const token = (theme: ':root' | '.dark', name: string): Color => {
      const block = css.split(`\n${theme} {`)[1]?.split('\n}')[0] ?? '';
      const value = new RegExp(`--${name}:\\s*(oklch\\([^)]*\\))`).exec(block)?.[1];
      if (!value) throw new Error(`no --${name} in ${theme}`);
      return parseOklch(value);
    };
    const button = (autoShift: boolean): HTMLElement => {
      cleanup();
      render(Toolbar, { props: props({ writable: true, autoShift, onAutoShift: vi.fn() }) });
      return screen.getByTestId('gantt-autoshift');
    };

    it('has the one surface of a pressed button, which no class of the dark theme takes back', () => {
      const pressed = button(true);
      expect(pressed).toHaveClass('bg-primary', 'text-primary-foreground');
      // `dark:bg-…` is as specific as `aria-pressed:bg-…` and comes later: with both, dark won.
      const surfaces = [...pressed.classList].filter((name) =>
        /^(dark:|aria-pressed:)+(bg|text)-/.test(name),
      );
      expect(surfaces).toEqual([]);
      expect(button(false)).not.toHaveClass('bg-primary');
    });

    it.each([':root', '.dark'] as const)(
      'is read, and told from one not pressed, in %s',
      (theme) => {
        const page = token(theme, 'background');
        const pressed = token(theme, 'primary');
        const released = theme === '.dark' ? over(token(theme, 'input'), page, 0.3) : page;
        expect(contrast(token(theme, 'primary-foreground'), pressed)).toBeGreaterThanOrEqual(4.5);
        expect(contrast(pressed, released)).toBeGreaterThanOrEqual(3);
      },
    );
  });
});

describe('a Gantt chart', () => {
  /** The box of the chart and the pane around it are this wide; the column of titles measures nothing. */
  const WIDTH = 600;

  beforeEach(() => {
    // The 16th from Alaska to Kiritimati, whichever zone the tests run in.
    vi.useFakeTimers({ toFake: ['Date'], now: Date.UTC(2026, 11, 16, 9, 30) });
    vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(WIDTH);
  });

  async function mount(): Promise<HTMLElement> {
    const { board } = await openFirstBoard(setup([PLAN]));
    const view = viewCalled(board, 'Gantt');
    render(Gantt, {
      props: { board, view, cards: board.cards, cardHref: (id: string) => id, onOpenCard: vi.fn() },
    });
    return screen.findByTestId('gantt-scroller');
  }
  /** Scrolls the chart to `left`, as the browser says it. */
  const scrollTo = async (scroller: HTMLElement, left: number): Promise<void> => {
    scroller.scrollLeft = left;
    await fireEvent.scroll(scroller);
  };

  it('has "Today" stand out once today is scrolled out of sight, and brings it back', async () => {
    const scroller = await mount();
    // It opens with today in sight.
    expect(today()).not.toHaveAttribute('data-away');
    const left = scroller.scrollLeft;

    await scrollTo(scroller, left + WIDTH);
    expect(today()).toHaveAttribute('data-away');
    expect(today()).toHaveAccessibleName('Today, go to December 16');

    await fireEvent.click(today());
    expect(scroller.scrollLeft).toBe(left);
    await fireEvent.scroll(scroller);
    expect(today()).not.toHaveAttribute('data-away');
  });

  it('goes to the new day as soon as it is midnight for the reader', async () => {
    vi.useRealTimers();
    // 15 seconds before the 17th in the reader's time zone, which is the device's here.
    const { timeZone } = Intl.DateTimeFormat().resolvedOptions();
    const midnight = startOfDay(day('2026-12-17'), timeZone);
    vi.useFakeTimers({ now: midnight - 15_000, shouldAdvanceTime: true });
    const scroller = await mount();
    await scrollTo(scroller, scroller.scrollLeft + WIDTH);
    expect(today()).toHaveAccessibleName('Today, go to December 16');
    await vi.advanceTimersByTimeAsync(20_000);
    expect(today()).toHaveAccessibleName('Today, go to December 17');
  });

  it('copies the cards of the days in sight, not those scrolled away', async () => {
    const writeText = fakeClipboard();
    const scroller = await mount();
    const copied = async (): Promise<string[]> => {
      const before = writeText.mock.calls.length;
      await fireEvent.click(screen.getByTestId('copy-schedule'));
      await waitFor(() => {
        expect(writeText).toHaveBeenCalledTimes(before + 1);
      });
      const text = (writeText.mock.lastCall?.[0] ?? '').replace(/[^\S\n]/g, ' ');
      return text.split('\n').filter((line) => line.startsWith('- '));
    };
    // A week of days is 12 pixels a day here: 50 days are in sight, from the 30th of November.
    expect(await copied()).toEqual([
      '- **December 14 – 18** Alpha',
      '- **December 16** =1+1 \\| Beta',
    ]);
    // Thirty days on: the last of the two is out, the one of January in.
    await scrollTo(scroller, scroller.scrollLeft + 30 * 12);
    expect(await copied()).toEqual(['- **January 20, 2027** Gamma']);
  });
});
