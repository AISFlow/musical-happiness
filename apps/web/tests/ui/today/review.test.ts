/**
 * The review of a week or a month: written from one workspace alone, shown,
 * copied, and saved in a journal the reader may write in. Whatever touches a
 * diary on the way fails the test (`withoutDiary`), so every test here also
 * says that nothing did.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { reviewJournals, saveReview } from '$lib/features/today/review-journals.ts';
import ReviewDialog from '$lib/features/today/ReviewDialog.svelte';
import { dateOfInstant } from '$lib/logic/dates.ts';
import { BackendError, isOwnSpace, type Backend } from '$lib/state/backend.ts';

import { OWNER, settle, STATUS } from '../../state/support.ts';
import { makeToday, MINUTE, NOON_IN_SEOUL, stopClock, type TodayMade } from './support.ts';

const DAY = 24 * 60 * MINUTE;
/** Friday noon: its week is from Sunday the 20th to Saturday the 26th. */
const FRIDAY = NOON_IN_SEOUL - 2 * DAY;

/** What reached for a diary: the API of diaries, or a container that is one. */
const touched: string[] = [];

beforeEach(() => {
  localStorage.clear();
  touched.length = 0;
  stopClock({ now: FRIDAY });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.useRealTimers();
  expect(touched).toEqual([]);
});

/** Notes every use of a diary from here on, by its API or by its identifier. */
function withoutDiary(backend: Backend, diaryId: string): void {
  const { diary } = backend;
  if (!diary) throw new Error('the backend in memory has diaries');
  Object.defineProperty(backend, 'diary', {
    configurable: true,
    get: () => {
      touched.push('diary');
      return diary;
    },
  });
  for (const name of ['container', 'cards', 'joinContainer'] as const) {
    const asked = backend[name].bind(backend) as (id: string) => Promise<never>;
    vi.spyOn(backend, name).mockImplementation((id: string) => {
      if (id === diaryId) touched.push(name);
      return asked(id);
    });
  }
}

/**
 * A week of the shared workspace, and beside it a diary, a card and hours of the reader's
 * own space, none of which are the review's.
 */
async function reviewing() {
  const made = await makeToday();
  const { backend, workspace, workspaceId, boardId } = made;
  await made.addCard('Paper', '2026-12-24', {
    [STATUS]: 'done',
    finished: { from: '2026-12-23' },
  });
  await made.addCard('Email', '2026-12-22');
  const own = workspace.workspaces.find(isOwnSpace);
  if (!own) throw new Error('the seed has no space of the reader’s own');
  const { id: diaryId } = await backend.diary.createDiary(own.id, { title: 'My secret diary' });
  const log = (note: string, minutes: number, target: object, at = FRIDAY - 2 * DAY) =>
    backend.time.createTimeEntry({
      kind: 'work',
      startedAt: at,
      endedAt: at + minutes * MINUTE,
      note,
      ...target,
    });
  await log('here', 90, { workspaceId, containerId: boardId });
  await log('nowhere', 45, {}, FRIDAY - DAY);
  const routines = await backend.routines();
  const routine = await routines.create(workspaceId, { title: 'Stretch', kind: 'check' });
  await routines.putLog(workspaceId, routine.id, '2026-12-24', { value: 1 });
  await workspace.load();
  const journals = await backend.journals();
  withoutDiary(backend, diaryId);
  return { ...made, own, diaryId, journals };
}

function show({ workspace }: TodayMade) {
  const onOpenEntry = vi.fn();
  const today = dateOfInstant(FRIDAY, 'Asia/Seoul');
  const view = render(ReviewDialog, { open: true, workspace, today, onOpenEntry });
  return { onOpenEntry, view };
}

const preview = () => screen.findByTestId('review-preview');

