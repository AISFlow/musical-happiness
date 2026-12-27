/**
 * The page of the reader's work: its lenses, the quick actions with what they do when they
 * fail, what a reader who may not edit sees, and what is read for it: boards of this
 * workspace alone, a few at a time, and none once nobody waits.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import MyWorkScreen from '$lib/features/my-work/MyWorkScreen.svelte';
import { cardProperty, type Card, type Container } from '$lib/logic/wire.ts';
import { BackendError, READ_ONLY_PERMISSIONS, type CardSummary } from '$lib/state/backend.ts';

import {
  parseRoute,
  routePath,
  settled,
  shownContainerId,
  workspaceIdOf,
} from '../../../src/app/route-path.ts';
import { OWNER, settle, STATUS } from '../../state/support.ts';
import { makeToday, stopClock, type TodayMade } from '../today/support.ts';

const ROW = 40;

beforeEach(() => {
  stopClock();
  // jsdom lays nothing out: a page of ten rows, more than most of these tests have.
  vi.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(10 * ROW);
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockReturnValue(ROW);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

/** Sunday the 27th: a card of the reader's that is late, one of nobody's and one that is done. */
async function world(): Promise<TodayMade & { me: string; late: Card }> {
  const made = await makeToday();
  const seeded = await made.backend.cards(made.boardId);
  await made.backend.batchDeleteCards(
    made.boardId,
    seeded.map(({ id }) => id),
  );
  const late = await made.addCard('Late', '2026-12-20', { [STATUS]: 'doing' });
  await made.addCard('Nobody', '2026-12-28', { [OWNER]: '' });
  await made.addCard('Finished', '2026-12-01', { [STATUS]: 'done' });
  await settle();
  return { ...made, me: made.workspace.me?.id ?? '', late };
}

const onOpenCard = vi.fn();
function open({ workspace, workspaceId }: TodayMade) {
  const hrefOf = (boardId: string, cardId: string) => `/${boardId}/${cardId}`;
  return render(MyWorkScreen, { props: { workspace, workspaceId, hrefOf, onOpenCard } });
}
const list = () => screen.findByTestId('my-work-list');
const titles = () => screen.queryAllByTestId('my-work-title').map((one) => one.textContent.trim());
const groups = () => screen.queryAllByTestId('my-work-group').map((one) => one.textContent.trim());
const look = (lens: string) => fireEvent.click(screen.getByTestId(`my-work-lens-${lens}`));
const press = (testId: string) => fireEvent.click(screen.getByTestId(testId));
function firstOf<T>([first]: readonly T[]): T {
  if (first === undefined) throw new Error('there is none');
  return first;
}
const stored = async ({ backend, boardId }: TodayMade, { id }: Card, property: string) =>
  cardProperty(await backend.card(boardId, id), property);
const refused = (status: 409 | 500 | 503) => new BackendError(status, { detail: 'refused' });
/** An answer that comes when the test lets it. */
function held(): { answer: () => void; asked: Promise<void> } {
  let answer: () => void = () => undefined;
  const asked = new Promise<void>((resolve) => (answer = resolve));
  return {
    answer: () => {
      answer();
    },
    asked,
  };
}

