/**
 * UI and state tests for `TimeGrid.svelte`, `DayPicker.svelte` (all-day <->
 * timed switching with start/end wall-clock times), and undoable time writes
 * (`moveCardTime`, `resizeCardTime`, `writeDateValue`).
 */
import { cleanup, fireEvent, render, screen, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import DayPicker from '$lib/features/views/calendar/DayPicker.svelte';
import TimeGrid from '$lib/features/views/calendar/TimeGrid.svelte';
import { Placed } from '$lib/features/views/calendar/placed.ts';
import {
  HOUR_HEIGHT_PX,
  INITIAL_SCROLL_HOUR,
  buildTimeGridLayout,
} from '$lib/features/views/calendar/time-grid-layout.ts';
import {
  moveCardTime,
  resizeCardTime,
  writeDateValue,
} from '$lib/features/views/calendar/write.ts';
import type { CalendarDate, DateValue } from '$lib/logic/dates.ts';
import type { Regional } from '$lib/logic/regional.ts';
import { cardProperty, type PropertyTemplate } from '$lib/logic/wire.ts';

import { openFirstBoard, setup, SMALL } from '../../state/support.ts';
import { at } from '../../support/zones.ts';

const DUE: PropertyTemplate = { id: 'due', name: 'Due', type: 'date', options: [] };
const day = (text: string): CalendarDate => text as CalendarDate;
const SEOUL: Regional = { timeZone: 'Asia/Seoul', weekStart: 7, hourCycle: 'h23' };

afterEach(() => {
  cleanup();
});

async function makeDatedBoard() {
  const template = structuredClone(SMALL);
  template.board.cardProperties.push(DUE);
  const [alpha, beta] = template.cards;
  if (!alpha || !beta) throw new Error('missing seed cards');
  alpha.fields.properties.due = { from: '2026-11-10' };
  beta.fields.properties.due = {
    from: at('Asia/Seoul', 2026, 11, 10, 9, 0),
    to: at('Asia/Seoul', 2026, 11, 10, 10, 30),
  };
  return openFirstBoard(setup([template]));
}

describe('TimeGrid component', () => {
  it('renders 24 hours, initializes scroll to 08:00, pins all-day cards, packs overlapping timed cards, and draws the live now line', async () => {
    const { board } = await makeDatedBoard();
    const extra = await board.createCard({
      title: 'Overlap',
      properties: {
        due: {
          from: at('Asia/Seoul', 2026, 11, 10, 9, 30),
          to: at('Asia/Seoul', 2026, 11, 10, 11, 0),
        },
      },
    });
    if (!extra) throw new Error('card not created');

    const days = [day('2026-11-10'), day('2026-11-11'), day('2026-11-12')];
    const placed = new Placed(board.realCards, DUE, SEOUL, 'en-US', days);
    const layout = buildTimeGridLayout(board.realCards, placed.spans, DUE, days, SEOUL.timeZone);
    const onCreateTime = vi.fn<(date: CalendarDate, value: DateValue) => void>();

    render(TimeGrid, {
      days,
      scale: 'week-time',
      narrow: true,
      placed,
      layout,
      today: day('2026-11-10'),
      selected: day('2026-11-10'),
      nowMs: at('Asia/Seoul', 2026, 11, 10, 14, 25),
      finger: false,
      editable: true,
      board,
      cardHref: (id) => `#${id}`,
      onOpenCard: vi.fn(),
      onselect: vi.fn(),
      onmoveDay: vi.fn(),
      onscale: vi.fn(),
      onCreateTime,
    });

    const scroll = screen.getByTestId('timegrid-scroll');
    expect(scroll.scrollTop).toBe(INITIAL_SCROLL_HOUR * HOUR_HEIGHT_PX);
    expect(screen.getByTestId('time-grid')).toHaveAttribute('data-days', '3');
    expect(screen.getByTestId('timegrid-density')).toBeVisible();

    // All-day strip pins Alpha (`Point::Date`).
    const allDay = screen.getByTestId('timegrid-allday');
    expect(within(allDay).getByText('Alpha')).toBeVisible();

    // Overlapping Beta (09:00–10:30) and Overlap (09:30–11:00) split into 2 columns.
    const col = document.querySelector<HTMLElement>('[data-time-column="2026-11-10"]');
    if (!col) throw new Error('missing time column');
    const blocks = [...col.querySelectorAll<HTMLElement>('[data-time-block]')];
    expect(blocks).toHaveLength(2);
    expect(blocks.map((el) => el.dataset.cols)).toEqual(['2', '2']);
    expect(new Set(blocks.map((el) => el.dataset.col))).toEqual(new Set(['0', '1']));

    // Current-time red indicator matches 14:25 in Asia/Seoul (865 min).
    const nowBar = screen.getByTestId('timegrid-now');
    expect(nowBar).toHaveAttribute('data-minute', String(14 * 60 + 25));

    // Clicking an empty slot creates a 1-hour timed card snapped to 30-minute boundary.
    vi.spyOn(col, 'getBoundingClientRect').mockReturnValue({
      x: 0,
      y: 0,
      top: 0,
      left: 0,
      right: 200,
      bottom: 1440,
      width: 200,
      height: 1440,
      toJSON: () => ({}),
    });
    await fireEvent.click(col, { clientY: 11 * 60 + 20 });
    expect(onCreateTime).toHaveBeenCalledWith(day('2026-11-10'), {
      from: { instant: at('Asia/Seoul', 2026, 11, 10, 11, 0) },
      to: { instant: at('Asia/Seoul', 2026, 11, 10, 12, 0) },
    });
  });

  it('hides resize handles and ignores empty slot clicks when read-only', async () => {
    const { board } = await makeDatedBoard();
    const days = [day('2026-11-10')];
    const placed = new Placed(board.realCards, DUE, SEOUL, 'en-US', days);
    const layout = buildTimeGridLayout(board.realCards, placed.spans, DUE, days, SEOUL.timeZone);
    const onCreateTime = vi.fn();

    render(TimeGrid, {
      days,
      scale: 'day-time',
      narrow: false,
      placed,
      layout,
      today: day('2026-11-10'),
      selected: day('2026-11-10'),
      nowMs: at('Asia/Seoul', 2026, 11, 10, 10, 0),
      finger: false,
      editable: false,
      board,
      cardHref: (id) => `#${id}`,
      onOpenCard: vi.fn(),
      onselect: vi.fn(),
      onmoveDay: vi.fn(),
      onscale: vi.fn(),
      onCreateTime,
    });

    expect(document.querySelectorAll('[data-time-resize]')).toHaveLength(0);
    expect(document.querySelectorAll('[data-new-card]')).toHaveLength(0);
    const col = document.querySelector<HTMLElement>('[data-time-column="2026-11-10"]');
    if (!col) throw new Error('missing column');
    await fireEvent.click(col, { clientY: 600 });
    expect(onCreateTime).not.toHaveBeenCalled();
  });
});

describe('DayPicker all-day <-> timed switching', () => {
  it('converts an all-day card to a timed range and back in single undoable writes', async () => {
    const { board, workspace } = await makeDatedBoard();
    const alpha = board.realCards.find((c) => c.title === 'Alpha');
    if (!alpha) throw new Error('Alpha missing');
    const days = [day('2026-11-10')];
    const placed = new Placed(board.realCards, DUE, SEOUL, 'en-US', days);
    const onmoved = vi.fn();

    render(DayPicker, {
      cardId: alpha.id,
      open: true,
      board,
      placed,
      template: DUE,
      selected: day('2026-11-10'),
      today: day('2026-11-10'),
      sheet: true,
      onmoved,
      onclosed: vi.fn(),
    });
    await tick();

    // Switch Alpha from All-day to Timed.
    await fireEvent.click(screen.getByTestId('day-picker-mode-timed'));
    await tick();

    const startGroup = screen.getByRole('group', { name: 'Start time' });
    const endGroup = screen.getByRole('group', { name: 'End time' });
    await fireEvent.change(within(startGroup).getByRole('combobox', { name: 'Hour' }), {
      target: { value: '13' },
    });
    await fireEvent.change(within(endGroup).getByRole('combobox', { name: 'Hour' }), {
      target: { value: '15' },
    });
    await fireEvent.change(within(endGroup).getByRole('combobox', { name: 'Minute' }), {
      target: { value: '30' },
    });
    await fireEvent.click(screen.getByTestId('day-picker-apply'));
    await tick();

    const updated = board.card(alpha.id);
    expect(updated && cardProperty(updated, 'due')).toEqual({
      from: at('Asia/Seoul', 2026, 11, 10, 13, 0),
      to: at('Asia/Seoul', 2026, 11, 10, 15, 30),
    });
    await vi.waitFor(() => {
      expect(onmoved).toHaveBeenCalledWith(day('2026-11-10'));
    });

    // One undo restores Alpha back to all-day `2026-11-10`.
    await workspace.undoLast();
    const restored = board.card(alpha.id);
    expect(restored && cardProperty(restored, 'due')).toEqual({ from: '2026-11-10' });
  });
});

describe('undoable time-grid writes (write.ts)', () => {
  it('moves and resizes timed cards and reverts each in one undo step', async () => {
    const { board, workspace } = await makeDatedBoard();
    const beta = board.realCards.find((c) => c.title === 'Beta');
    if (!beta) throw new Error('Beta missing');
    const dueOf = () => {
      const current = board.card(beta.id);
      if (!current) throw new Error('Beta missing');
      return cardProperty(current, 'due');
    };

    expect(
      await moveCardTime(board, beta, DUE, day('2026-11-12'), 14 * 60 + 15, 'Asia/Seoul'),
    ).toBe(true);
    expect(dueOf()).toEqual({
      from: at('Asia/Seoul', 2026, 11, 12, 14, 15),
      to: at('Asia/Seoul', 2026, 11, 12, 15, 45),
    });

    const movedBeta = board.card(beta.id);
    if (!movedBeta) throw new Error('Beta missing');
    expect(
      await resizeCardTime(board, movedBeta, DUE, day('2026-11-12'), 17 * 60, 'Asia/Seoul'),
    ).toBe(true);
    expect(dueOf()).toEqual({
      from: at('Asia/Seoul', 2026, 11, 12, 14, 15),
      to: at('Asia/Seoul', 2026, 11, 12, 17, 0),
    });

    await workspace.undoLast();
    expect(dueOf()).toEqual({
      from: at('Asia/Seoul', 2026, 11, 12, 14, 15),
      to: at('Asia/Seoul', 2026, 11, 12, 15, 45),
    });

    const resizedBeta = board.card(beta.id);
    if (!resizedBeta) throw new Error('Beta missing');
    expect(
      await writeDateValue(board, resizedBeta, DUE, { from: { date: day('2026-11-12') } }),
    ).toBe(true);
    expect(dueOf()).toEqual({ from: '2026-11-12' });
  });
});