describe('what a review is written from', () => {
  it('is this workspace alone: nothing of the reader’s own space, and no diary', async () => {
    const made = await reviewing();
    show(made);
    const text = (await preview()).textContent;
    expect(text).toContain('Weekly review');
    expect(text).toContain('Completed: 1');
    expect(text).toContain('Paper');
    expect(text).toContain('Overdue: 1');
    expect(text).toContain('Email');
    expect(text).toContain('Total: 1h 30m');
    expect(text).toContain('Stretch');
    expect(text).not.toMatch(/diary|secret/i);
  });

  it('is of the period asked for, in the reader’s time zone', async () => {
    const made = await reviewing();
    show(made);
    await preview();
    await fireEvent.click(screen.getByTestId('review-period-lastMonth'));
    await waitFor(() => {
      expect(screen.getByTestId('review-preview')).toHaveTextContent('Monthly review');
    });
    const text = screen.getByTestId('review-preview').textContent;
    expect(text).toContain('Nov');
    expect(text).not.toContain('Paper');
  });

  it('names what could not be read, and reads it again at a press', async () => {
    const made = await reviewing();
    const listing = vi
      .spyOn(made.backend.time, 'listTimeEntries')
      .mockRejectedValue(new BackendError(500));
    show(made);
    const text = (await preview()).textContent;
    expect(text).toContain('Paper');
    expect(text).not.toContain('Total:');
    const failed = screen.getByTestId('review-failed');
    expect(failed).toHaveTextContent('Time');
    listing.mockRestore();
    await fireEvent.click(within(failed).getByRole('button'));
    await waitFor(() => {
      expect(screen.getByTestId('review-preview')).toHaveTextContent('Total: 1h 30m');
    });
    expect(screen.queryByTestId('review-failed')).toBeNull();
  });
});

describe('a review that is being read', () => {
  /** The review with its reads of time held: `answer` lets the one at `turn` go. */
  async function held() {
    const made = await reviewing();
    await made.journals.createJournal(made.workspaceId, { title: 'Reviews' });
    const listing = made.backend.time.listTimeEntries.bind(made.backend.time);
    const waiting: (() => void)[] = [];
    const listed = vi
      .spyOn(made.backend.time, 'listTimeEntries')
      .mockImplementation(async (query) => {
        await new Promise<void>((resolve) => {
          waiting.push(resolve);
        });
        return listing(query);
      });
    const { view } = show(made);
    await screen.findByTestId('review-save-entry');
    await waitFor(() => {
      expect(waiting).toHaveLength(1);
    });
    const answer = async (turn: number) => {
      waiting[turn]?.();
      await settle();
    };
    return { ...made, view, waiting, listed, answer };
  }

  const expectNothingToTake = () => {
    expect(screen.queryByTestId('review-preview')).toBeNull();
    expect(screen.queryByTestId('review-copy')).toBeNull();
    expect(screen.getByTestId('review-save-entry')).toBeDisabled();
  };

  it('gives nothing to copy or save, and is not replaced by the one before it', async () => {
    const { waiting, answer } = await held();
    expectNothingToTake();
    await fireEvent.click(screen.getByTestId('review-period-lastMonth'));
    await waitFor(() => {
      expect(waiting).toHaveLength(2);
    });
    await answer(1);
    expect(await preview()).toHaveTextContent('Monthly review');
    const text = screen.getByTestId('review-preview').textContent;
    await answer(0);
    expect(screen.getByTestId('review-preview').textContent).toBe(text);

    // Back to the first period: what came late is not taken for what is asked now.
    await fireEvent.click(screen.getByTestId('review-period-thisWeek'));
    await waitFor(() => {
      expect(waiting).toHaveLength(3);
    });
    expectNothingToTake();
    await answer(2);
    expect(await preview()).toHaveTextContent('Total: 1h 30m');
  });

  it('is read anew when the dialog is opened again, and not shown from before', async () => {
    const { view, waiting, answer } = await held();
    await view.rerender({ open: false });
    await answer(0);
    await view.rerender({ open: true });
    await waitFor(() => {
      expect(waiting).toHaveLength(2);
    });
    await screen.findByTestId('review-save-entry');
    expectNothingToTake();
    await answer(1);
    expect(await preview()).toHaveTextContent('Total: 1h 30m');
  });

  it('is not begun again as the boards of the workspace change', async () => {
    const { workspace, listed, answer } = await held();
    const before = workspace.containers;
    await workspace.createBoard({ title: 'Another board' });
    await settle();
    expect(workspace.containers).not.toBe(before);
    await answer(0);
    await preview();
    expect(listed).toHaveBeenCalledOnce();
  });
});