describe('the page of the reader’s work', () => {
  it('has an address of its own, in its workspace and behind no board', () => {
    const route = { kind: 'my-work', workspaceId: 'w1' } as const;
    expect(parseRoute('/w/w1/my-work', '')).toEqual(route);
    expect(parseRoute('/w/w1/my-work/more', '')).toEqual({ kind: 'unknown' });
    expect(routePath(route, '')).toBe('/w/w1/my-work');
    expect([settled(route), workspaceIdOf(route), shownContainerId(route)]).toEqual([
      route,
      'w1',
      undefined,
    ]);
  });

  it('shows each lens with its count, and arranges and narrows it', async () => {
    open(await world());
    await list();
    expect([titles(), groups()]).toEqual([['Late'], ['Overdue 1']]);
    const counts = [...document.querySelectorAll('[data-kpi] dd')].map((one) => one.textContent);
    expect(counts).toEqual(['1', '1', '1', '1']);

    await press('my-work-with-done');
    expect([titles(), groups()]).toEqual([
      ['Late', 'Finished'],
      ['Overdue 1', 'Earlier 1'],
    ]);
    await look('due');
    expect(titles()).toEqual(['Late', 'Nobody']);
    await fireEvent.change(screen.getByTestId('my-work-grouping'), { target: { value: 'status' } });
    expect(groups()).toEqual(['To do 1', 'Doing 1']);
    await look('unassigned');
    expect([titles(), groups()]).toEqual([['Nobody'], ['This week 1']]);
    await look('completed');
    expect([titles(), groups()]).toEqual([['Finished'], ['Completed 1']]);

    await fireEvent.input(screen.getByTestId('my-work-search'), { target: { value: 'nobody' } });
    expect(screen.getByTestId('my-work-lens-unassigned')).toHaveTextContent('1');
    await press('my-work-clear');
    expect(titles()).toEqual(['Finished']);
  });

  it('opens a card on its board, and leaves a new tab to the browser', async () => {
    const made = await world();
    open(made);
    await list();
    const link = screen.getByTestId('my-work-title');
    expect(link).toHaveAttribute('href', `/${made.boardId}/${made.late.id}`);
    await fireEvent.click(link, { ctrlKey: true });
    expect(onOpenCard).not.toHaveBeenCalled();
    await fireEvent.click(link);
    expect(onOpenCard).toHaveBeenCalledExactlyOnceWith(made.boardId, made.late.id);
  });
});

