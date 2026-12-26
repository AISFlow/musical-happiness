/**
 * The limit a reader gives a column of a board (features/views/kanban/CardLimit.svelte,
 * card-limits.ts) and the keys that go between its cards (board-keys.svelte.ts), over the
 * real store and the in-memory backend. How the badge looks and how large it is
 * under a finger need a browser.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';

import {
  cardLimitOf,
  limitKey,
  MAX_CARD_LIMIT,
  parseCardLimit,
} from '$lib/features/views/kanban/card-limits.ts';
import { READ_ONLY_PERMISSIONS } from '$lib/state/backend.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import { VIEW_READER } from '$lib/state/view-looks.ts';

import { openFirstBoard, setup } from '../../state/support.ts';
import { cardCalled, PLAN, viewCalled } from '../views/plan-seed.ts';

import KanbanHarness from './KanbanHarness.svelte';

// A simulated page scrolls nothing: what asks for it is counted.
const scrollIntoView = vi.fn();
beforeAll(() => {
  Element.prototype.scrollIntoView = scrollIntoView;
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  scrollIntoView.mockClear();
});

async function mount(readOnly = false, plan = PLAN) {
  const { board } = await openFirstBoard(setup([plan]));
  localStorage.setItem(VIEW_READER, board.workspace.me?.id ?? '');
  if (readOnly) board.permissions = { ...READ_ONLY_PERMISSIONS };
  const view = viewCalled(board, 'Board');
  const onOpenCard = vi.fn();
  render(KanbanHarness, { props: { board, viewId: view.id, onOpenCard } });
  return { board, viewId: view.id, onOpenCard };
}

function within(column: string, selector: string): HTMLElement {
  const found = document.querySelector<HTMLElement>(`[data-column="${column}"] ${selector}`);
  if (!found) throw new Error(`no ${selector} in "${column}"`);
  return found;
}
const badge = (column = 'todo'): HTMLElement => within(column, '[data-card-limit]');

/** Opens the field of the limit from the menu of the column. */
async function askForLimit(column = 'todo'): Promise<HTMLInputElement> {
  const menu = within(column, '[data-column-menu]');
  await fireEvent.pointerDown(menu, { button: 0, ctrlKey: false, pointerType: 'mouse' });
  await fireEvent.click(menu, { detail: 1 });
  const line = await waitFor(() => {
    const found = document.querySelector<HTMLElement>('[data-action="limit"]');
    if (!found) throw new Error('the menu of the column offers no limit');
    return found;
  });
  await fireEvent.click(line);
  return field();
}
const field = (): Promise<HTMLInputElement> =>
  waitFor(() => {
    const found = document.querySelector<HTMLInputElement>('[data-testid="card-limit-form"] input');
    if (!found) throw new Error('no field for the limit');
    return found;
  });

async function setLimit(text: string): Promise<void> {
  const input =
    document.querySelector('[data-testid="card-limit-form"] input') ?? (await askForLimit());
  await fireEvent.input(input, { target: { value: text } });
  const form = input.closest('form');
  if (form) await fireEvent.submit(form);
}