describe('a review asked for before its workspace is there', () => {
  /** The workspace entered again, its reads held or refused: it has no boards until they are there. */
  async function entering(first: 'held' | 'refused') {
    const made = await reviewing();
    const { backend, workspace, workspaceId } = made;
    const listing = backend.users.bind(backend);
    let go: () => void = () => undefined;
    const held = new Promise<void>((resolve) => {
      go = resolve;
    });
    const listed = vi.spyOn(backend, 'users').mockImplementationOnce(async (...asked) => {
      if (first === 'refused') throw new BackendError(500);
      await held;
      return listing(...asked);
    });
    const cards = vi.spyOn(backend, 'cards');
    const entered = workspace.enter(workspaceId, true);
    if (first === 'refused') await entered;
    expect(listed).toHaveBeenCalledOnce();
    show(made);
    await settle();
    return { ...made, cards, entered, go };
  }

  it('waits for the boards, and then counts them', async () => {
    const { workspace, cards, entered, go } = await entering('held');
    expect(workspace.info).toBeDefined();
    expect(workspace.containers).toEqual([]);
    expect(screen.queryByTestId('review-preview')).toBeNull();
    expect(screen.getByText('Putting your review together')).toBeInTheDocument();
    expect(cards).not.toHaveBeenCalled();
    go();
    await entered;
    expect(await preview()).toHaveTextContent('Completed: 1');
  });

  it('says that the workspace could not be loaded, and tries again at a press', async () => {
    const { workspace } = await entering('refused');
    expect(workspace.entered).toBe('failed');
    expect(screen.queryByTestId('review-preview')).toBeNull();
    const problem = screen.getByTestId('review-workspace-failed');
    expect(problem).toHaveTextContent(`Couldn't load: ${workspace.info?.title ?? ''}`);
    await fireEvent.click(within(problem).getByRole('button'));
    expect(await preview()).toHaveTextContent('Completed: 1');
  });
});

