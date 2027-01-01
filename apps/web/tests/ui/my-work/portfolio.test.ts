/**
 * The page of the reader's work as a whole: the two weeks ahead, several cards changed together
 * and what stays chosen when some are refused, the reader's own day, and the list as a file.
 */
import { fireEvent, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';

import { focusSession } from '$lib/features/today/focus-session.svelte.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { CalendarDate } from '$lib/logic/dates.ts';
import { FIRST_FOCUS, type FocusState } from '$lib/logic/pomodoro-timer.ts';
import { planItems } from '$lib/logic/today-plan-items.ts';
import { blockKey, MAX_BLOCKS, type TimeBlock } from '$lib/logic/today-time-blocks.ts';
import { READ_ONLY_PERMISSIONS } from '$lib/state/backend.ts';

import { settle } from '../../state/support.ts';
import { browserLocks, NOON_IN_SEOUL, stopClock } from '../today/support.ts';

import {
  choose,
  chosen,
  exportLine,
  firstOf,
  held,
  list,
  look,
  open,
  opened,
  openPage,
  press,
  refused,
  said,
  savedFiles,
  titles,
  world,
} from './support.ts';

const cell = (key: string) =>
  firstOf([...document.querySelectorAll<HTMLElement>(`[data-due="${key}"]`)]);

describe('the two weeks ahead', () => {
  it('counts the lens by day, and narrows the list to one until pressed again', async () => {
    await opened();
    await look('due');
    const cells = screen.getByTestId('my-work-horizon').querySelectorAll('button');
    expect([...cells].map((one) => Number(one.querySelector('.count')?.textContent))).toEqual([
      1,
      0,
      1,
      ...Array<number>(12).fill(0),
    ]);
    expect(cell('2026-12-28')).toHaveAccessibleName('Monday, December 28, cards due: 1');

    await fireEvent.click(cell('2026-12-28'));
    expect([titles(), cell('2026-12-28').getAttribute('aria-pressed')]).toEqual([
      ['Nobody'],
      'true',
    ]);
    // The lenses count what they show of that day, and the days what there is on each.
    expect(screen.getByTestId('my-work-lens-assigned')).toHaveTextContent('0');
    expect(cell('overdue')).toHaveTextContent('1');
    await fireEvent.click(cell('2026-12-28'));
    expect(titles()).toEqual(['Late', 'Nobody']);
    await fireEvent.click(cell('2026-12-27'));
    expect(titles()).toEqual([]);
    await press('my-work-clear');
    expect(titles()).toEqual(['Late', 'Nobody']);
  });

  it('counts and shows the second week in the lens that ends with the first', async () => {
    const made = await world();
    await made.addCard('Last day', '2027-01-09');
    await made.addCard('After it', '2027-01-10');
    await made.addCard('Done ahead', '2027-01-09', { status: 'done' });
    open(made);
    await list();
    await look('due');
    expect([titles(), cell('2027-01-09').querySelector('.count')?.textContent]).toEqual([
      ['Late', 'Nobody'],
      '1',
    ]);
    await fireEvent.click(cell('2027-01-09'));
    expect(titles()).toEqual(['Last day']);
    expect(screen.getByTestId('my-work-lens-due')).toHaveTextContent('1');
  });

  it('is one stop of Tab, with the arrows from day to day', async () => {
    await opened();
    const stops = () =>
      [...screen.getByTestId('my-work-horizon').querySelectorAll('button')]
        .filter((one) => one.tabIndex === 0)
        .map((one) => one.dataset.due);
    expect(stops()).toEqual(['overdue']);
    cell('overdue').focus();
    for (const key of ['ArrowRight', 'ArrowRight', 'ArrowLeft']) {
      await fireEvent.keyDown(document.activeElement ?? document.body, { key });
    }
    expect(cell('2026-12-27')).toHaveFocus();
    expect(stops()).toEqual(['2026-12-27']);
  });
});

describe('several cards together', () => {
  it('moves them to a day, writing to none that is due on it already', async () => {
    const made = await opened();
    await look('due');
    const patch = vi.spyOn(made.backend, 'patchCard');
    await press('my-work-choose-shown');
    const bar = screen.getByRole('region', { name: 'Change the selected cards' });
    expect(bar).toHaveTextContent('2 selected');
    screen.getByTestId('my-work-batch-tomorrow').focus();
    await press('my-work-batch-tomorrow');
    await settle();
    expect(patch.mock.calls.map(([, id, sent]) => [id, sent.updatedProperties])).toEqual([
      [made.late.id, { due: { from: '2026-12-28' } }],
    ]);
    expect(said()).toBe('Updated: 2.');
    expect(screen.queryByTestId('my-work-batch')).toBeNull();
    expect(screen.getByRole('link', { name: 'Late' })).toHaveFocus();
  });

  it('writes a day that is picked at its button, and none while it is typed', async () => {
    const made = await opened();
    const patch = vi.spyOn(made.backend, 'patchCard');
    await choose('Late');
    expect(screen.queryByTestId('my-work-batch-set')).toBeNull();
    const date = screen.getByTestId('my-work-batch-date');
    await fireEvent.input(date, { target: { value: '2027-02-01' } });
    expect(patch).not.toHaveBeenCalled();
    await press('my-work-batch-set');
    await settle();
    expect(patch.mock.calls[0]?.[2]).toMatchObject({
      updatedProperties: { due: { from: '2027-02-01' } },
    });
  });

  it('keeps the refused chosen, says so once, and tries those alone again', async () => {
    const made = await world();
    for (let at = 1; at <= 6; at += 1) await made.addCard(`Card ${at}`, '2026-12-21');
    open(made);
    await list();
    const write = made.backend.patchCard.bind(made.backend);
    const { answer, asked } = held();
    const patch = vi.spyOn(made.backend, 'patchCard').mockImplementation(async (...sent) => {
      await asked;
      const { title } = await made.backend.card(sent[0], sent[1]);
      return /[25]$/.test(title) ? Promise.reject(refused(500)) : write(...sent);
    });
    const cards = vi.spyOn(made.backend, 'cards');
    await press('my-work-choose-shown');
    await press('my-work-batch-done');
    // All are done at once, four of them asked for; another press adds none, and none is let go
    // or taken in until they are answered.
    expect([titles(), patch.mock.calls.length]).toEqual([[], 4]);
    expect(screen.getByTestId('my-work-batch-count')).toHaveTextContent('Updating: 0 of 7');
    await press('my-work-batch-claim');
    await press('my-work-batch-clear');
    await look('unassigned');
    await press('my-work-choose-shown');
    expect(chosen()).toEqual([false]);
    await choose('Nobody');
    expect(chosen()).toEqual([false]);
    await look('assigned');
    answer();
    await waitFor(() => {
      expect(said()).toMatch(/^Updated: 5\. Not updated: 2\. You can try again/);
    });
    expect([titles(), chosen()]).toEqual([
      ['Card 2', 'Card 5'],
      [true, true],
    ]);
    expect(made.workspace.problems).toMatchObject([{ action: 'save' }]);
    expect(cards).toHaveBeenCalledOnce();

    patch.mockClear().mockImplementation(write);
    await press('my-work-batch-done');
    await settle();
    expect([patch.mock.calls.length, said(), titles()]).toEqual([2, 'Updated: 2.', []]);
  });

  it('takes a card for changed no sooner than the change on its way is answered', async () => {
    const made = await opened();
    await look('due');
    const { answer, asked } = held();
    const patch = vi
      .spyOn(made.backend, 'patchCard')
      .mockImplementation(() => asked.then(() => Promise.reject(refused(500))));
    await fireEvent.click(screen.getByRole('button', { name: /^Assign to me/ }));
    await choose('Nobody');
    await press('my-work-batch-claim');
    await settle();
    expect(said()).toMatch(/^Not updated: 1\. You can try again/);
    answer();
    await settle();
    expect([patch.mock.calls.length, chosen()]).toEqual([1, [false, true]]);
  });

  it('keeps a card chosen that is pressed while it is changed, to try it again', async () => {
    const made = await opened();
    await look('due');
    const { answer, asked } = held();
    vi.spyOn(made.backend, 'patchCard').mockImplementation(() =>
      asked.then(() => Promise.reject(refused(500))),
    );
    await choose('Nobody');
    await press('my-work-batch-claim');
    await choose('Nobody');
    expect(chosen()).toEqual([false, true]);
    answer();
    await waitFor(() => {
      expect(said()).toMatch(/^Not updated: 1\. You can try again/);
    });
    expect(chosen()).toEqual([false, true]);
  });

  it.each([
    ['at once', 0],
    ['at a later refresh', 1],
  ])(
    'lets go of a card done with no answer that repeats, its next day read %s',
    async (_, lost) => {
      const made = await world();
      const recurrence = { every: 1, unit: 'week', anchor: 'due', mode: 'advance_due' } as const;
      await made.backend.patchCard(made.boardId, made.late.id, { recurrence });
      await made.addCard('Once', '2026-12-20');
      open(made);
      await list();
      const write = made.backend.patchCard.bind(made.backend);
      vi.spyOn(made.backend, 'patchCard').mockImplementation(async (boardId, id, patch) => {
        // The other is changed by somebody else meanwhile, and is still the one to be done.
        await write(boardId, id, id === made.late.id ? patch : { title: 'Once more' });
        throw refused(0);
      });
      if (lost > 0) vi.spyOn(made.backend, 'cards').mockRejectedValueOnce(refused(0));
      await press('my-work-choose-shown');
      await press('my-work-batch-done');
      await waitFor(() => {
        expect(said()).toMatch(/^Not updated: 2\. You can try again/);
      });
      if (lost > 0) {
        expect(chosen()).toEqual([true, true]);
        await press('my-work-refresh');
        await settle();
      }
      // Late is open again and a week on: the same press would do that one too.
      expect([titles(), chosen()]).toEqual([
        ['Once more', 'Late'],
        [true, false],
      ]);
      // Chosen as it stands now, it stays.
      await choose('Late');
      await press('my-work-refresh');
      await settle();
      expect(chosen()).toEqual([true, true]);
    },
  );

  it.each([
    ['deleted by somebody', 404],
    ['of a lens looked at before', 500],
  ] as const)('promises no other try of a card %s', async (_, status) => {
    const made = await opened();
    const { answer, asked } = held();
    vi.spyOn(made.backend, 'patchCard').mockImplementation(async () => {
      await asked;
      throw refused(status);
    });
    await choose('Late');
    await press('my-work-batch-tomorrow');
    if (status === 404) await made.backend.batchDeleteCards(made.boardId, [made.late.id]);
    else await look('completed');
    answer();
    await waitFor(() => {
      expect(said()).toBe('Not updated: 1.');
    });
    expect(screen.queryByTestId('my-work-batch')).toBeNull();
  });

  it('leaves the cards of a board that is read-only, and says how many', async () => {
    const made = await world();
    const read = made.backend.container.bind(made.backend);
    vi.spyOn(made.backend, 'container').mockImplementation(async (id) => ({
      ...(await read(id)),
      permissions: { ...READ_ONLY_PERMISSIONS },
    }));
    const patch = vi.spyOn(made.backend, 'patchCard');
    open(made);
    await list();
    await choose('Late');
    await press('my-work-batch-today');
    await settle();
    expect(said()).toMatch(/^Left as they are: 1\./);
    expect([patch.mock.calls.length, chosen()]).toEqual([0, [true]]);
  });

  it('lets go of what leaves the list, and of all with Escape', async () => {
    await opened();
    await look('due');
    await choose('Late');
    await choose('Nobody');
    await look('unassigned');
    expect(chosen()).toEqual([true]);
    await look('due');
    expect(chosen()).toEqual([false, true]);
    screen.getByTestId('my-work-batch-clear').focus();
    await fireEvent.keyDown(screen.getByTestId('my-work-batch-clear'), { key: 'Escape' });
    await settle();
    expect(chosen()).toEqual([false, false]);
    expect(screen.queryByTestId('my-work-batch')).toBeNull();
    expect(screen.getByRole('link', { name: 'Nobody' })).toHaveFocus();
  });

  it('takes no more cards than may be changed at once', async () => {
    const made = await world();
    const { late } = made;
    const many = Array.from({ length: 201 }, (_, at) => ({
      ...late,
      id: `c-${at}`,
      snippet: '',
      // The last of them by its identifier is the one changed last.
      updatedAt: late.updatedAt + (at === 99 ? 1 : 0),
    }));
    vi.spyOn(made.backend, 'cards').mockResolvedValue(many as never);
    open(made);
    await list();
    await press('my-work-choose-shown');
    expect(screen.getByTestId('my-work-batch-count')).toHaveTextContent('200 selected');
    expect(said()).toBe('Up to 200 cards can be selected at once');
    // The one left out comes first by when it was changed; its own box does not take it either.
    await fireEvent.change(screen.getByTestId('my-work-sorting'), { target: { value: 'updated' } });
    await fireEvent.click(firstOf(screen.getAllByTestId('my-work-choose')));
    expect(chosen().slice(0, 2)).toEqual([false, true]);
    expect(screen.getByTestId('my-work-batch-count')).toHaveTextContent('200 selected');
  });
});

describe('the reader’s own day', () => {
  const plans = () => screen.queryAllByTestId('my-work-plan');
  /** Presses the first card's, and waits for its turn at the plan to have come. */
  const plan = async (): Promise<void> => {
    await fireEvent.click(firstOf(plans()));
    await settle();
  };
  const planKey = ({ me, workspaceId }: { me: string; workspaceId: string }) =>
    `fvoci:day-plan:${me}:${workspaceId}:2026-12-27`;
  const blocksOf = (made: { me: string; workspaceId: string }) => {
    const plan = JSON.parse(localStorage.getItem(planKey(made)) ?? '{}') as {
      blocks?: TimeBlock[];
    };
    return plan.blocks ?? [];
  };

  it('plans what the hub can name at the next free half hour, by its identifier alone', async () => {
    const made = await world();
    await made.addCard('Soon', '2026-12-28');
    await made.addCard('Later', '2026-12-29');
    openPage(made);
    await list();
    await look('due');
    // Nobody's card and a later one are not on the list of today, which names the plan.
    expect([titles().length, plans().length]).toEqual([4, 2]);
    expect(screen.getAllByTestId('my-work-focus')).toHaveLength(4);
    for (const button of plans()) await fireEvent.click(button);
    await settle();
    expect(plans().map((one) => one.getAttribute('aria-label'))).toEqual([
      'Planned today: Late',
      'Planned today: Soon',
    ]);
    expect(said()).toContain('Soon is planned today at 12:30');
    await fireEvent.click(firstOf(plans()));
    await settle();
    expect(blocksOf(made).map(({ startMin }) => startMin)).toEqual([720, 750]);
    expect(localStorage.getItem(planKey(made))).not.toContain('Late');
    const hub = planItems(await made.backend.accountToday(), [], {
      workspaceId: made.workspaceId,
      today: '2026-12-27' as CalendarDate,
      timeZone: 'Asia/Seoul',
    });
    const named = blocksOf(made).map((one) => hub.find(({ key }) => key === blockKey(one))?.title);
    expect(named).toEqual(['Late', 'Soon']);
  });

  it.each([
    ['no half hour is left of today', Date.UTC(2026, 11, 27, 13, 45), 0],
    ['the day holds all it can', NOON_IN_SEOUL, MAX_BLOCKS],
  ])('says so when %s', async (_, now, count) => {
    const made = await world();
    stopClock({ now });
    const blocks = Array.from({ length: count }, (__, at) => {
      return { kind: 'unit', refId: `u-${at}`, startMin: 360 + 15 * at, durationMin: 15 };
    });
    if (count > 0) localStorage.setItem(planKey(made), JSON.stringify({ blocks }));
    openPage(made);
    await list();
    await plan();
    expect(said()).toBe('There is no free time long enough for Late');
    expect(firstOf(plans()).dataset.planned).toBe('false');
    expect(blocksOf(made)).toHaveLength(count);
  });

  it('says so when the browser keeps no plan, and nothing once the page is gone', async () => {
    const made = await world();
    const { unmount } = openPage(made);
    await list();
    const write = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('full');
    });
    await plan();
    expect(said()).toBe(m.today_plan_not_saved());
    expect([firstOf(plans()).dataset.planned, blocksOf(made)]).toEqual(['false', []]);
    write.mockRestore();
    // Another tab is at the plan. What was said is taken away: said again, it is heard again.
    const letGo = await browserLocks().hold(planKey(made));
    await plan();
    expect(said()).toBe('');
    unmount();
    const wait = vi.spyOn(globalThis, 'setTimeout');
    await letGo();
    expect(blocksOf(made)).toHaveLength(1);
    expect(wait.mock.calls.filter(([, ms]) => ms === 8000)).toEqual([]);
  });

  it('starts the focus timer on a card, and keeps what the browser has of the one before', async () => {
    const made = await world();
    const key = `fvoci:focus:${made.me}`;
    const records = [{ id: 'r-1', endedAt: 1, ms: 60_000, target: null, saving: null }];
    const closing = [{ entryId: 'e-1', from: 1, to: 2, target: null }];
    // Its entry cannot be ended now, and waits.
    made.backend.time.getActiveTimeEntry = () => Promise.reject(refused(503));
    localStorage.setItem(key, JSON.stringify({ ...FIRST_FOCUS, records, closing }));
    openPage(made);
    await list();
    await press('my-work-focus');
    await waitFor(() => {
      expect(said()).toBe('Focus started: Late');
    });
    const target = {
      kind: 'card',
      workspaceId: made.workspaceId,
      containerId: made.boardId,
      refId: made.late.id,
    } as const;
    const kept = localStorage.getItem(key) ?? '';
    const running = { status: 'running', phase: 'focus', target };
    expect(JSON.parse(kept) as FocusState).toMatchObject({ ...running, records, closing });
    expect(kept).not.toContain('Late');
    expect(focusSession(made.workspace)?.titleOf(target)).toBe('Late');
  });

  it.each([
    ['neither where the space is not open to the reader', { passwordRequired: true }, 0],
    ['a guest no plan, as the hub lists them no cards', { role: 'guest' }, 1],
  ] as const)('offers %s', async (_, change, focuses) => {
    const made = await world();
    const { info } = made.workspace;
    if (info) made.workspace.info = { ...info, ...change };
    openPage(made);
    await list();
    expect([plans().length, screen.queryAllByTestId('my-work-focus').length]).toEqual([0, focuses]);
  });
});