describe('the limit of a column', () => {
  it('is a whole number a column can hold', () => {
    expect([' 5 ', '1', '999'].map(parseCardLimit)).toEqual([5, 1, MAX_CARD_LIMIT]);
    for (const text of ['', '0', '000', '-1', '2.5', '1e2', '1000', 'five', '５']) {
      expect(parseCardLimit(text)).toBeUndefined();
    }
  });

  it('is not said before one is set: the column counts its cards', async () => {
    await mount();
    expect(within('todo', '[data-column-count]')).toHaveTextContent('2');
    expect(document.querySelector('[data-card-limit]')).toBeNull();
  });

  it('warns once the column holds more, and no longer as a card leaves it', async () => {
    const { board, viewId } = await mount();
    const before = board.view(viewId);
    await setLimit('1');
    await waitFor(() => {
      expect(badge()).toHaveAttribute('data-over');
    });
    expect(badge()).toHaveTextContent('2 / 1');
    expect(badge()).toHaveAccessibleName('To do: 2 cards, over the limit of 1. Change the limit');
    expect(badge().querySelector('svg')).not.toBeNull();
    expect(document.querySelector('[data-column="todo"] [data-column-count]')).toBeNull();
    // Nobody else's board changes, and no other column.
    expect(board.view(viewId)).toBe(before);
    expect(document.querySelectorAll('[data-card-limit]')).toHaveLength(1);

    await board.setCardProperty(cardCalled(board, 'Alpha').id, 'status', 'done');
    await waitFor(() => {
      expect(badge()).not.toHaveAttribute('data-over');
    });
    expect(badge()).toHaveTextContent('1 / 1');
    expect(badge()).toHaveAccessibleName('To do: 1 of at most 1 cards. Change the limit');
    expect(badge().querySelector('svg')).toBeNull();
  });

  it('is kept on the device for the reader, changed at its badge and taken away there', async () => {
    const { board, viewId } = await mount();
    const reader = board.workspace.me?.id;
    const column = { reader, viewId, propertyId: 'status', optionId: 'todo' };
    await setLimit('3');
    await waitFor(() => {
      expect(badge()).toHaveTextContent('2 / 3');
    });
    expect(cardLimitOf(column)).toBe(3);
    expect(cardLimitOf({ ...column, reader: 'another' })).toBeUndefined();
    const kept = (): string[] => Object.keys(localStorage).filter((key) => key.includes('kanban'));
    expect(kept()).toHaveLength(1);

    await fireEvent.click(badge(), { detail: 1 });
    expect(await field()).toHaveValue('3');
    const remove = screen.getByText('Remove limit');
    await fireEvent.click(remove);
    await waitFor(() => {
      expect(document.querySelector('[data-card-limit]')).toBeNull();
    });
    expect(kept()).toEqual([]);
  });

  it('follows what another tab sets and takes away', async () => {
    const { board, viewId } = await mount();
    await setLimit('3');
    await waitFor(() => {
      expect(badge()).toHaveTextContent('2 / 3');
    });
    const key = limitKey({
      reader: board.workspace.me?.id,
      viewId,
      propertyId: 'status',
      optionId: 'todo',
    });
    expect(localStorage.getItem(key)).toBe('3');
    localStorage.setItem(key, '1');
    window.dispatchEvent(new StorageEvent('storage', { key, newValue: '1' }));
    await waitFor(() => {
      expect(badge()).toHaveTextContent('2 / 1');
    });
    cleanup();

    // With no board shown nothing hears it: it is read again as one is.
    localStorage.setItem(key, '7');
    render(KanbanHarness, { props: { board, viewId } });
    expect(badge()).toHaveTextContent('2 / 7');
  });

  it('closes its field as a column of another property takes the place of its own', async () => {
    const { board, viewId } = await mount();
    const input = await askForLimit('');
    await fireEvent.input(input, { target: { value: '4' } });
    await board.setViewFields(
      viewId,
      { groupBy: 'stage', visibleGroups: ['', 'early'] },
      'groupBy',
    );
    await waitFor(() => {
      expect(within('early', '[data-column-heading]')).toBeInTheDocument();
      expect(document.querySelector('[data-testid="card-limit-form"]')).toBeNull();
    });
    expect(document.querySelector('[data-card-limit]')).toBeNull();
  });

  it('refuses what is no limit, and says what is', async () => {
    await mount();
    const input = await askForLimit();
    await fireEvent.input(input, { target: { value: '0' } });
    expect(input).toHaveAttribute('aria-invalid', 'true');
    expect(input).toHaveAccessibleDescription('Enter a whole number from 1 to 999.');
    await setLimit('0');
    expect(document.querySelector('[data-card-limit]')).toBeNull();
    expect(input).toBeInTheDocument();
  });
});

