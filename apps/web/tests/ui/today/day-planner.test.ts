/**
 * The plan of the day on the hub of today: opened from its button, filled from
 * today's list, changed on its rows, kept in this browser for one reader,
 * workspace and day, the same in every tab, and as it was where the browser
 * does not keep a change.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { focusSession } from '$lib/features/today/focus-session.svelte.ts';
import TodayTools from '$lib/features/today/TodayTools.svelte';
import { keptPlan, type TimeBlock } from '$lib/logic/today-time-blocks.ts';
import { isOwnSpace, type AccountToday } from '$lib/state/backend.ts';

import { settle } from '../../state/support.ts';
import { browserLocks, makeToday, stopClock, type TodayMade } from './support.ts';

beforeEach(() => {
  localStorage.clear();
  stopClock();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const keyOf = ({ workspace, workspaceId }: TodayMade, day = '2026-12-27'): string =>
  `fvoci:day-plan:${workspace.me?.id ?? ''}:${workspaceId}:${day}`;

const showTools = ({ store }: TodayMade) => render(TodayTools, { store, onOpenEntry: vi.fn() });

/** The hub's tools over a day with two cards, the plan opened. */
async function planning() {
  const made = await makeToday();
  const paper = await made.addCard('Paper', '2026-12-27');
  const email = await made.addCard('Email', '2026-12-25');
  await made.store.load();
  const view = showTools(made);
  await fireEvent.click(screen.getByTestId('today-tool-plan'));
  await screen.findByTestId('day-planner');
  return { ...made, paper, email, view };
}

const rows = (): string[] =>
  screen.queryAllByTestId('plan-block').map((row) => {
    const start = within(row).getByTestId<HTMLSelectElement>('plan-start');
    const title = row.querySelector('.plan-row-what [title]')?.textContent.trim() ?? '';
    return `${title} ${start.selectedOptions[0]?.textContent.trim() ?? ''}`;
  });

/** Presses what changes the plan, and waits for its turn to have come. */
const press = async (button: HTMLElement): Promise<void> => {
  await fireEvent.click(button);
  await settle();
};
const add = (title: string) =>
  press(screen.getByRole('button', { name: `Add ${title} to the plan` }));
const choose = async (field: HTMLElement, value: string): Promise<void> => {
  await fireEvent.change(field, { target: { value } });
  await settle();
};