describe('the list as a file', () => {
  it('saves the cards shown, and no others', async () => {
    const made = await opened();
    const files = savedFiles();
    await look('due');
    await fireEvent.click(cell('overdue'));
    await fireEvent.click(await exportLine(/CSV/));
    await waitFor(() => {
      expect(files).toHaveLength(1);
    });
    await fireEvent.click(await exportLine(/calendar/));
    await waitFor(() => {
      expect(files).toHaveLength(2);
    });
    const [csv = '', ics = ''] = await Promise.all(files.map(({ blob }) => blob.text()));
    expect(files.map(({ name }) => name)).toEqual([
      'My work - Overdue & due soon.csv',
      'My work - Overdue & due soon.ics',
    ]);
    const lines = csv.trim().split('\r\n');
    expect(lines).toHaveLength(2);
    expect(lines[1]).toContain('"Late","Doing","2026-12-20","Overdue"');
    expect(ics.match(/^UID:.*$/gm)).toEqual([`UID:${made.late.id}@fvoci`]);
    expect(ics).toContain('DESCRIPTION:Status: Doing');
  });

  it('offers no calendar without a day, and no file without a card', async () => {
    const made = await world();
    await made.backend.patchCard(made.boardId, made.late.id, { deletedProperties: ['due'] });
    open(made);
    await list();
    expect(await exportLine(/calendar/)).toHaveAttribute('aria-disabled', 'true');
    await fireEvent.input(screen.getByTestId('my-work-search'), { target: { value: 'nothing' } });
    expect(screen.getByTestId('my-work-export')).toBeDisabled();
    expect(screen.getByTestId('my-work-choose-shown')).toBeDisabled();
  });
});