describe('saving a review', () => {
  it('adds one entry to the journal chosen, and opens it', async () => {
    const made = await reviewing();
    const { workspaceId, journals } = made;
    await journals.createJournal(workspaceId, { title: 'Team notes' });
    const second = await journals.createJournal(workspaceId, { title: 'Reviews' });
    const creating = vi.spyOn(journals, 'createEntry');
    const { onOpenEntry } = show(made);
    await preview();
    await fireEvent.change(await screen.findByTestId('review-journal'), {
      target: { value: second.id },
    });
    const save = screen.getByTestId('review-save-entry');
    await Promise.all([fireEvent.click(save), fireEvent.click(save)]);
    const open = await screen.findByTestId('review-open-entry');
    expect(creating).toHaveBeenCalledOnce();
    const { entries } = await journals.listEntries(second.id);
    expect(entries).toMatchObject([{ tags: ['weekly-review'] }]);
    expect(entries[0]?.title).toContain('Weekly review');
    expect(entries[0]?.previewText).toContain('Paper');
    await fireEvent.click(open);
    expect(onOpenEntry).toHaveBeenCalledWith(second.id, entries[0]?.id);
  });

  it('keeps the journal chosen, and what was saved, over another period and back', async () => {
    const made = await reviewing();
    await made.journals.createJournal(made.workspaceId, { title: 'Team notes' });
    const second = await made.journals.createJournal(made.workspaceId, { title: 'Reviews' });
    show(made);
    await preview();
    await fireEvent.change(await screen.findByTestId('review-journal'), {
      target: { value: second.id },
    });
    await waitFor(() => {
      expect(screen.getByTestId('review-save-entry')).toBeEnabled();
    });
    await fireEvent.click(screen.getByTestId('review-save-entry'));
    await screen.findByTestId('review-open-entry');
    await fireEvent.click(screen.getByTestId('review-period-lastWeek'));
    await waitFor(() => {
      expect(screen.getByTestId('review-save-entry')).toBeEnabled();
    });
    expect(screen.getByTestId('review-journal')).toHaveValue(second.id);
    await fireEvent.click(screen.getByTestId('review-period-thisWeek'));
    await screen.findByTestId('review-open-entry');
    expect((await made.journals.listEntries(second.id)).entries).toHaveLength(1);
  });

  it('says what refused it, and can be tried again', async () => {
    const made = await reviewing();
    const { id } = await made.journals.createJournal(made.workspaceId, { title: 'Reviews' });
    vi.spyOn(made.journals, 'createEntry').mockRejectedValueOnce(new BackendError(500));
    show(made);
    await preview();
    await fireEvent.click(await screen.findByTestId('review-save-entry'));
    await screen.findByTestId('review-save-problem');
    await fireEvent.click(screen.getByTestId('review-save-entry'));
    await screen.findByTestId('review-open-entry');
    expect((await made.journals.listEntries(id)).entries).toHaveLength(1);
  });

  it('says there is no journal where there is none, and still gives the text', async () => {
    const made = await reviewing();
    show(made);
    await preview();
    expect(await screen.findByTestId('review-no-journal')).toHaveTextContent('no journal yet');
    expect(screen.queryByTestId('review-save-entry')).toBeNull();
    expect(screen.getByTestId('review-copy')).toBeEnabled();
  });

  it('offers no journal the reader may only view', async () => {
    const made = await reviewing();
    const theirs = await made.other.journals();
    await theirs.createJournal(made.workspaceId, { title: 'Read me', minimumRole: 'viewer' });
    show(made);
    await preview();
    expect(await screen.findByTestId('review-no-journal')).toHaveTextContent('not write in them');
  });

  it('says that they are a member now where they joined and the entry was refused', async () => {
    const made = await reviewing();
    const theirs = await made.other.journals();
    const { id } = await theirs.createJournal(made.workspaceId, { title: 'Shared' });
    vi.spyOn(made.journals, 'createEntry').mockRejectedValueOnce(new BackendError(500));
    const joining = vi.spyOn(made.backend, 'joinContainer');
    show(made);
    await preview();
    await fireEvent.click(await screen.findByTestId('review-save-entry'));
    expect(await screen.findByTestId('review-save-problem')).toHaveTextContent(
      "You're now a member of this journal, but the review isn't in it yet.",
    );
    expect(screen.getByTestId('review-save-about')).not.toHaveTextContent('makes you a member');
    await fireEvent.click(screen.getByTestId('review-save-entry'));
    await screen.findByTestId('review-open-entry');
    expect(joining).toHaveBeenCalledOnce();
    expect((await theirs.listEntries(id)).entries).toHaveLength(1);
  });

  it('joins a journal of another member’s that is open to writers, once it is saved there', async () => {
    const made = await reviewing();
    const theirs = await made.other.journals();
    const { id } = await theirs.createJournal(made.workspaceId, { title: 'Shared' });
    const joining = vi.spyOn(made.backend, 'joinContainer');
    show(made);
    await preview();
    const save = await screen.findByTestId('review-save-entry');
    expect(screen.getByTestId('review-save-about')).toHaveTextContent('makes you a member');
    expect(joining).not.toHaveBeenCalled();
    await fireEvent.click(save);
    await screen.findByTestId('review-open-entry');
    expect((await theirs.listEntries(id)).entries).toHaveLength(1);
  });
});

