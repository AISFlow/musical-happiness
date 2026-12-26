/**
 * Overdue cards chosen on the hub of today and moved to another day together:
 * the day is the reader's own, each card keeps the shape of its date, the ones
 * refused are counted and stay chosen, and the next press moves those alone.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import TodayCards from '$lib/features/today/TodayCards.svelte';
import { BackendError } from '$lib/state/backend.ts';

import { makeToday, stopClock, type TodayMade } from './support.ts';

beforeEach(() => {
  localStorage.clear();
  stopClock();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const ZONE = { seoul: 'Asia/Seoul', losAngeles: 'America/Los_Angeles' };

/** The hub's cards with two that are overdue and one that is due today, ready to choose. */
async function choosing(zone = ZONE.seoul) {
  const made = await makeToday(zone);
  const today = zone === ZONE.seoul ? '2026-12-27' : '2026-12-26';
  const late = await made.addCard('Late', '2026-12-20');
  const later = await made.addCard('Later', '2026-12-22');
  const now = await made.addCard('Due now', today);
  await made.store.load();
  await waitFor(() => {
    expect(made.store.board(made.boardId)?.canEdit).toBe(true);
  });
  render(TodayCards, { store: made.store, spaceOf: () => 'Space', onOpen: vi.fn() });
  await fireEvent.click(screen.getByTestId('overdue-choose'));
  return { ...made, late, later, now };
}

const dueOf = async ({ backend, boardId }: TodayMade, cardId: string): Promise<unknown> =>
  (await backend.card(boardId, cardId)).fields.properties.due;

const outcome = (): string => screen.getByTestId('overdue-outcome').textContent.trim();

describe('moving overdue cards together', () => {
  it('offers the overdue ones alone, and moves none until one is chosen', async () => {
    await choosing();
    expect(screen.getAllByTestId('overdue-check').map((one) => one.ariaLabel)).toHaveLength(2);
    expect(screen.queryByRole('checkbox', { name: 'Select Due now' })).toBeNull();
    expect(screen.getByTestId('overdue-to-tomorrow')).toBeDisabled();
    await fireEvent.click(screen.getByTestId('overdue-all'));
    expect(screen.getByTestId('overdue-chosen')).toHaveTextContent('2 of 2 selected');
    await fireEvent.click(screen.getByTestId('overdue-clear'));
    expect(screen.getByTestId('overdue-chosen')).toHaveTextContent('0 of 2 selected');
  });

  it.each([
    [ZONE.seoul, 'today', '2026-12-27'],
    [ZONE.seoul, 'tomorrow', '2026-12-28'],
    [ZONE.seoul, 'nextMonday', '2026-12-28'],
    [ZONE.seoul, 'inAWeek', '2027-01-03'],
    [ZONE.losAngeles, 'today', '2026-12-26'],
    [ZONE.losAngeles, 'tomorrow', '2026-12-27'],
  ])('in %s, moves to %s: %s', async (zone, preset, day) => {
    const made = await choosing(zone);
    await fireEvent.click(screen.getByRole('checkbox', { name: 'Select Late' }));
    await fireEvent.click(screen.getByTestId(`overdue-to-${preset}`));
    await waitFor(() => {
      expect(outcome()).toMatch(/^Moved to .*: 1$/);
    });
    expect(await dueOf(made, made.late.id)).toEqual({ from: day });
    expect(await dueOf(made, made.later.id)).toEqual({ from: '2026-12-22' });
  });

  it('keeps a range as long as it was, due on the day it is moved to', async () => {
    const made = await choosing();
    await made.backend.patchCard(made.boardId, made.late.id, {
      updatedProperties: { due: { from: '2026-12-18', to: '2026-12-20' } },
    });
    await fireEvent.click(screen.getByRole('checkbox', { name: 'Select Late' }));
    await fireEvent.click(screen.getByTestId('overdue-to-tomorrow'));
    await waitFor(() => {
      expect(outcome()).toMatch(/: 1$/);
    });
    expect(await dueOf(made, made.late.id)).toEqual({ from: '2026-12-26', to: '2026-12-28' });
  });

  it('counts the ones refused, leaves them chosen, and moves those alone when tried again', async () => {
    const made = await choosing();
    const { backend, late, later } = made;
    const patching = backend.patchCard.bind(backend);
    const patch = vi
      .spyOn(backend, 'patchCard')
      .mockImplementation((boardId, cardId, change) =>
        cardId === late.id
          ? Promise.reject(new BackendError(409))
          : patching(boardId, cardId, change),
      );
    await fireEvent.click(screen.getByTestId('overdue-all'));
    await fireEvent.click(screen.getByTestId('overdue-to-tomorrow'));
    await waitFor(() => {
      expect(outcome()).toContain('Moved: 1. Not moved: 1.');
    });
    expect(await dueOf(made, later.id)).toEqual({ from: '2026-12-28' });
    expect(await dueOf(made, late.id)).toEqual({ from: '2026-12-20' });
    const left = screen.getByTestId('overdue-check');
    expect(left).toHaveAccessibleName('Select Late');
    expect(left).toBeChecked();

    patch.mockClear();
    patch.mockImplementation(patching);
    await fireEvent.click(screen.getByTestId('overdue-to-tomorrow'));
    await waitFor(() => {
      expect(outcome()).toMatch(/^Moved to .*: 1$/);
    });
    expect(patch.mock.calls.map(([, cardId]) => cardId)).toEqual([late.id]);
    expect(await dueOf(made, late.id)).toEqual({ from: '2026-12-28' });
    expect(within(screen.getByTestId('today-hub-cards')).queryByTestId('overdue-check')).toBeNull();
  });

  it('sends what it read of the card, so that a change made meanwhile is not written over', async () => {
    const { backend, late } = await choosing();
    const patch = vi.spyOn(backend, 'patchCard');
    await fireEvent.click(screen.getByRole('checkbox', { name: 'Select Late' }));
    await fireEvent.click(screen.getByTestId('overdue-to-today'));
    await waitFor(() => {
      expect(patch).toHaveBeenCalledOnce();
    });
    expect(patch.mock.calls[0]?.[2].readAt).toBe(late.updatedAt);
  });

  it('says how far it is while it moves them', async () => {
    const { backend } = await choosing();
    let go: () => void = () => undefined;
    const held = new Promise<void>((resolve) => {
      go = resolve;
    });
    const reading = backend.card.bind(backend);
    vi.spyOn(backend, 'card').mockImplementation(async (boardId, cardId) => {
      await held;
      return reading(boardId, cardId);
    });
    await fireEvent.click(screen.getByTestId('overdue-all'));
    await fireEvent.click(screen.getByTestId('overdue-to-today'));
    expect(outcome()).toBe('Moving 0 of 2');
    expect(screen.getByTestId('overdue-to-today')).toBeDisabled();
    go();
    await waitFor(() => {
      expect(outcome()).toMatch(/: 2$/);
    });
  });

  it('offers no card whose due date the reader may not change, and says how many there are', async () => {
    const made = await choosing();
    made.store.boards = made.store.boards.map((one) => ({ ...one, canEdit: false }));
    await waitFor(() => {
      expect(screen.getByTestId('overdue-stuck')).toHaveTextContent(': 2');
    });
    for (const check of screen.getAllByTestId('overdue-check')) expect(check).toBeDisabled();
    expect(screen.getByTestId('overdue-all')).toBeDisabled();
  });
});