describe('the keys of a board', () => {
  const card = (board: BoardStore, title: string): HTMLElement => {
    const found = document.querySelector<HTMLElement>(
      `[data-card="${cardCalled(board, title).id}"]`,
    );
    if (!found) throw new Error(`"${title}" is not drawn`);
    return found;
  };
  /** Presses a key on what has the focus; true when the board took it. */
  const press = async (key: string, more: KeyboardEventInit = {}): Promise<boolean> =>
    !(await fireEvent.keyDown(document.activeElement ?? document.body, { key, ...more }));

  it('go down and up a column, over its heading, and stop at its ends', async () => {
    const { board } = await mount();
    const [first, second] = [card(board, 'Alpha'), card(board, '=1+1 | Beta')];
    first.focus();
    expect(await press('ArrowDown')).toBe(true);
    expect(second).toHaveFocus();
    expect(scrollIntoView).not.toHaveBeenCalled();
    await press('ArrowDown');
    expect(second).toHaveFocus();
    expect(scrollIntoView.mock.contexts).toEqual([second]);
    await press('ArrowUp');
    await press('ArrowUp');
    expect(within('todo', '[data-column-heading]')).toHaveFocus();
    await press('ArrowDown');
    expect(first).toHaveFocus();
  });

  it('go to the card beside, and to the heading of a column without cards', async () => {
    const { board } = await mount();
    card(board, 'Alpha').focus();
    await press('ArrowRight');
    expect(card(board, 'Gamma')).toHaveFocus();
    await press('ArrowLeft');
    expect(card(board, 'Alpha')).toHaveFocus();

    await board.setCardProperty(cardCalled(board, 'Gamma').id, 'status', 'todo');
    await press('ArrowRight');
    expect(within('done', '[data-column-heading]')).toHaveFocus();
  });

  it('make a card in the column of the focus with N, on any layout, and not with a modifier', async () => {
    const { board, onOpenCard } = await mount();
    card(board, 'Gamma').focus();
    expect(await press('n', { ctrlKey: true })).toBe(false);
    expect(board.cards).toHaveLength(3);
    expect(await press('ㅜ', { code: 'KeyN' })).toBe(true);
    await waitFor(() => {
      expect(board.cards).toHaveLength(4);
    });
    expect(board.cards.at(-1)?.fields.properties.status).toBe('done');
    await waitFor(() => {
      expect(onOpenCard).toHaveBeenCalledOnce();
    });
  });

  it('make one card of an N held down', async () => {
    const { board } = await mount();
    card(board, 'Gamma').focus();
    await press('n');
    expect(await press('n', { repeat: true })).toBe(true);
    expect(await press('n', { repeat: true })).toBe(true);
    await waitFor(() => {
      expect(board.cards).toHaveLength(4);
    });
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(board.cards).toHaveLength(4);
  });

  it('make no card while the column is carried by the keyboard', async () => {
    const { board, onOpenCard } = await mount();
    const heading = (): HTMLElement => within('todo', '[data-column-heading]');
    heading().focus();
    await press(' ');
    await waitFor(() => {
      expect(heading()).toHaveAttribute('data-drag-carried');
      expect(heading()).toHaveFocus();
    });
    expect(await press('n')).toBe(false);
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(board.cards).toHaveLength(3);
    expect(onOpenCard).not.toHaveBeenCalled();

    // Put down again, the key is the column's.
    await press('Escape');
    await waitFor(() => {
      expect(heading()).not.toHaveAttribute('data-drag-carried');
    });
    heading().focus();
    await press('n');
    await waitFor(() => {
      expect(board.cards).toHaveLength(4);
    });
  });

  it('go by the order of a long column, to cards it has not drawn', async () => {
    const [seed] = PLAN.cards;
    if (!seed) throw new Error('the plan has no card');
    const many = Array.from({ length: 200 }, (_, at) => ({
      ...seed,
      id: `m${at}`,
      title: `Card ${at}`,
      fields: { ...seed.fields, order: `V${String(at).padStart(3, '0')}V` },
    }));
    const { board } = await mount(false, { ...PLAN, cards: many });
    const drawn = (title: string): HTMLElement | null =>
      document.querySelector(`[data-card="${cardCalled(board, title).id}"]`);
    expect(drawn('Card 0')).not.toBeNull();
    expect(drawn('Card 199')).toBeNull();

    // At the far end of the column, what is near its start is not drawn.
    const list = within('todo', '[data-column-cards]');
    const whole = list.querySelector<HTMLElement>(':scope > [aria-hidden]')?.style.height ?? '';
    list.scrollTop = parseFloat(whole) - 100;
    await fireEvent.scroll(list);
    await waitFor(() => {
      expect(drawn('Card 199')).not.toBeNull();
      expect(drawn('Card 0')).toBeNull();
    });
    within('todo', '[data-column-heading]').focus();
    await press('ArrowDown');
    expect(drawn('Card 0')).toHaveFocus();
    for (let step = 1; step <= 12; step += 1) await press('ArrowDown', { repeat: step > 1 });
    expect(drawn('Card 12')).toHaveFocus();
  });

  it('are left to a button inside a card, and make nothing for a reader', async () => {
    const { board } = await mount();
    const menu = within('todo', '[data-card-menu], [data-column-menu]');
    menu.focus();
    await fireEvent.keyDown(menu, { key: 'ArrowRight' });
    expect(menu).toHaveFocus();
    cleanup();

    const reading = await mount(true);
    card(reading.board, 'Alpha').focus();
    expect(await press('n')).toBe(false);
    await press('ArrowRight');
    expect(card(reading.board, 'Gamma')).toHaveFocus();
    expect(reading.board.cards).toHaveLength(board.cards.length);
  });
});