describe('the quick actions', () => {
  it('makes a card done, and open again in the status it had', async () => {
    const made = await world();
    open(made);
    await list();
    await press('my-work-done');
    expect(await screen.findByTestId('my-work-empty')).toBeInTheDocument();
    await waitFor(async () => {
      expect(await stored(made, made.late, STATUS)).toBe('done');
    });
    await look('completed');
    // The latest changed is first.
    expect(titles()).toEqual(['Late', 'Finished']);
    await fireEvent.click(firstOf(screen.getAllByTestId('my-work-done')));
    await waitFor(async () => {
      expect(await stored(made, made.late, STATUS)).toBe('doing');
    });
    expect(titles()).toEqual(['Finished']);
  });

  it('moves the day a card is due, and takes and gives back a card', async () => {
    const made = await world();
    open(made);
    await list();
    await look('unassigned');
    const patch = vi.spyOn(made.backend, 'patchCard');
    await press('my-work-claim');
    await waitFor(() => {
      expect(screen.getByTestId('my-work-lens-assigned')).toHaveTextContent('2');
    });
    expect(patch.mock.calls[0]?.[2]).toMatchObject({ updatedProperties: { [OWNER]: made.me } });
    await settle();
    await look('assigned');
    // What is sent says when the card was read, for the server to refuse one changed since.
    await fireEvent.click(firstOf(screen.getAllByTestId('my-work-claim')));
    expect(patch.mock.calls[1]?.[2]).toEqual({
      deletedProperties: [OWNER],
      readAt: made.late.updatedAt,
    });
    await settle();

    screen.getByTestId('my-work-reschedule').focus();
    await fireEvent.keyDown(screen.getByTestId('my-work-reschedule'), { key: 'Enter' });
    const nextWeek = await screen.findByRole('menuitem', { name: /Next week/ });
    expect(nextWeek).toHaveTextContent('January 03, 2027');
    await fireEvent.click(nextWeek);
    await waitFor(() => {
      expect(patch.mock.calls[2]?.[2]).toMatchObject({
        updatedProperties: { due: { from: '2027-01-03' } },
      });
    });
  });

  it.each([
    ['my-work-done', 500],
    ['my-work-claim', 503],
  ] as const)('takes %s back when it fails, and says so', async (action, status) => {
    const made = await world();
    open(made);
    await list();
    const { answer, asked } = held();
    const patch = vi.spyOn(made.backend, 'patchCard');
    patch.mockImplementation(() => asked.then(() => Promise.reject(refused(status))));
    await press(action);
    expect(titles()).toEqual([]);
    answer();
    await waitFor(() => {
      expect(titles()).toEqual(['Late']);
    });
    expect(made.workspace.problems).toMatchObject([{ action: 'save' }]);
    expect(await stored(made, made.late, STATUS)).toBe('doing');
  });

  // The next is after today, the 27th, which the week from the 20th is not: it is January 3.
  it('shows the next card of one that repeats, once it is done', async () => {
    const made = await world();
    await made.backend.patchCard(made.boardId, made.late.id, {
      recurrence: { every: 1, unit: 'week', anchor: 'due' },
    });
    open(made);
    await list();
    const cards = vi.spyOn(made.backend, 'cards');
    await press('my-work-done');
    await waitFor(() => {
      expect(cards).toHaveBeenCalledExactlyOnceWith(made.boardId);
      expect([titles(), groups()]).toEqual([['Late'], ['Later 1']]);
    });
  });

  it('reads the board again when the card was changed by somebody else', async () => {
    const made = await world();
    open(made);
    await list();
    await made.other.patchCard(made.boardId, made.late.id, { title: 'Renamed' });
    made.backend.failNext('patchCard', refused(409));
    await press('my-work-done');
    await waitFor(() => {
      expect(titles()).toEqual(['Renamed']);
    });
  });

  it('are none for a reader who may not edit, who sees the same cards', async () => {
    const made = await world();
    const read = made.backend.container.bind(made.backend);
    vi.spyOn(made.backend, 'container').mockImplementation(async (id) => ({
      ...(await read(id)),
      permissions: { ...READ_ONLY_PERMISSIONS },
    }));
    made.world.workspace.role = 'guest';
    open(made);
    await list();
    expect(titles()).toEqual(['Late']);
    expect(screen.getByTestId('my-work-done')).toBeDisabled();
    expect(screen.getByTestId('my-work-due')).toHaveTextContent('December 20');
    for (const action of ['my-work-claim', 'my-work-reschedule']) {
      expect(screen.queryByTestId(action)).toBeNull();
    }
  });
});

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

  it('is boards of this workspace alone, never a diary', async () => {
    const made = await world();
    for (const kind of ['diary', 'wiki', 'journal', 'course', 'trip'] as const) {
      beside(made, 1, { kind });
    }
    beside(made, 1, { isTemplate: true });
    beside(made, 1, { workspaceId: 'elsewhere' });
    const diary = vi.fn();
    Object.defineProperty(made.backend, 'diary', { get: diary });
    const reads = [vi.spyOn(made.backend, 'container'), vi.spyOn(made.backend, 'cards')];
    open(made);
    await list();
    expect(reads.map((read) => read.mock.calls)).toEqual([[[made.boardId]], [[made.boardId]]]);
    expect(diary).not.toHaveBeenCalled();
  });

  it('waits for the workspace, and begins no board once the reader has left', async () => {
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
    // Another workspace is entered: what was on its way answers to nobody.
    made.workspace.entered = 'loading';
    await settle();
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
    const made = await world();
    beside(made, 1, { title: 'Second' });
    const board = await made.backend.container(made.boardId);
    const container = vi.spyOn(made.backend, 'container');
    container.mockImplementation((id) =>
      id === made.boardId ? Promise.resolve(board) : Promise.reject(refused(500)),
    );
    const cards = vi.spyOn(made.backend, 'cards');
    open(made);
    await list();
    expect(screen.getByTestId('my-work-partly')).toHaveTextContent('Second');
    expect(titles()).toEqual(['Late']);
    container.mockClear().mockImplementation((id) => Promise.resolve({ ...board, id }));
    cards.mockResolvedValue([]);
    await press('my-work-partly-retry');
    await waitFor(() => {
      expect(screen.queryByTestId('my-work-partly')).toBeNull();
    });
    expect(container.mock.calls).toEqual([['more-1']]);
    expect(titles()).toEqual(['Late']);
    expect(screen.getByTestId('my-work-status')).toHaveTextContent('Boards: 2');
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
    cards.mockImplementation((id) =>
      Promise.resolve(
        Array.from({ length: each }, (_, at) => ({
          ...(made.late as CardSummary),
          id: `${id}-${at}`,
        })),
      ),
    );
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
});
