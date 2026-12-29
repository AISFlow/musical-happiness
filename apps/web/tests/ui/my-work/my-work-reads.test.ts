/**
 * What is read for the page of the reader's work: boards of this workspace alone, a few at a
 * time and no more than there is room for, none once nobody waits; and of several readings of
 * a board, the one that counts.
 */
import { fireEvent, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';

import type { Card, Container } from '$lib/logic/wire.ts';
import { BackendError, type CardSummary } from '$lib/state/backend.ts';

import { settle } from '../../state/support.ts';
import type { TodayMade } from '../today/support.ts';

import { firstOf, groups, held, list, open, press, refused, titles, world } from './support.ts';

describe('what is read', () => {
  /** The board there is, as `count` more of its kind that `change` makes something else. */
  function beside({ workspace }: TodayMade, count: number, change: Partial<Container> = {}) {
    const first = firstOf(workspace.containers);
    const more = Array.from({ length: count }, (_, at) => ({
      ...first,
      id: `more-${workspace.containers.length + at}`,
      ...change,
    }));
    workspace.containers = [...workspace.containers, ...more];
  }

  /** As many cards as asked for, all like the one that is late. */
  const like = ({ late }: { late: Card }, count: number, of = 'c'): CardSummary[] =>
    Array.from({ length: count }, (_, at) => ({ ...(late as CardSummary), id: `${of}-${at}` }));

  /** A second board beside the first, whose reading fails. */
  async function failing() {
    const made = await world();
    beside(made, 1, { title: 'Second' });
    const board = await made.backend.container(made.boardId);
    const read = (id: string) =>
      id === made.boardId ? Promise.resolve(board) : Promise.reject(refused(500));
    const container = vi.spyOn(made.backend, 'container').mockImplementation(read);
    return { ...made, board, read, container, cards: vi.spyOn(made.backend, 'cards') };
  }

  it('is boards of this workspace alone, never a diary', async () => {
    const made = await world();
    const others = ['diary', 'wiki', 'journal', 'course', 'trip'] as const;
    for (const kind of others) beside(made, 1, { kind });
    beside(made, 1, { isTemplate: true });
    beside(made, 1, { workspaceId: 'elsewhere' });
    const diary = vi.fn();
    Object.defineProperty(made.backend, 'diary', { get: diary });
    const reads = [vi.spyOn(made.backend, 'container'), vi.spyOn(made.backend, 'cards')];
    open(made);
    await list();
    for (const read of reads) expect(read.mock.calls.map(([id]) => id)).toEqual([made.boardId]);
    expect(diary).not.toHaveBeenCalled();
  });

  it('waits for the workspace, and gives up what is on its way once the reader has left', async () => {
    const made = await world();
    beside(made, 6);
    const cards = vi.spyOn(made.backend, 'cards');
    const board = await made.backend.container(made.boardId);
    vi.spyOn(made.backend, 'container').mockResolvedValue(board);
    const { answer, asked } = held();
    cards.mockImplementation(() => asked.then(() => []));
    made.workspace.entered = 'loading';
    open(made);
    await settle();
    expect(cards).not.toHaveBeenCalled();
    expect(screen.getByTestId('my-work-loading')).toBeInTheDocument();
    made.workspace.entered = 'ready';
    await settle();
    expect(cards).toHaveBeenCalledTimes(3);
    const { limit, signal } = cards.mock.calls[0]?.[1] ?? {};
    expect([limit, signal?.aborted]).toEqual([10_001, false]);
    // Another workspace is entered: what was on its way answers to nobody.
    made.workspace.entered = 'loading';
    await settle();
    expect(signal?.aborted).toBe(true);
    answer();
    await settle();
    expect(cards).toHaveBeenCalledTimes(3);
    expect(screen.getByTestId('my-work-loading')).toBeInTheDocument();
  });

  it('says that the workspace did not open, and tries again', async () => {
    const made = await world();
    const enter = vi.spyOn(made.workspace, 'enter').mockResolvedValue();
    made.workspace.entered = 'failed';
    open(made);
    await press('my-work-enter-failed-retry');
    expect(enter).toHaveBeenCalledExactlyOnceWith(made.workspaceId, true);
  });

  it('names a board that failed beside the others, and reads that one again', async () => {
    const made = await failing();
    const { board, container, cards } = made;
    open(made);
    await list();
    expect(screen.getByTestId('my-work-partly')).toHaveTextContent('Second');
    expect(titles()).toEqual(['Late']);
    container.mockClear().mockImplementation((id) => Promise.resolve({ ...board, id }));
    cards.mockResolvedValue([]);
    beside(made, 1, { title: 'Made meanwhile' });
    await press('my-work-partly-retry');
    await settle();
    expect(screen.queryByTestId('my-work-partly')).toBeNull();
    expect(container.mock.calls).toEqual([['more-1']]);
    expect(titles()).toEqual(['Late']);
    expect(screen.getByTestId('my-work-status')).toHaveTextContent('Boards: 2');
    expect(screen.getByTestId('my-work-cut')).toHaveTextContent('Boards left out: 1.');
  });

  it.each([
    ['forty boards', 1, 40, 40],
    // Thirty-four boards are ten thousand cards; two more are on their way by then.
    ['ten thousand cards', 300, 36, 10_000],
  ])('stops at %s, and says what is left out', async (_, each, asked, shown) => {
    const made = await world();
    beside(made, 44);
    const board = await made.backend.container(made.boardId);
    const container = vi.spyOn(made.backend, 'container');
    container.mockImplementation((id) => Promise.resolve({ ...board, id }));
    const cards = vi.spyOn(made.backend, 'cards');
    cards.mockImplementation((id) => Promise.resolve(like(made, each, id)));
    open(made);
    await list();
    expect(cards.mock.calls.length).toBeLessThanOrEqual(asked);
    const cut = screen.getByTestId('my-work-cut');
    expect(cut).toHaveTextContent(`Boards left out: ${45 - cards.mock.calls.length}.`);
    expect(cut.textContent.includes('Only the first 10000 cards')).toBe(shown === 10_000);
    expect(screen.getByTestId('my-work-status')).toHaveTextContent(`Cards: ${shown}`);
    // Those in sight alone are in the page.
    expect(screen.getAllByTestId('my-work-row').length).toBeLessThan(30);
  });

  it.each([
    ['a refresh', () => press('my-work-refresh')],
    [
      'a reading of the board',
      () => fireEvent.click(screen.getByRole('checkbox', { name: /Done: Late/ })),
    ],
  ])('keeps the next card of one done while %s was on its way', async (_, begin) => {
    const made = await world();
    const recurrence = { every: 1, unit: 'week', anchor: 'due' } as const;
    const second = await made.addCard('Second', '2026-12-20');
    for (const { id } of [made.late, second]) {
      await made.backend.patchCard(made.boardId, id, { recurrence });
    }
    open(made);
    await list();
    const read = made.backend.cards.bind(made.backend);
    const { answer, asked } = held();
    // The board as it was before the second card is done, answered after it.
    vi.spyOn(made.backend, 'cards').mockImplementationOnce(async (id) => {
      const old = await read(id);
      await asked;
      return old;
    });
    await begin();
    await settle();
    await fireEvent.click(screen.getByRole('checkbox', { name: /Done: Second/ }));
    await settle();
    expect(groups()).toContainEqual(expect.stringContaining('Later'));
    const shown = [titles(), groups()];
    answer();
    await settle();
    expect([titles(), groups()]).toEqual(shown);
  });

  it('still names a board that failed when there is no room to read it again', async () => {
    const made = await failing();
    const { container, cards, read } = made;
    const late = made.late as CardSummary;
    // A template takes the place of the card that would have said there are more.
    const template = { ...late, id: 't', fields: { ...late.fields, isTemplate: true } };
    cards.mockResolvedValue([template, ...like(made, 10_000)]);
    open(made);
    await list();
    expect(screen.getByTestId('my-work-cut')).toHaveTextContent('Only the first 10000 cards');
    await press('my-work-partly-retry');
    await settle();
    expect(container).toHaveBeenCalledTimes(2);
    expect(screen.getByTestId('my-work-partly')).toHaveTextContent('Second');

    // While everything is read again, so is what failed: trying that again cuts nothing short.
    const { answer, asked } = held();
    container.mockImplementation((id) => asked.then(() => read(id)));
    cards.mockResolvedValue([late]);
    await press('my-work-refresh');
    await press('my-work-partly-retry');
    answer();
    await settle();
    expect(container).toHaveBeenCalledTimes(4);
    expect(screen.getByTestId('my-work-status')).toHaveTextContent('Cards: 1 · Boards: 1');
  });

  it('keeps the focus when all that failed is read again, and fails or not', async () => {
    const made = await world();
    const container = vi.spyOn(made.backend, 'container');
    container.mockRejectedValueOnce(refused(500)).mockRejectedValueOnce(refused(500));
    open(made);
    await settle();
    for (const there of ['my-work-refresh', 'my-work-lens-assigned']) {
      screen.getByTestId('my-work-failed-retry').focus();
      await press('my-work-failed-retry');
      await settle();
      expect(screen.getByTestId(there)).toHaveFocus();
    }
  });

  it('leaves it to the shell when the organization asks for its sign-on', async () => {
    const made = await world();
    const closed = new BackendError(401, { reason: 'sso_required', orgId: 'org' });
    vi.spyOn(made.backend, 'container').mockRejectedValue(closed);
    const ends = vi.spyOn(made.workspace, 'ends');
    open(made);
    await settle();
    expect(ends).toHaveBeenCalledWith(closed, true);
  });
});
