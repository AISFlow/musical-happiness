/**
 * `DayPicker.svelte`: all-day and timed dates turned into one another, with the
 * start and end on the wall clock, and drafts that are dropped, not written, when
 * the board or the property under them changes.
 */
import { cleanup, fireEvent, render, screen, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import DayPicker from '$lib/features/views/calendar/DayPicker.svelte';
import { Placed } from '$lib/features/views/calendar/placed.ts';
import { cardProperty, type PropertyTemplate } from '$lib/logic/wire.ts';
import { READ_ONLY_PERMISSIONS } from '$lib/state/backend.ts';

import { at } from '../../support/zones.ts';

import { day, DUE, makeDatedBoard, SEOUL } from './dated-board.ts';

afterEach(cleanup);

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

  it('anchors End time to startDay when editing 23:30–24:00 to 14:00–15:00 or 23:30–23:45 and on 23:xx default-duration cards', async () => {
    const { board } = await makeDatedBoard();
    const midnightCard = await board.createCard({
      title: 'Late slot',
      properties: {
        due: {
          from: at('Asia/Seoul', 2026, 11, 10, 23, 30),
          to: at('Asia/Seoul', 2026, 11, 11, 0, 0),
        },
      },
    });
    const noEndCard = await board.createCard({
      title: 'Late default',
      properties: { due: { from: at('Asia/Seoul', 2026, 11, 10, 23, 15) } },
    });
    if (!midnightCard || !noEndCard) throw new Error('cards not created');
    const days = [day('2026-11-10'), day('2026-11-11')];

    // Case 1: 23:30–24:00 -> 14:00–15:00 on Nov 10 (not Nov 11 15:00).
    let placed = new Placed(board.realCards, DUE, SEOUL, 'en-US', days);
    render(DayPicker, {
      cardId: midnightCard.id,
      open: true,
      board,
      placed,
      template: DUE,
      selected: day('2026-11-10'),
      today: day('2026-11-10'),
      sheet: true,
      onmoved: vi.fn(),
      onclosed: vi.fn(),
    });
    await tick();

    const startGroup = screen.getByRole('group', { name: 'Start time' });
    const endGroup = screen.getByRole('group', { name: 'End time' });
    await fireEvent.change(within(startGroup).getByRole('combobox', { name: 'Hour' }), {
      target: { value: '14' },
    });
    await fireEvent.change(within(startGroup).getByRole('combobox', { name: 'Minute' }), {
      target: { value: '0' },
    });
    await fireEvent.change(within(endGroup).getByRole('combobox', { name: 'Hour' }), {
      target: { value: '15' },
    });
    await fireEvent.change(within(endGroup).getByRole('combobox', { name: 'Minute' }), {
      target: { value: '0' },
    });
    await fireEvent.click(screen.getByTestId('day-picker-apply'));
    await tick();
    const after1 = board.card(midnightCard.id);
    expect(after1 && cardProperty(after1, 'due')).toEqual({
      from: at('Asia/Seoul', 2026, 11, 10, 14, 0),
      to: at('Asia/Seoul', 2026, 11, 10, 15, 0),
    });
    cleanup();

    // Case 2: 23:30–24:00 -> 23:30–23:45 on Nov 10.
    await board.setCardProperty(midnightCard.id, 'due', {
      from: at('Asia/Seoul', 2026, 11, 10, 23, 30),
      to: at('Asia/Seoul', 2026, 11, 11, 0, 0),
    });
    placed = new Placed(board.realCards, DUE, SEOUL, 'en-US', days);
    render(DayPicker, {
      cardId: midnightCard.id,
      open: true,
      board,
      placed,
      template: DUE,
      selected: day('2026-11-10'),
      today: day('2026-11-10'),
      sheet: true,
      onmoved: vi.fn(),
      onclosed: vi.fn(),
    });
    await tick();
    const end2 = screen.getByRole('group', { name: 'End time' });
    await fireEvent.change(within(end2).getByRole('combobox', { name: 'Hour' }), {
      target: { value: '23' },
    });
    await fireEvent.change(within(end2).getByRole('combobox', { name: 'Minute' }), {
      target: { value: '45' },
    });
    await fireEvent.click(screen.getByTestId('day-picker-apply'));
    await tick();
    const after2 = board.card(midnightCard.id);
    expect(after2 && cardProperty(after2, 'due')).toEqual({
      from: at('Asia/Seoul', 2026, 11, 10, 23, 30),
      to: at('Asia/Seoul', 2026, 11, 10, 23, 45),
    });
    cleanup();

    // Case 3: 23:15 (no `to`) -> 23:15–23:45 on Nov 10.
    placed = new Placed(board.realCards, DUE, SEOUL, 'en-US', days);
    render(DayPicker, {
      cardId: noEndCard.id,
      open: true,
      board,
      placed,
      template: DUE,
      selected: day('2026-11-10'),
      today: day('2026-11-10'),
      sheet: true,
      onmoved: vi.fn(),
      onclosed: vi.fn(),
    });
    await tick();
    const end3 = screen.getByRole('group', { name: 'End time' });
    await fireEvent.change(within(end3).getByRole('combobox', { name: 'Hour' }), {
      target: { value: '23' },
    });
    await fireEvent.change(within(end3).getByRole('combobox', { name: 'Minute' }), {
      target: { value: '45' },
    });
    await fireEvent.click(screen.getByTestId('day-picker-apply'));
    await tick();
    const after3 = board.card(noEndCard.id);
    expect(after3 && cardProperty(after3, 'due')).toEqual({
      from: at('Asia/Seoul', 2026, 11, 10, 23, 15),
      to: at('Asia/Seoul', 2026, 11, 10, 23, 45),
    });
  });

  it('preserves multi-day all-day end date when converting to Timed and keeps draft intact across unrelated board updates', async () => {
    const { board } = await makeDatedBoard();
    const multi = await board.createCard({
      title: 'Conference',
      properties: { due: { from: '2026-11-10', to: '2026-11-12' } },
    });
    if (!multi) throw new Error('card not created');
    const days = [day('2026-11-10'), day('2026-11-11'), day('2026-11-12')];
    const placed1 = new Placed(board.realCards, DUE, SEOUL, 'en-US', days);

    const view = render(DayPicker, {
      cardId: multi.id,
      open: true,
      board,
      placed: placed1,
      template: DUE,
      selected: day('2026-11-10'),
      today: day('2026-11-10'),
      sheet: true,
      onmoved: vi.fn(),
      onclosed: vi.fn(),
    });
    await tick();

    await fireEvent.click(screen.getByTestId('day-picker-mode-timed'));
    await tick();
    const endGroup = screen.getByRole('group', { name: 'End time' });
    await fireEvent.change(within(endGroup).getByRole('combobox', { name: 'Hour' }), {
      target: { value: '17' },
    });

    // Simulate an unrelated WebSocket/board update rebuilding `Placed` while the draft is open.
    const alpha = board.realCards.find((c) => c.title === 'Alpha');
    if (!alpha) throw new Error('Alpha missing');
    await board.setCardProperty(alpha.id, 'due', { from: '2026-11-15' });
    const placed2 = new Placed(board.realCards, DUE, SEOUL, 'en-US', days);
    await view.rerender({
      cardId: multi.id,
      open: true,
      board,
      placed: placed2,
      template: DUE,
      selected: day('2026-11-10'),
      today: day('2026-11-10'),
      sheet: true,
      onmoved: vi.fn(),
      onclosed: vi.fn(),
    });
    await tick();

    // Draft remained timed with 17:00 end and Apply visible; applying preserves Nov 12 end date.
    expect(screen.getByTestId('day-picker-mode-timed')).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByTestId('day-picker-apply')).toBeVisible();
    await fireEvent.click(screen.getByTestId('day-picker-apply'));
    await tick();

    const updatedMulti = board.card(multi.id);
    expect(updatedMulti && cardProperty(updatedMulti, 'due')).toEqual({
      from: at('Asia/Seoul', 2026, 11, 10, 9, 0),
      to: at('Asia/Seoul', 2026, 11, 12, 17, 0),
    });
  });

  it('refuses DayPicker draft commits when board becomes read-only', async () => {
    const { board } = await makeDatedBoard();
    const alpha = board.realCards.find((c) => c.title === 'Alpha');
    if (!alpha) throw new Error('Alpha missing');
    const days = [day('2026-11-10')];
    const placed = new Placed(board.realCards, DUE, SEOUL, 'en-US', days);

    render(DayPicker, {
      cardId: alpha.id,
      open: true,
      board,
      placed,
      template: DUE,
      selected: day('2026-11-10'),
      today: day('2026-11-10'),
      sheet: true,
      onmoved: vi.fn(),
      onclosed: vi.fn(),
    });
    await tick();
    await fireEvent.click(screen.getByTestId('day-picker-mode-timed'));
    await tick();

    // Revoke edit permission mid-session (TOCTOU).
    board.members = board.members.map((member) => ({
      ...member,
      role: 'viewer',
      effectiveRole: 'viewer',
    }));
    board.permissions = { ...READ_ONLY_PERMISSIONS };
    await fireEvent.click(screen.getByTestId('day-picker-apply'));
    await tick();
    const currentAlpha = board.card(alpha.id);
    expect(currentAlpha && cardProperty(currentAlpha, 'due')).toEqual({ from: '2026-11-10' });
  });

  it('resets unapplied DayPicker draft when switching view.fields.dateProperty instead of writing stale dates into the new property', async () => {
    const startProp: PropertyTemplate = { id: 'start', name: 'Start', type: 'date', options: [] };
    const { board } = await makeDatedBoard();
    if (!board.board) throw new Error('missing board');
    board.board.cardProperties = [...board.board.cardProperties, startProp];
    const alpha = board.realCards.find((c) => c.title === 'Alpha');
    if (!alpha) throw new Error('Alpha missing');
    await board.setCardProperty(alpha.id, 'start', { from: '2026-11-20' });
    const days = [day('2026-11-10'), day('2026-11-20')];

    const placedDue = new Placed(board.realCards, DUE, SEOUL, 'en-US', days);
    const view = render(DayPicker, {
      cardId: alpha.id,
      open: true,
      board,
      placed: placedDue,
      template: DUE,
      selected: day('2026-11-10'),
      today: day('2026-11-10'),
      sheet: true,
      onmoved: vi.fn(),
      onclosed: vi.fn(),
    });
    await tick();

    // Edit draft on `due` (`2026-11-10` -> Timed 14:00–15:00) without applying.
    await fireEvent.click(screen.getByTestId('day-picker-mode-timed'));
    await tick();
    const startGroup = screen.getByRole('group', { name: 'Start time' });
    await fireEvent.change(within(startGroup).getByRole('combobox', { name: 'Hour' }), {
      target: { value: '14' },
    });
    expect(screen.getByTestId('day-picker-apply')).toBeVisible();

    // Switch the calendar's active date property (`view.fields.dateProperty`) to `start`.
    const placedStart = new Placed(board.realCards, startProp, SEOUL, 'en-US', days);
    await view.rerender({
      cardId: alpha.id,
      open: true,
      board,
      placed: placedStart,
      template: startProp,
      selected: day('2026-11-20'),
      today: day('2026-11-10'),
      sheet: true,
      onmoved: vi.fn(),
      onclosed: vi.fn(),
    });
    await tick();

    // Draft resets cleanly to `start` (All-day `2026-11-20`, Apply hidden, no stale write).
    expect(screen.getByTestId('day-picker-mode-allday')).toHaveAttribute('aria-pressed', 'true');
    expect(screen.queryByTestId('day-picker-apply')).toBeNull();
    let current = board.card(alpha.id);
    expect(current && cardProperty(current, 'due')).toEqual({ from: '2026-11-10' });
    expect(current && cardProperty(current, 'start')).toEqual({ from: '2026-11-20' });

    // Editing and applying on `start` uses `2026-11-20` (not stale `due` 2026-11-10 14:00)
    // and leaves `due` untouched.
    await fireEvent.click(screen.getByTestId('day-picker-mode-timed'));
    await tick();
    await fireEvent.click(screen.getByTestId('day-picker-apply'));
    await tick();
    current = board.card(alpha.id);
    expect(current && cardProperty(current, 'due')).toEqual({ from: '2026-11-10' });
    expect(current && cardProperty(current, 'start')).toEqual({
      from: at('Asia/Seoul', 2026, 11, 20, 9, 0),
      to: at('Asia/Seoul', 2026, 11, 20, 10, 0),
    });
  });
});