describe('the plan of the day', () => {
  it('stays closed until it is wanted, and opens by itself on a day that has one', async () => {
    const made = await makeToday();
    const card = await made.addCard('Paper', '2026-12-27');
    await made.store.load();
    showTools(made);
    expect(screen.getByTestId('today-tool-plan')).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByTestId('day-planner')).toBeNull();
    cleanup();

    const block: TimeBlock = { kind: 'card', refId: card.id, startMin: 600, durationMin: 30 };
    localStorage.setItem(keyOf(made), JSON.stringify(keptPlan([block])));
    showTools(made);
    await screen.findByTestId('day-planner');
    expect(rows()).toEqual(['Paper 10:00 AM']);
  });

  it('puts a thing at the next free time, and in the part of the day asked for', async () => {
    const made = await planning();
    await add('Paper');
    await choose(screen.getByTestId('plan-into'), 'evening');
    await add('Email');
    expect(rows()).toEqual(['Paper 12:00 PM', 'Email 6:00 PM']);
    expect(within(screen.getByTestId('plan-evening')).getByTestId('plan-block')).toHaveTextContent(
      'Email',
    );
    expect(screen.getByTestId('plan-totals')).toHaveTextContent('1h planned, 11h left today');
    const kept = localStorage.getItem(keyOf(made)) ?? '';
    expect(kept).toContain(made.paper.id);
    expect(kept).not.toContain('Paper');
  });

  it('moves a block, keeps the focus on what moved it, and says where it went', async () => {
    await planning();
    await add('Paper');
    await add('Email');
    expect(rows()).toEqual(['Paper 12:00 PM', 'Email 12:30 PM']);
    await press(screen.getByRole('button', { name: 'Move Email earlier' }));
    expect(rows()).toEqual(['Email 12:00 PM', 'Paper 12:30 PM']);
    await waitFor(() => {
      expect(screen.getByRole('button', { name: 'Move Email earlier' })).toHaveFocus();
    });
    expect(screen.getByTestId('plan-said')).toHaveTextContent('Email now starts at 12:00 PM');

    const start = screen.getByRole('combobox', { name: 'Start time of Email' });
    await choose(start, String(9 * 60));
    expect(rows()).toEqual(['Email 9:00 AM', 'Paper 12:30 PM']);
    await waitFor(() => {
      expect(screen.getByRole('combobox', { name: 'Start time of Email' })).toHaveFocus();
    });

    await press(screen.getByRole('button', { name: 'Take Email off the plan' }));
    expect(rows()).toEqual(['Paper 12:30 PM']);
    expect(screen.getByRole('button', { name: 'Add Email to the plan' })).toBeInTheDocument();
  });

  it('says what overlaps, and moves it to free time at a press', async () => {
    await planning();
    await add('Paper');
    await add('Email');
    await choose(screen.getByRole('combobox', { name: 'Length of Paper' }), '60');
    const said = screen.getAllByTestId('plan-overlap').map((one) => one.textContent.trim());
    expect(said).toEqual(['Overlaps Email', 'Overlaps Paper']);
    const email = screen.getAllByTestId('plan-block')[1];
    if (!email) throw new Error('the second block is not shown');
    await press(within(email).getByTestId('plan-settle'));
    expect(rows()).toEqual(['Paper 12:00 PM', 'Email 1:00 PM']);
    expect(screen.queryByTestId('plan-overlap')).toBeNull();
  });

  it('offers no move the end of the day has no room for, and says so where one is asked', async () => {
    const made = await planning();
    const late = (refId: string): TimeBlock => ({
      kind: 'card',
      refId,
      startMin: 22 * 60 + 30,
      durationMin: 30,
    });
    const blocks = [late(made.paper.id), late(made.email.id)];
    localStorage.setItem(keyOf(made), JSON.stringify(keptPlan(blocks)));
    window.dispatchEvent(new StorageEvent('storage', { key: keyOf(made) }));
    await waitFor(() => {
      expect(rows()).toHaveLength(2);
    });
    const before = rows();
    for (const title of ['Paper', 'Email']) {
      for (const way of ['later', 'earlier']) {
        const move = screen.getByRole('button', { name: `Move ${title} ${way}` });
        expect(move).toHaveAttribute('aria-disabled', 'true');
      }
    }
    const [settleButton] = screen.getAllByTestId('plan-settle');
    if (!settleButton) throw new Error('nothing overlaps');
    await press(settleButton);
    expect(rows()).toEqual(before);
    expect(screen.getByTestId('plan-said')).toHaveTextContent('stays where it is');
  });

  it('follows another tab, and leaves alone what is of another day', async () => {
    const made = await planning();
    await add('Paper');
    const block: TimeBlock = {
      kind: 'card',
      refId: made.email.id,
      startMin: 840,
      durationMin: 45,
    };
    localStorage.setItem(keyOf(made), JSON.stringify(keptPlan([block])));
    window.dispatchEvent(new StorageEvent('storage', { key: keyOf(made, '2026-12-28') }));
    expect(rows()).toEqual(['Paper 12:00 PM']);
    window.dispatchEvent(new StorageEvent('storage', { key: keyOf(made) }));
    await waitFor(() => {
      expect(rows()).toEqual(['Email 2:00 PM']);
    });
  });

  it('puts a thing after what another tab has just put there, and says when', async () => {
    const made = await planning();
    const { paper } = made;
    // Kept by the other tab, with the word of it (`storage`) still to come.
    const block: TimeBlock = { kind: 'card', refId: paper.id, startMin: 1080, durationMin: 60 };
    localStorage.setItem(keyOf(made), JSON.stringify(keptPlan([block])));
    await choose(screen.getByTestId('plan-into'), 'evening');
    await add('Email');
    expect(rows()).toEqual(['Paper 6:00 PM', 'Email 7:00 PM']);
    expect(screen.getByTestId('plan-said')).toHaveTextContent('Email');
    expect(screen.getByTestId('plan-said')).toHaveTextContent('7:00 PM');
  });

  it('forgets this reader’s old plans, and nobody else’s', async () => {
    const made = await makeToday();
    await made.store.load();
    const old = keyOf(made, '2026-12-20');
    const theirs = 'fvoci:day-plan:someone-else:w:2026-12-20';
    for (const key of [old, theirs, keyOf(made, '2026-12-26')]) localStorage.setItem(key, '{}');
    showTools(made);
    expect(localStorage.getItem(old)).toBeNull();
    expect(localStorage.getItem(theirs)).toBe('{}');
    expect(localStorage.getItem(keyOf(made, '2026-12-26'))).toBe('{}');
  });

  it('stays as it was where the browser is full, and says so until a change is kept', async () => {
    await planning();
    await add('Paper');
    const fill = () =>
      vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
        throw new DOMException('full', 'QuotaExceededError');
      });
    const stays = (there: string[]): void => {
      expect(rows()).toEqual(there);
      expect(screen.getByTestId('plan-refused')).toHaveTextContent('your plan is as it was before');
      expect(screen.getByTestId('plan-said').textContent).toBe('');
    };
    const full = fill();
    await add('Email');
    stays(['Paper 12:00 PM']);
    full.mockRestore();
    await add('Email');
    expect(screen.queryByTestId('plan-refused')).toBeNull();
    fill();
    // Nor does the field go on showing a time that was not taken.
    await choose(screen.getByRole('combobox', { name: 'Start time of Email' }), String(9 * 60));
    stays(['Paper 12:00 PM', 'Email 12:30 PM']);
    const first = screen.getByTestId('plan-refused');
    await press(screen.getByRole('button', { name: 'Take Email off the plan' }));
    stays(['Paper 12:00 PM', 'Email 12:30 PM']);
    // Put in anew: an alert that stays as it is is not read out a second time.
    expect(first).not.toBeInTheDocument();
  });

  it('waits for its turn while another tab changes the plan, and loses nothing of either', async () => {
    const locks = browserLocks();
    const made = await planning();
    const letGo = await locks.hold(keyOf(made));
    await choose(screen.getByTestId('plan-into'), 'afternoon');
    await add('Email');
    // It goes where it was asked for: this is for the next one.
    await choose(screen.getByTestId('plan-into'), 'evening');
    expect(rows()).toEqual([]);
    const block: TimeBlock = {
      kind: 'card',
      refId: made.paper.id,
      startMin: 12 * 60,
      durationMin: 60,
    };
    localStorage.setItem(keyOf(made), JSON.stringify(keptPlan([block])));
    await letGo();
    await settle();
    expect(rows()).toEqual(['Paper 12:00 PM', 'Email 1:00 PM']);
    expect(screen.getByTestId('plan-said')).toHaveTextContent('Email added at 1:00 PM');
  });

  it('leaves the focus with a reader who has gone on while a change waited', async () => {
    const locks = browserLocks();
    const made = await planning();
    await add('Paper');
    await add('Email');
    const startOfEmail = () => screen.getByRole('combobox', { name: 'Start time of Email' });
    const takeEmailOff = () => screen.getByRole('button', { name: 'Take Email off the plan' });
    for (const [control, change] of [
      [startOfEmail, () => choose(startOfEmail(), String(9 * 60))],
      [takeEmailOff, () => press(takeEmailOff())],
    ] as const) {
      const letGo = await locks.hold(keyOf(made));
      control().focus();
      await change();
      screen.getByTestId('plan-into').focus();
      await letGo();
      await settle();
      expect(screen.getByTestId('plan-into')).toHaveFocus();
    }
    expect(rows()).toEqual(['Paper 12:00 PM']);
  });

  it('moves a block for as long as it is by its turn, which another tab may have changed', async () => {
    const locks = browserLocks();
    const made = await planning();
    const block = (refId: string, startMin: number, durationMin: number): TimeBlock => ({
      kind: 'card',
      refId,
      startMin,
      durationMin,
    });
    const keep = (length: number): void => {
      const { paper, email } = made;
      const plan = [block(paper.id, 720, 60), block(email.id, 750, length), block('x', 810, 30)];
      localStorage.setItem(keyOf(made), JSON.stringify(keptPlan(plan)));
    };
    keep(30);
    window.dispatchEvent(new StorageEvent('storage', { key: keyOf(made) }));
    await settle();
    const letGo = await locks.hold(keyOf(made));
    const [, second] = screen.getAllByTestId('plan-settle');
    if (!second) throw new Error('nothing overlaps');
    await press(second);
    keep(60);
    await letGo();
    await settle();
    // Not at one, where it had room for half an hour.
    expect(rows().filter((row) => row.startsWith('Email'))).toEqual(['Email 2:00 PM']);
  });

  it('says nothing of a change once the plan of another workspace is shown in its place', async () => {
    const locks = browserLocks();
    const made = await planning();
    const { workspace } = made;
    await add('Paper');
    const letGo = await locks.hold(keyOf(made));
    await press(screen.getByRole('button', { name: 'Take Paper off the plan' }));
    workspace.info = workspace.workspaces.find(isOwnSpace);
    await settle();
    const focused = document.activeElement;
    await letGo();
    await settle();
    expect(screen.getByTestId('day-planner')).toBeInTheDocument();
    expect([rows(), screen.getByTestId('plan-said').textContent]).toEqual([[], '']);
    expect(focused).toHaveFocus();
    // It is made to the plan it was asked of, and to no other.
    const plans = Object.keys(localStorage).filter((key) => key.startsWith('fvoci:day-plan:'));
    expect(plans).toEqual([]);
  });

  /** Today's list as it is read, but for what it says of there being more. */
  function listsPart({ backend }: TodayMade, more: Partial<AccountToday>): void {
    const read = backend.accountToday.bind(backend);
    vi.spyOn(backend, 'accountToday').mockImplementation(async () => ({
      ...(await read()),
      ...more,
    }));
  }

  it.each([false, true])(
    'still names a block whose card left today’s list, and offers no focus on it (more: %s)',
    async (hasMoreCards) => {
      const made = await planning();
      listsPart(made, { hasMoreCards });
      await add('Paper');
      await add('Email');
      await made.backend.patchCard(made.boardId, made.paper.id, {
        updatedProperties: { status: 'done' },
      });
      await made.store.load();
      await waitFor(() => {
        expect(screen.getAllByTestId('plan-focus')).toHaveLength(1);
      });
      expect(rows()).toEqual(['Paper 12:00 PM', 'Email 12:30 PM']);
      const done = screen.getAllByTestId('plan-block').map((row) => 'done' in row.dataset);
      expect(done).toEqual([true, false]);
      // Nothing is left to plan of the list there is, which is no list still to come.
      expect(screen.getByTestId('plan-waiting')).toHaveTextContent('Everything on today');
    },
  );

  const KINDS = ['card', 'unit', 'review', 'meeting'] as const;
  it.each([
    ['card', 'hasMoreCards'],
    ['unit', 'hasMoreUnits'],
    ['review', 'hasMoreReviews'],
    ['meeting', 'hasMoreMeetings'],
  ])('says a %s not on the list is gone, but where there are more', async (kind, more) => {
    const made = await makeToday();
    const at = { refId: 'x', startMin: 15 * 60, durationMin: 30 };
    const blocks = KINDS.map((one): TimeBlock => ({ kind: one, ...at }));
    localStorage.setItem(keyOf(made), JSON.stringify(keptPlan(blocks)));
    listsPart(made, { [more]: true });
    await made.store.load();
    showTools(made);
    await screen.findByTestId('day-planner');
    const gone = screen.getAllByTestId('plan-block').map((row) => 'done' in row.dataset);
    expect(gone).toEqual(KINDS.map((one) => one !== kind));
    expect(screen.getAllByTitle("No longer on today's list")).toHaveLength(3);
  });

  it('says nothing of what is on today’s list until it is there', async () => {
    const made = await makeToday();
    const { id: refId } = await made.addCard('Paper', '2026-12-27');
    const block: TimeBlock = { kind: 'card', refId, startMin: 15 * 60, durationMin: 30 };
    localStorage.setItem(keyOf(made), JSON.stringify(keptPlan([block])));
    const today = vi
      .spyOn(made.backend, 'accountToday')
      .mockRejectedValueOnce(new Error('offline'));
    showTools(made);
    const planner = await screen.findByTestId('day-planner');
    const expectNothingSaid = () => {
      expect(planner).not.toHaveTextContent('No longer on today');
      expect(planner).not.toHaveTextContent('Everything on today');
      expect(screen.getByTestId('plan-block')).not.toHaveAttribute('data-done');
      expect(rows()).toEqual(['Card 3:00 PM']);
    };
    expect(planner).toHaveTextContent('Loading…');
    expectNothingSaid();

    await made.store.load();
    expect(await screen.findByTestId('plan-unread')).toHaveTextContent("couldn't be loaded");
    expect(planner).not.toHaveTextContent('Loading…');
    expectNothingSaid();

    today.mockRestore();
    await made.store.load();
    await waitFor(() => {
      expect(rows()).toEqual(['Paper 3:00 PM']);
      expect(planner).toHaveTextContent('Everything on today');
    });
  });

  it('says nothing of a planned routine until the routines are there', async () => {
    const made = await makeToday();
    const api = await made.backend.routines();
    const routine = await api.create(made.workspaceId, { title: 'Stretch', kind: 'check' });
    await made.store.load();
    const block = {
      kind: 'routine',
      refId: routine.id,
      startMin: 15 * 60,
      durationMin: 30,
    } as const;
    localStorage.setItem(keyOf(made), JSON.stringify(keptPlan([block])));
    let refuse: (error: Error) => void = () => undefined;
    vi.spyOn(api, 'today').mockReturnValueOnce(
      new Promise((_, reject) => {
        refuse = reject;
      }),
    );
    showTools(made);
    const planner = await screen.findByTestId('day-planner');
    const expectNothingSaid = () => {
      expect(planner).not.toHaveTextContent('No longer on today');
      expect(screen.getByTestId('plan-block')).not.toHaveAttribute('data-done');
      expect(rows()).toEqual(['Routine 3:00 PM']);
    };
    expectNothingSaid();
    expect(planner).not.toHaveTextContent('Everything on today');
    refuse(new Error('offline'));
    await screen.findByTestId('plan-routines-failed');
    expectNothingSaid();

    await made.store.load();
    await waitFor(() => {
      expect(rows()).toEqual(['Stretch 3:00 PM']);
    });
  });

  it('starts the focus timer on a block', async () => {
    const made = await planning();
    await add('Paper');
    await fireEvent.click(screen.getByRole('button', { name: 'Start focus on Paper' }));
    const timer = await screen.findByTestId('focus-timer');
    expect(timer).toHaveAttribute('data-status', 'running');
    const target = within(timer).getByTestId<HTMLSelectElement>('focus-target');
    expect(target.selectedOptions[0]).toHaveTextContent('Paper');
    expect(focusSession(made.workspace)?.state.target).toEqual({
      kind: 'card',
      workspaceId: made.workspaceId,
      containerId: made.boardId,
      refId: made.paper.id,
    });
  });

  it('offers nothing of the reader’s own space while a shared one is open', async () => {
    const made = await planning();
    const own = made.workspace.workspaces.find(isOwnSpace);
    if (!own || !made.store.data) throw new Error('the seed has no space of the reader’s own');
    const [card] = made.store.data.cards;
    if (!card) throw new Error('no card is due');
    made.store.data = {
      ...made.store.data,
      cards: [
        ...made.store.data.cards,
        {
          ...card,
          cardId: 'private',
          title: 'Private matter',
          workspace: { ...card.workspace, workspaceId: own.id, isPersonal: true },
        },
      ],
    };
    await waitFor(() => {
      expect(screen.getByTestId('plan-waiting')).toHaveTextContent('Paper');
    });
    expect(screen.getByTestId('day-planner')).not.toHaveTextContent('Private matter');
  });
});
