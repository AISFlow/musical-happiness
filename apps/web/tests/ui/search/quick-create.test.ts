/**
 * Making a card, a page of a wiki, an entry of a journal and an expense of a
 * trip in the palette: in the place shown or the first the reader may write
 * in, through the backend's own calls; what was typed kept when it is refused,
 * to try again; never by the Enter that ends a syllable, nor twice; and
 * nothing more of it once the palette is closed or its workspace left.
 */
import { cleanup, fireEvent, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';

import { forgetRecentPlaces } from '../../../src/app/recent-places.ts';
import { firstKanban } from '$lib/state/workspace-entry.ts';
import { BackendError } from '$lib/state/backend.ts';
import { dateOfInstant } from '$lib/logic/dates.ts';

import { settle } from '../../state/support.ts';
import {
  field,
  openForm,
  openPalette,
  paletteWorld,
  placesIn,
  press,
  typeIn,
  type PaletteWorld,
  type Places,
} from './palette-support.ts';

beforeAll(() => {
  Element.prototype.scrollIntoView = vi.fn();
});

afterEach(() => {
  cleanup();
  forgetRecentPlaces();
});

async function loaded(): Promise<PaletteWorld & { places: Places }> {
  const made = await paletteWorld();
  const places = await placesIn(made, made.shared);
  await made.workspace.load(made.shared);
  return { ...made, places };
}

const title = (): HTMLElement => screen.getByTestId('create-title');
const value = (testId: string): string => screen.getByTestId<HTMLInputElement>(testId).value;
const make = (): Promise<boolean> => press(title(), 'Enter');
const offline = (): BackendError => new BackendError(0);

/** A promise and the ways to settle it. */
function held<T>() {
  let resolve: (value: T) => void = () => undefined;
  let reject: (error: unknown) => void = () => undefined;
  const promise = new Promise<T>((settled, refused) => {
    resolve = settled;
    reject = refused;
  });
  return { promise, resolve, reject };
}

describe('a card', () => {
  it('goes to the board shown, with its due date, and is gone to from there', async () => {
    const made = await loaded();
    // Not the first of the sidebar, which would be offered without being shown.
    const board = made.workspace.containers.find((one) => one.title === 'Content calendar');
    if (!board) throw new Error('the seed has no calendar');
    const create = vi.spyOn(made.backend, 'createCard');
    made.router.go({ workspaceId: made.shared, boardId: board.id });
    await openPalette(made);
    await openForm('card');
    expect(value('create-target')).toBe(board.id);
    expect(title()).toHaveFocus();
    await typeIn('create-title', '  Call the lab ');
    await typeIn('create-date', '2026-12-30');
    await make();

    const said = await screen.findByTestId('create-made');
    expect(said).toHaveTextContent(`Created “Call the lab” in ${board.title}.`);
    expect(create).toHaveBeenCalledOnce();
    const card = (await made.backend.cards(board.id)).find((one) => one.title === 'Call the lab');
    if (!card) throw new Error('no card was made');
    expect(Object.values(card.fields.properties)).toContainEqual({ from: '2026-12-30' });

    expect(screen.getByTestId('create-open')).toHaveFocus();
    await fireEvent.click(screen.getByTestId('create-open'));
    await waitFor(() => {
      expect(made.router.route).toMatchObject({ boardId: board.id, cardId: card.id });
    });
    await waitFor(() => {
      expect(screen.queryByTestId('search-dialog')).toBeNull();
    });
  });

  it('is on the board the page has open without reading it again', async () => {
    const made = await loaded();
    const first = made.workspace.sidebar.flatMap((entry) => entry.containers)[0];
    const board = first && (await made.workspace.openBoard(first.id));
    if (!board) throw new Error('the seed has no board');
    made.router.go({ workspaceId: made.shared, boardId: board.boardId });
    await openPalette(made);
    await openForm('card');
    await typeIn('create-title', 'Heard of');
    await make();
    await screen.findByTestId('create-made');
    await waitFor(() => {
      expect(board.realCards.map((card) => card.title)).toContain('Heard of');
    });
  });

  it('goes first to a board the reader may write in, and not where they only read', async () => {
    const made = await loaded();
    const readable = made.workspace.containers.filter((one) => one.kind === 'board');
    const kept = readable.find((one) => one.title === 'Customer contacts');
    for (const board of readable) {
      if (board === kept) continue;
      const members = made.world.members.get(board.id) ?? [];
      made.world.members.set(
        board.id,
        members.map((one) => ({ ...one, role: 'viewer' as const })),
      );
    }
    const create = vi.spyOn(made.backend, 'createCard');
    await openPalette(made);
    await openForm('card');
    expect(value('create-target')).toBe(kept?.id);

    // Another chosen, one only read: said at once, and nothing is sent.
    const other = readable.find((board) => board !== kept);
    await fireEvent.change(screen.getByTestId('create-target'), { target: { value: other?.id } });
    expect(await screen.findByRole('alert')).toHaveTextContent('You can only read this one.');
    await typeIn('create-title', 'Nowhere');
    await make();
    await settle();
    expect(create).not.toHaveBeenCalled();
    expect(value('create-title')).toBe('Nowhere');
  });

  it('joins an open board first, as writing on its page does', async () => {
    const made = await paletteWorld();
    const { board: open } = await made.other.createBoard(
      made.shared,
      { title: 'Open board', visibility: 'open' },
      firstKanban([], 'Board'),
    );
    await made.workspace.load(made.shared);
    made.router.go({ workspaceId: made.shared, boardId: open.id });
    const join = vi.spyOn(made.backend, 'joinContainer');
    await openPalette(made);
    await openForm('card');
    expect(value('create-target')).toBe(open.id);
    expect(join).not.toHaveBeenCalled();
    await typeIn('create-title', 'First of mine');
    await make();
    await screen.findByTestId('create-made');
    expect(join).toHaveBeenCalledExactlyOnceWith(open.id);
    const cards = await made.backend.cards(open.id);
    expect(cards.map((card) => card.title)).toContain('First of mine');
  });
});

describe('a page of a wiki', () => {
  it('is made and gone to at once', async () => {
    const made = await loaded();
    await openPalette(made);
    await openForm('page');
    await typeIn('create-title', 'Onboarding');
    await make();
    await waitFor(() => {
      expect(made.router.route).toMatchObject({ kind: 'wiki', wikiId: made.places.wiki.id });
    });
    const pages = await made.backend.wiki.pages(made.places.wiki.id);
    const page = pages.find((one) => one.title === 'Onboarding');
    expect(made.router.route).toMatchObject({ pageId: page?.id });
    await waitFor(() => {
      expect(screen.queryByTestId('search-dialog')).toBeNull();
    });
  });
});

describe('an entry of a journal', () => {
  it('has the note as its body, a paragraph a line, and is never a diary’s', async () => {
    const made = await loaded();
    const diary = vi.spyOn(made.backend.diary, 'createEntry');
    await openPalette(made);
    await openForm('journal_entry');
    await typeIn('create-title', 'Run 12');
    await typeIn('create-note', 'Gel looks fine.\n\nRepeat on Monday.');
    // Enter in the note is a line of it; with the modifier it makes the entry.
    const note = screen.getByTestId('create-note');
    await press(note, 'Enter');
    await settle();
    expect(screen.queryByTestId('create-made')).toBeNull();
    await press(note, 'Enter', { ctrlKey: true });
    await screen.findByTestId('create-made');

    const journals = await made.backend.journals();
    const { id } = made.places.journal;
    const { entries } = await journals.listEntries(id);
    expect(entries).toHaveLength(1);
    const entry = await journals.getEntry(id, entries[0]?.id ?? '');
    expect(entry.title).toBe('Run 12');
    expect(entry.body?.content?.map((block) => block.content?.[0]?.text)).toEqual([
      'Gel looks fine.',
      'Repeat on Monday.',
    ]);
    expect(diary).not.toHaveBeenCalled();
  });
});

describe('an entry with one of its two alone', () => {
  it.each([
    ['a title', { 'create-title': 'Only a title' }, 'Only a title', null],
    ['a note', { 'create-note': 'Only a note' }, '', 'Only a note'],
  ])('is made of %s', async (_, typed, titled, noted) => {
    const made = await loaded();
    const journals = await made.backend.journals();
    vi.spyOn(made.backend, 'journals').mockResolvedValue(journals);
    const create = vi.spyOn(journals, 'createEntry');
    await openPalette(made);
    await openForm('journal_entry');
    for (const [testId, text] of Object.entries(typed)) await typeIn(testId, text);
    await fireEvent.click(screen.getByTestId('create-submit'));
    expect(await screen.findByTestId('create-made')).toHaveTextContent('Only a');
    const [id, draft] = create.mock.calls[0] ?? [];
    expect(id).toBe(made.places.journal.id);
    expect(draft?.title).toBe(titled);
    // No empty paragraph for a note that is not there: the server has no use of one.
    expect(draft?.body?.content?.[0]?.content?.[0]?.text ?? null).toBe(noted);
  });
});

describe('an expense of a trip', () => {
  it('starts in the trip’s currency on a day of the trip, and is added to it', async () => {
    const made = await loaded();
    const trips = await made.backend.trips();
    const { id } = made.places.trip;
    await trips.putSettings(made.shared, id, {
      defaultTripCurrency: 'JPY',
      startDate: '2031-05-01',
      endDate: '2031-05-09',
    });
    await openPalette(made);
    await openForm('expense');
    await waitFor(() => {
      expect(value('create-currency')).toBe('JPY');
    });
    expect(value('create-date')).toBe('2031-05-01');
    await typeIn('create-title', 'Ramen');
    await typeIn('create-amount', '1,200');
    await make();
    expect(await screen.findByTestId('create-made')).toHaveTextContent('Created “Ramen” in Jeju.');
    const { expenses } = await trips.snapshot(made.shared, id);
    expect(expenses).toMatchObject([
      { title: 'Ramen', amountMinor: 1200, currency: 'JPY', expenseDate: '2031-05-01' },
    ]);
  });

  it('keeps the currency typed when the trip is changed, and says what is wrong with the sum', async () => {
    const made = await paletteWorld();
    const { trip } = await placesIn(made, made.shared);
    const trips = await made.backend.trips();
    const second = await trips.createTrip(made.shared, { title: 'Busan', visibility: 'private' });
    await trips.putSettings(made.shared, second.id, { defaultTripCurrency: 'EUR' });
    await made.workspace.load(made.shared);
    made.router.go({ workspaceId: made.shared, tripId: trip.id });
    await openPalette(made);
    await openForm('expense');
    await waitFor(() => {
      expect(value('create-currency')).not.toBe('');
    });
    const zone = made.workspace.regional.timeZone;
    expect(value('create-date')).toBe(dateOfInstant(Date.now(), zone));

    const target = screen.getByTestId('create-target');
    await fireEvent.change(target, { target: { value: second.id } });
    await waitFor(() => {
      expect(value('create-currency')).toBe('EUR');
    });
    await typeIn('create-currency', 'USD');
    await fireEvent.change(target, { target: { value: trip.id } });
    await settle();
    expect(value('create-currency')).toBe('USD');

    await typeIn('create-title', 'Taxi');
    await typeIn('create-amount', 'about ten');
    await make();
    expect(await screen.findByRole('alert')).toHaveTextContent('Write the amount as a number');
    expect(value('create-amount')).toBe('about ten');
  });

  /** Two trips, each with a currency and days of its own, the first shown; the second’s settings held. */
  async function twoTrips() {
    const made = await paletteWorld();
    const { trip: dollars } = await placesIn(made, made.shared);
    const trips = await made.backend.trips();
    vi.spyOn(made.backend, 'trips').mockResolvedValue(trips);
    const yen = await trips.createTrip(made.shared, { title: 'Osaka', visibility: 'private' });
    const days = { startDate: '2031-05-01', endDate: '2031-05-09' };
    await trips.putSettings(made.shared, dollars.id, { defaultTripCurrency: 'USD', ...days });
    await trips.putSettings(made.shared, yen.id, {
      defaultTripCurrency: 'JPY',
      startDate: '2032-06-01',
      endDate: '2032-06-09',
    });
    await made.workspace.load(made.shared);
    made.router.go({ workspaceId: made.shared, tripId: dollars.id });
    const slow = held<undefined>();
    const snapshot = trips.snapshot.bind(trips);
    vi.spyOn(trips, 'snapshot').mockImplementation(async (workspaceId, id) => {
      if (id === yen.id) await slow.promise;
      return snapshot(workspaceId, id);
    });
    await openPalette(made);
    await openForm('expense');
    await waitFor(() => {
      expect(value('create-currency')).toBe('USD');
    });
    const choose = (id: string) =>
      fireEvent.change(screen.getByTestId('create-target'), { target: { value: id } });
    return { made, yen, dollars, slow, choose, add: vi.spyOn(trips, 'add') };
  }

  it('is not written with the currency and the day of the trip chosen before', async () => {
    const { made, yen, slow, choose, add } = await twoTrips();
    await typeIn('create-title', 'Ramen');
    await typeIn('create-amount', '1200');
    await choose(yen.id);
    expect(value('create-currency')).toBe('');
    expect(value('create-date')).toBe('');
    await make();
    expect(await screen.findByRole('alert')).toHaveTextContent('Write the currency as a code');
    expect(add).not.toHaveBeenCalled();

    // Its own come, and what was said of there being none goes.
    slow.resolve(undefined);
    await waitFor(() => {
      expect(value('create-currency')).toBe('JPY');
    });
    expect(value('create-date')).toBe('2032-06-01');
    expect(screen.queryByRole('alert')).toBeNull();
    await make();
    await screen.findByTestId('create-made');
    expect(add).toHaveBeenCalledExactlyOnceWith(made.shared, yen.id, 'expenses', {
      title: 'Ramen',
      amountMinor: 1200,
      currency: 'JPY',
      expenseDate: '2032-06-01',
    });
  });

  it('starts as the trip chosen last says, though another answers after it', async () => {
    const { yen, dollars, slow, choose } = await twoTrips();
    await choose(yen.id);
    await choose(dollars.id);
    await waitFor(() => {
      expect(value('create-currency')).toBe('USD');
    });
    slow.resolve(undefined);
    await settle();
    expect(value('create-currency')).toBe('USD');
    expect(value('create-date')).toBe('2031-05-01');
  });

  it('keeps what was typed on another trip, though the trip before starts with the same', async () => {
    const { made, yen, slow, choose, add } = await twoTrips();
    await typeIn('create-title', 'Card fee');
    await typeIn('create-amount', '3');
    await typeIn('create-currency', 'USD');
    await typeIn('create-date', '2031-05-01');
    await choose(yen.id);
    expect(value('create-currency')).toBe('USD');
    expect(value('create-date')).toBe('2031-05-01');
    slow.resolve(undefined);
    await settle();
    expect(value('create-currency')).toBe('USD');
    await make();
    await screen.findByTestId('create-made');
    expect(add).toHaveBeenCalledExactlyOnceWith(
      made.shared,
      yen.id,
      'expenses',
      expect.objectContaining({ currency: 'USD', expenseDate: '2031-05-01' }),
    );
  });
});

describe('a refusal', () => {
  it.each(['card', 'page', 'journal_entry', 'expense'] as const)(
    'of a %s leaves what was typed, says why, and is tried again',
    async (kind) => {
      const made = await loaded();
      const [journals, trips] = await Promise.all([made.backend.journals(), made.backend.trips()]);
      vi.spyOn(made.backend, 'journals').mockResolvedValue(journals);
      vi.spyOn(made.backend, 'trips').mockResolvedValue(trips);
      const write = {
        card: () => vi.spyOn(made.backend, 'createCard').mockRejectedValueOnce(offline()),
        page: () => vi.spyOn(made.backend.wiki, 'createPage').mockRejectedValueOnce(offline()),
        journal_entry: () => vi.spyOn(journals, 'createEntry').mockRejectedValueOnce(offline()),
        expense: () => vi.spyOn(trips, 'add').mockRejectedValueOnce(offline()),
      }[kind]();
      await openPalette(made);
      await openForm(kind);
      const typed: Record<string, string> = { 'create-title': 'Kept' };
      if (kind === 'journal_entry') typed['create-note'] = 'Kept too';
      if (kind === 'expense') {
        await waitFor(() => {
          expect(value('create-currency')).not.toBe('');
        });
        typed['create-amount'] = '42';
        typed['create-currency'] = 'USD';
        typed['create-date'] = '2026-12-24';
      }
      for (const [testId, text] of Object.entries(typed)) await typeIn(testId, text);
      await make();
      const alert = await screen.findByRole('alert');
      expect(alert).not.toBeEmptyDOMElement();
      expect(title()).toHaveAttribute('aria-describedby', alert.id);
      for (const [testId, text] of Object.entries(typed)) expect(value(testId)).toBe(text);

      await make();
      await waitFor(() => {
        expect(screen.queryByTestId('create-form')).toBeNull();
      });
      expect(write).toHaveBeenCalledTimes(2);
      expect(write.mock.calls[1]).toEqual(write.mock.calls[0]);
    },
  );

  it('of an empty title is said without asking the server', async () => {
    const made = await loaded();
    const create = vi.spyOn(made.backend, 'createCard');
    await openPalette(made);
    await openForm('card');
    await make();
    expect(await screen.findByRole('alert')).toHaveTextContent('Write a title.');
    expect(create).not.toHaveBeenCalled();
  });
});

describe('a form being sent', () => {
  it.each(['card', 'page', 'journal_entry', 'expense'] as const)(
    'takes no more of a %s, which the answer would throw away, until it is refused',
    async (kind) => {
      const made = await loaded();
      const answer = held<never>();
      await openPalette(made);
      await openForm(kind);
      if (kind === 'expense') {
        await waitFor(() => {
          expect(value('create-date')).not.toBe('');
        });
        await typeIn('create-amount', '42');
        await typeIn('create-currency', 'USD');
      }
      await typeIn('create-title', 'Sent');
      vi.spyOn(made.backend, 'createCard').mockReturnValue(answer.promise);
      vi.spyOn(made.backend.wiki, 'createPage').mockReturnValue(answer.promise);
      vi.spyOn(made.backend, 'journals').mockReturnValue(answer.promise);
      vi.spyOn(made.backend, 'trips').mockReturnValue(answer.promise);
      const form = screen.getByTestId('create-form');
      const typed = [...form.querySelectorAll<HTMLInputElement>('input, textarea')];
      expect(typed.length).toBeGreaterThan(0);
      expect(typed.filter((one) => one.readOnly)).toEqual([]);
      await make();
      await waitFor(() => {
        expect(typed.filter((one) => !one.readOnly)).toEqual([]);
      });
      expect(screen.getByTestId('create-target')).toBeDisabled();
      // The focus stays: the reader is told there what comes of it.
      expect(title()).toHaveFocus();

      answer.reject(offline());
      await screen.findByRole('alert');
      expect(typed.filter((one) => one.readOnly)).toEqual([]);
      expect(screen.getByTestId('create-target')).toBeEnabled();
      expect(value('create-title')).toBe('Sent');
    },
  );

  it('is not sent with a note no entry has room for, which stays to be shortened', async () => {
    const made = await loaded();
    const journals = await made.backend.journals();
    vi.spyOn(made.backend, 'journals').mockResolvedValue(journals);
    const create = vi.spyOn(journals, 'createEntry');
    await openPalette(made);
    await openForm('journal_entry');
    const long = 'line\n'.repeat(50_000);
    await typeIn('create-note', long);
    await make();
    expect(await screen.findByRole('alert')).toHaveTextContent('The note is too long');
    expect(create).not.toHaveBeenCalled();
    expect(value('create-note')).toBe(long);
    await typeIn('create-note', 'line');
    await make();
    await screen.findByTestId('create-made');
    expect(create).toHaveBeenCalledOnce();
  });
});

describe('the place chosen, as it is changed by another meanwhile', () => {
  it('has the due date it has now: none once its column is gone', async () => {
    const made = await loaded();
    const board = made.workspace.containers.find((one) => one.title === 'Content calendar');
    if (!board) throw new Error('the seed has no calendar');
    made.router.go({ workspaceId: made.shared, boardId: board.id });
    const create = vi.spyOn(made.backend, 'createCard');
    await openPalette(made);
    await openForm('card');
    await typeIn('create-title', 'Undated');
    await typeIn('create-date', '2026-12-30');
    const dates = board.cardProperties.filter((one) => one.type === 'date').map(({ id }) => id);
    await made.other.patchContainer(board.id, { deletedCardProperties: dates });
    await waitFor(() => {
      expect(screen.queryByTestId('create-date')).toBeNull();
    });
    await make();
    await screen.findByTestId('create-made');
    expect(create).toHaveBeenCalledExactlyOnceWith(board.id, { title: 'Undated', properties: {} });
  });

  it('is written as it is once the reader has joined it, not as it was when they asked', async () => {
    const made = await paletteWorld();
    const { board: open } = await made.other.createBoard(
      made.shared,
      { title: 'Open board', visibility: 'open' },
      firstKanban([], 'Board'),
    );
    await made.other.patchContainer(open.id, {
      updatedCardProperties: [{ id: 'due', name: 'Due', type: 'date', options: [] }],
    });
    await made.workspace.load(made.shared);
    made.router.go({ workspaceId: made.shared, boardId: open.id });
    const joins = made.backend.joinContainer.bind(made.backend);
    vi.spyOn(made.backend, 'joinContainer').mockImplementation(async (id) => {
      const member = await joins(id);
      // Told to its members, of whom the reader is one by now.
      await made.other.patchContainer(open.id, { deletedCardProperties: ['due'] });
      await settle();
      return member;
    });
    const create = vi.spyOn(made.backend, 'createCard');
    await openPalette(made);
    await openForm('card');
    await typeIn('create-title', 'Undated');
    await typeIn('create-date', '2026-12-30');
    await make();
    await screen.findByTestId('create-made');
    expect(create).toHaveBeenCalledExactlyOnceWith(open.id, { title: 'Undated', properties: {} });
  });

  it('is said to be gone once it is deleted, and another is taken instead', async () => {
    const made = await loaded();
    const doomed = made.workspace.containers.find((one) => one.title === 'Content calendar');
    if (!doomed) throw new Error('the seed has no calendar');
    made.router.go({ workspaceId: made.shared, boardId: doomed.id });
    const create = vi.spyOn(made.backend, 'createCard');
    await openPalette(made);
    await openForm('card');
    await typeIn('create-title', 'Moved');
    await made.backend.deleteContainer(doomed.id);
    expect(await screen.findByRole('alert')).toHaveTextContent('This place is no longer here.');
    await make();
    await settle();
    expect(create).not.toHaveBeenCalled();
    expect(value('create-title')).toBe('Moved');

    const { value: next } = screen.getByTestId('create-target').querySelector('option') ?? {};
    await fireEvent.change(screen.getByTestId('create-target'), { target: { value: next } });
    expect(screen.queryByRole('alert')).toBeNull();
    await make();
    await screen.findByTestId('create-made');
    expect(create.mock.calls.map(([id]) => id)).toEqual([next]);
  });
});

describe('the keys of the form', () => {
  it.each([
    ['as Chrome says it', { isComposing: true }],
    ['as Safari says it, the composition already over', { keyCode: 229 }],
  ])('leave an input method its own, %s', async (_, composing) => {
    const made = await loaded();
    const create = vi.spyOn(made.backend, 'createCard');
    await openPalette(made);
    await openForm('card');
    await press(title(), 'Backspace', composing);
    await typeIn('create-title', '회의 준비');
    await press(title(), 'Enter', composing);
    await press(title(), 'Escape', composing);
    await settle();
    expect(create).not.toHaveBeenCalled();
    expect(value('create-title')).toBe('회의 준비');
    await make();
    await screen.findByTestId('create-made');
    expect(create).toHaveBeenCalledOnce();
  });

  it('go back to the commands: Backspace in an empty title, Escape from anywhere', async () => {
    await openPalette(await loaded());
    await openForm('card');
    await typeIn('create-title', 'Half');
    await press(title(), 'Backspace');
    expect(screen.getByTestId('create-form')).toBeInTheDocument();
    await press(title(), 'Escape');
    await waitFor(() => {
      expect(field()).toHaveFocus();
    });
    expect(field()).toHaveValue('>');
    expect(screen.getByTestId('search-dialog')).toBeInTheDocument();

    // In again, what was typed is there; emptied, Backspace goes out.
    await openForm('card');
    expect(value('create-title')).toBe('Half');
    await typeIn('create-title', '');
    // Held down to empty the field, it stops there.
    await press(title(), 'Backspace', { repeat: true });
    expect(screen.getByTestId('create-form')).toBeInTheDocument();
    await press(title(), 'Backspace');
    await waitFor(() => {
      expect(field()).toHaveFocus();
    });
  });

  it('make one card, however often they are pressed', async () => {
    const made = await loaded();
    const answer = held<never>();
    const create = vi.spyOn(made.backend, 'createCard').mockReturnValue(answer.promise);
    await openPalette(made);
    await openForm('card');
    await typeIn('create-title', 'Once');
    await make();
    await make();
    await fireEvent.click(screen.getByTestId('create-submit'));
    await waitFor(() => {
      expect(create).toHaveBeenCalledOnce();
    });
    answer.reject(offline());
    await screen.findByRole('alert');
    expect(create).toHaveBeenCalledOnce();
  });
});

describe('a form left before the answer', () => {
  it('takes no one from what they went on to type, and says what was made on coming back', async () => {
    const made = await loaded();
    const page = held<Awaited<ReturnType<typeof made.backend.wiki.createPage>>>();
    vi.spyOn(made.backend.wiki, 'createPage').mockReturnValue(page.promise);
    await openPalette(made);
    await openForm('page');
    await typeIn('create-title', 'Slow page');
    await make();
    await settle();
    await fireEvent.click(screen.getByTestId('create-back'));
    await openForm('card');
    await typeIn('create-title', 'Typed meanwhile');
    const before = made.router.route;
    page.resolve({ id: 'made-slowly' } as Awaited<typeof page.promise>);
    await settle();
    expect(made.router.route).toBe(before);
    expect(value('create-title')).toBe('Typed meanwhile');

    await fireEvent.click(screen.getByTestId('create-back'));
    await typeIn('search-field', '>new wiki page');
    await press(field(), 'Enter');
    expect(await screen.findByTestId('create-made')).toHaveTextContent('Created “Slow page”');
  });
});

describe('a palette closed before the answer', () => {
  it('still has the card made that was asked for, once the board is joined', async () => {
    const made = await paletteWorld();
    const { board: open } = await made.other.createBoard(
      made.shared,
      { title: 'Open board', visibility: 'open' },
      firstKanban([], 'Board'),
    );
    await made.workspace.load(made.shared);
    made.router.go({ workspaceId: made.shared, boardId: open.id });
    const joined = held<undefined>();
    const joins = made.backend.joinContainer.bind(made.backend);
    vi.spyOn(made.backend, 'joinContainer').mockImplementation(async (id) => {
      await joined.promise;
      return joins(id);
    });
    await openPalette(made);
    await openForm('card');
    await typeIn('create-title', 'Asked for');
    await make();
    await settle();
    await fireEvent.keyDown(title(), { key: 'Escape' });
    await waitFor(() => {
      expect(field()).toHaveFocus();
    });
    await press(field(), 'Escape');
    await waitFor(() => {
      expect(screen.queryByTestId('search-dialog')).toBeNull();
    });
    joined.resolve(undefined);
    await waitFor(async () => {
      const cards = await made.backend.cards(open.id);
      expect(cards.map((card) => card.title)).toContain('Asked for');
    });
  });

  it('goes nowhere, and says a refusal as of any write', async () => {
    const made = await loaded();
    const page = held<never>();
    vi.spyOn(made.backend.wiki, 'createPage').mockReturnValue(page.promise);
    const report = vi.spyOn(made.workspace, 'report').mockReturnValue(undefined);
    await openPalette(made);
    await openForm('page');
    await typeIn('create-title', 'Late');
    await make();
    await settle();
    await press(title(), 'Escape');
    await waitFor(() => {
      expect(field()).toHaveFocus();
    });
    await press(field(), 'Escape');
    await waitFor(() => {
      expect(screen.queryByTestId('search-dialog')).toBeNull();
    });
    const before = made.router.route;
    page.reject(offline());
    await settle();
    expect(made.router.route).toBe(before);
    expect(report).toHaveBeenCalledWith('save', expect.any(BackendError));
  });

  it.each(['journal_entry', 'expense'] as const)(
    'writes no %s in a workspace left while the calls of its kind are fetched',
    async (kind) => {
      const made = await loaded();
      const [journals, trips] = await Promise.all([made.backend.journals(), made.backend.trips()]);
      const entry = vi.spyOn(journals, 'createEntry');
      const expense = vi.spyOn(trips, 'add');
      await openPalette(made);
      await openForm(kind);
      await typeIn('create-title', 'Late');
      if (kind === 'expense') {
        await waitFor(() => {
          expect(value('create-date')).not.toBe('');
        });
        await typeIn('create-amount', '42');
        await typeIn('create-currency', 'USD');
      }
      const fetched = held<undefined>();
      const asked = [
        vi.spyOn(made.backend, 'journals').mockImplementation(async () => {
          await fetched.promise;
          return journals;
        }),
        vi.spyOn(made.backend, 'trips').mockImplementation(async () => {
          await fetched.promise;
          return trips;
        }),
      ];
      await make();
      await settle();
      expect(asked.flatMap((spy) => spy.mock.calls)).toHaveLength(1);
      await made.workspace.enter(made.own);
      fetched.resolve(undefined);
      await settle();
      expect(entry).not.toHaveBeenCalled();
      expect(expense).not.toHaveBeenCalled();
    },
  );

  it('takes no one to what was made in a workspace they left', async () => {
    const made = await loaded();
    const page = held<Awaited<ReturnType<typeof made.backend.wiki.createPage>>>();
    vi.spyOn(made.backend.wiki, 'createPage').mockReturnValue(page.promise);
    await openPalette(made);
    await openForm('page');
    await typeIn('create-title', 'Late');
    await make();
    await settle();
    await made.workspace.enter(made.own);
    const before = made.router.route;
    page.resolve({ id: 'made-late' } as Awaited<typeof page.promise>);
    await settle();
    expect(made.router.route).toBe(before);
    await waitFor(() => {
      expect(screen.queryByTestId('search-dialog')).toBeNull();
    });
  });
});
