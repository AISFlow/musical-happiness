/**
 * Today on a trip: its note marked in the list and a press away, a new expense
 * of the day open on the screen, and the tasks of a note counted as it is written.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import type { ComponentProps } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { DocNode } from '$lib/editor/schema.ts';
import TripNotesNav from '$lib/features/trip/TripNotesNav.svelte';
import TripScreen from '$lib/features/trip/TripScreen.svelte';
import type { TripFiles } from '$lib/features/trip/trip-files.ts';
import { bodyOf, documentOf } from '$lib/state/memory/room-docs.ts';
import type { TripNoteStore } from '$lib/state/trip-note.svelte.ts';
import type { TripStore } from '$lib/state/trip.svelte.ts';

import { shownTrip, tripNote } from './trip-shown.ts';

const FILES: TripFiles = { details: vi.fn(), open: vi.fn() };

/** The elements scrolled into view: jsdom lays nothing out, and has no `scrollIntoView`. */
let revealed: Element[] = [];

beforeEach(() => {
  revealed = [];
  Element.prototype.scrollIntoView = function (this: Element) {
    revealed.push(this);
  };
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const item = (id: string): HTMLElement =>
  screen.getAllByTestId('trip-note-item')[shownTrip().notes.findIndex((note) => note.id === id)] ??
  expect.fail(`no note ${id}`);

describe('the list of the notes', () => {
  function show(given: { selected: string; today: string; notes?: ReturnType<typeof tripNote>[] }) {
    const onSelect = vi.fn();
    const props = {
      notes: shownTrip().notes,
      days: [],
      startDate: '2031-05-01',
      onSelect,
      ...given,
    };
    return { onSelect, props, ...render(TripNotesNav, { props }) };
  }

  it('marks today’s day, and goes to it from another note with the focus', async () => {
    const { onSelect, props, rerender } = show({ selected: 'overview', today: '2031-05-02' });
    expect(within(item('second')).getByTestId('trip-note-today')).toHaveTextContent('Today');
    expect(screen.getAllByTestId('trip-note-today')).toHaveLength(1);

    await fireEvent.click(screen.getByRole('button', { name: 'Jump to today' }));
    expect(onSelect).toHaveBeenCalledExactlyOnceWith('second');
    await waitFor(() => {
      expect(item('second')).toHaveFocus();
    });
    expect(revealed).toContain(item('second'));
    // Open, it is where the reader is: nowhere to jump to.
    await rerender({ ...props, selected: 'second' });
    expect(screen.queryByTestId('trip-jump-today')).toBeNull();
    expect(item('second')).toHaveFocus();
  });

  it('offers no jump on a day without a note, or for a note that is no day', () => {
    const { unmount } = show({ selected: 'overview', today: '2031-05-04' });
    expect(screen.queryByTestId('trip-jump-today')).toBeNull();
    expect(screen.queryByTestId('trip-note-today')).toBeNull();
    unmount();
    show({
      selected: 'overview',
      today: '2031-05-04',
      notes: [
        tripNote('overview', 'overview'),
        tripNote('reserve', 'plan_b', { dayDate: '2031-05-04' }),
      ],
    });
    expect(screen.queryByTestId('trip-jump-today')).toBeNull();
  });

  it('says how many tasks of a note are done, and which has them all done', () => {
    show({
      selected: 'overview',
      today: '2031-06-01',
      notes: [
        tripNote('overview', 'overview', { tasksDone: 2, tasksTotal: 5 }),
        tripNote('first', 'day', { tasksDone: 3, tasksTotal: 3 }),
        tripNote('second', 'day'),
      ],
    });
    const [some, all, ...others] = screen.getAllByTestId('trip-note-tasks');
    expect(some).toHaveTextContent('☑ 2/5');
    expect(some).toHaveTextContent('Tasks done: 2 of 5');
    expect(some).not.toHaveAttribute('data-done');
    expect(all).toHaveTextContent('☑ 3/3');
    expect(all).toHaveAttribute('data-done');
    expect(others).toEqual([]);
  });
});

describe('the trip’s screen', () => {
  beforeEach(() => {
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe = vi.fn();
        unobserve = vi.fn();
        disconnect = vi.fn();
      },
    );
    // Noon of the second day where the device is, whatever its time zone.
    vi.useFakeTimers({ toFake: ['Date'], now: new Date(2031, 4, 2, 12) });
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  const edit = {
    canEdit: true,
    snapshot: undefined,
    problem: undefined,
    closed: false,
    settlementState: 'current',
  } as unknown as TripStore;

  function propsOf(noteId: string, given: Partial<ComponentProps<typeof TripScreen>> = {}) {
    return {
      trip: shownTrip(),
      edit,
      noteId,
      onNote: vi.fn(),
      files: FILES,
      locale: 'en',
      tab: 'notes' as const,
      onTab: vi.fn(),
      ...given,
    };
  }

  function show(noteId: string, open?: TripNoteStore) {
    const props = propsOf(noteId, { open });
    render(TripScreen, { props });
    return props.onNote;
  }

  /** A screen as wide as a laptop's (`true`) or a phone's, as the media queries have it. */
  function screenOf(wide: boolean): void {
    const plain = window.matchMedia.bind(window);
    vi.spyOn(window, 'matchMedia').mockImplementation((query) => {
      const list = plain(query);
      return query.includes('min-width: 1024px') ? Object.assign(list, { matches: wide }) : list;
    });
  }

  const newExpenseDay = async (): Promise<string> => {
    await fireEvent.click(screen.getByTestId('trip-add-expense'));
    return (await screen.findByTestId<HTMLInputElement>('trip-expense-day')).value;
  };

  it('knows today by the device’s clock, and jumps to its note', async () => {
    const onNote = show('first');
    expect(within(item('second')).getByTestId('trip-note-today')).toBeVisible();
    await fireEvent.click(screen.getByTestId('trip-jump-today'));
    expect(onNote).toHaveBeenCalledExactlyOnceWith('second');
  });

  it('starts a new expense on the day note open', async () => {
    show('first');
    expect(await newExpenseDay()).toBe('2031-05-01');
  });

  it('starts a new expense today from a note that is no day', async () => {
    show('reserve');
    expect(await newExpenseDay()).toBe('2031-05-02');
  });

  it('starts it today on a phone at the money, over a note the page alone chose', async () => {
    screenOf(false);
    // Today's note was deleted: behind the money the page has the first day's open.
    render(TripScreen, { props: propsOf('first', { tab: 'money' }) });
    expect(await newExpenseDay()).toBe('2031-05-02');
  });

  it('starts it on the day asked for, though the money covers its note', async () => {
    screenOf(false);
    render(TripScreen, { props: propsOf('first', { tab: 'money', noteAsked: true }) });
    expect(await newExpenseDay()).toBe('2031-05-01');
  });

  it('starts it on the day beside the money on a wide screen', async () => {
    screenOf(true);
    render(TripScreen, { props: propsOf('first', { tab: 'money' }) });
    expect(await newExpenseDay()).toBe('2031-05-01');
  });

  it('starts another trip with no filter of the one before', async () => {
    const props = propsOf('first');
    const { rerender } = render(TripScreen, { props });
    const words = (): HTMLInputElement => screen.getByTestId('trip-filter-search');
    await fireEvent.input(words(), { target: { value: 'soup' } });
    expect(screen.getAllByTestId('trip-expense')).toHaveLength(1);
    await rerender({ ...props, trip: shownTrip() });
    expect(words().value).toBe('soup');
    const other = shownTrip();
    other.container = { ...other.container, id: 'trip-2' };
    await rerender({ ...props, trip: other });
    expect(words().value).toBe('');
    expect(screen.getAllByTestId('trip-expense')).toHaveLength(3);
  });

  it('counts the tasks of the open note as they are ticked in its room', async () => {
    const tasks = (...checked: boolean[]): DocNode => ({
      type: 'doc',
      content: [
        {
          type: 'taskList',
          content: checked.map((done) => ({
            type: 'taskItem',
            attrs: { checked: done },
            content: [{ type: 'paragraph', content: [{ type: 'text', text: 'Pack' }] }],
          })),
        },
      ],
    });
    const doc = documentOf(tasks(true, false, false));
    expect(bodyOf(doc)).toBeTruthy();
    show('first', { noteId: 'first', room: { doc } } as unknown as TripNoteStore);
    // The trip as read has no tasks in the note; its room's document has three.
    await waitFor(() => {
      expect(within(item('first')).getByTestId('trip-note-tasks')).toHaveTextContent('☑ 1/3');
    });
    const list = doc.getXmlFragment('default').get(0) as unknown as {
      get(index: number): { setAttribute(name: string, value: unknown): void };
    };
    list.get(1).setAttribute('checked', true);
    await waitFor(() => {
      expect(within(item('first')).getByTestId('trip-note-tasks')).toHaveTextContent('☑ 2/3');
    });
    expect(screen.getAllByTestId('trip-note-tasks')).toHaveLength(1);
  });
});