describe('the journals offered', () => {
  /** `count` journals listed, of which `writable` may be written in and `gone` are not there. */
  async function listing(count: number, writable: (at: number) => boolean, gone = [0]) {
    const made = await reviewing();
    const { backend, workspaceId, journals } = made;
    const { id } = await journals.createJournal(workspaceId, { title: 'One' });
    const one = await backend.container(id);
    const listed = Array.from({ length: count }, (_, at) => ({
      ...one,
      id: `j${at}`,
      title: `J${at}`,
    }));
    vi.spyOn(backend, 'journalList').mockResolvedValue(listed);
    const probe = vi.spyOn(backend, 'container').mockImplementation((asked) => {
      const at = Number(asked.slice(1));
      if (gone.includes(at)) return Promise.reject(new BackendError(at % 2 ? 403 : 404));
      const { joinPermissions: _join, ...read } = one;
      const permissions = { ...one.permissions, canEdit: writable(at) };
      return Promise.resolve({ ...read, id: asked, permissions });
    });
    probe.mockClear();
    const { journals: offered, unasked } = await reviewJournals(backend, workspaceId);
    return { made, offered, unasked, probe };
  }

  it('have the one to write in that comes after fifty to read', async () => {
    const { offered, unasked } = await listing(70, (at) => at === 65);
    expect(unasked).toBe(0);
    expect(offered).toHaveLength(50);
    expect(offered[0]).toEqual({ id: 'j65', title: 'J65', writes: 'member' });
    expect(offered.filter(({ writes }) => writes)).toHaveLength(1);
  });

  it('lack those that are gone or closed since they were listed, and no other', async () => {
    const { offered } = await listing(6, () => true, [1, 2]);
    expect(offered.map(({ id }) => id)).toEqual(['j0', 'j3', 'j4', 'j5']);
  });

  it('are sought among a hundred at most, and the others are said to be left', async () => {
    const { made, offered, unasked, probe } = await listing(340, (at) => at === 80);
    expect(probe).toHaveBeenCalledTimes(100);
    expect(unasked).toBe(240);
    expect(offered[0]?.id).toBe('j80');
    show(made);
    expect(await screen.findByTestId('review-journals-unasked')).toHaveTextContent(': 240');
  });
});

describe('a diary', () => {
  it('is left alone by a review of the very space it is in', async () => {
    const made = await reviewing();
    const { workspace, own, diaryId, journals } = made;
    await workspace.enter(own.id);
    const { id } = await journals.createJournal(own.id, { title: 'My notes' });
    expect(workspace.info?.id).toBe(own.id);
    // The sidebar lists the diaries of a space as it is entered: from here on it is the review.
    touched.length = 0;
    show(made);
    const text = (await preview()).textContent;
    expect(text).toContain('Total: 45m');
    expect(text).not.toMatch(/diary|secret/i);
    const journal = await screen.findByTestId<HTMLSelectElement>('review-journal');
    expect([...journal.options].map((one) => one.value)).toEqual([id]);
    expect(id).not.toBe(diaryId);
    await fireEvent.click(screen.getByTestId('review-save-entry'));
    await screen.findByTestId('review-open-entry');
    expect((await journals.listEntries(id)).entries).toHaveLength(1);
  });

  it('is no journal: it is not listed, and by its identifier is refused unasked', async () => {
    const made = await reviewing();
    const { backend, own, diaryId } = made;
    expect((await reviewJournals(backend, own.id)).journals).toEqual([]);
    const creating = vi.spyOn(made.journals, 'createEntry');
    const entry = { title: 'Review', tag: 'weekly-review', body: { type: 'doc' } };
    await expect(saveReview(backend, own.id, diaryId, entry)).rejects.toThrow('journal');
    expect(creating).not.toHaveBeenCalled();
  });
});

describe('the reader’s part in it', () => {
  it('leaves out cards of others', async () => {
    const made = await reviewing();
    await made.backend.createCard(made.boardId, {
      title: 'Not mine',
      properties: { [STATUS]: 'done', [OWNER]: 'somebody-else', due: { from: '2026-12-24' } },
    });
    show(made);
    expect((await preview()).textContent).not.toContain('Not mine');
  });
});
