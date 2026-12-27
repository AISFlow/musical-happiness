/**
 * The page of a booking page's address (`/book/<token>`): its free slots by
 * day, booking one, and a slot booked first by someone else, which says so
 * and reads the slots again with what was typed kept. Its address, and the
 * helpers of its slots and of a host's weekly hours.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { settingsOf, slotsByDay, windowsHold } from '$lib/features/booking/booking-slots.ts';
import BookedSlots from '$lib/features/booking/BookedSlots.svelte';
import BookingApp from '$lib/features/booking/BookingApp.svelte';
import BookingPageEditor from '$lib/features/booking/BookingPageEditor.svelte';
import BookingPagesSection from '$lib/features/booking/BookingPagesSection.svelte';
import { BackendError } from '$lib/state/backend.ts';
import type {
  BookedSlot,
  BookingPage,
  Bookings,
  PublicBookingPage,
  PublicBookings,
} from '$lib/state/booking-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { createTestBoard } from '../../logic/support/factory.ts';
import { parseRoute, routePath } from '../../../src/app/route-path.ts';

const HOUR = 3_600_000;
const FIRST = Date.UTC(2026, 11, 14, 1); // 10:00 in Seoul, Monday 14 December
const SLOTS = [FIRST, FIRST + HOUR, FIRST + 24 * HOUR].map((start) => ({
  start,
  end: start + HOUR / 2,
}));

const PAGE: PublicBookingPage = {
  title: 'Office hours',
  description: 'Bring your draft.',
  timeZone: 'Asia/Seoul',
  slotMinutes: 30,
  slots: SLOTS,
};

function shown(claim: PublicBookings['claim'], pages: PublicBookingPage[] = [PAGE]) {
  let reads = 0;
  const read = vi.fn(() => Promise.resolve(pages[Math.min(reads++, pages.length - 1)] ?? PAGE));
  const bookings: PublicBookings = { read, claim };
  render(BookingApp, { bookings: Promise.resolve(bookings), token: 'secret' });
  return { read };
}

async function fill(start: number): Promise<void> {
  await screen.findAllByTestId('booking-slot');
  const slot = screen
    .getAllByTestId('booking-slot')
    .find((button) => button.dataset.start === String(start));
  if (!slot) throw new Error(`no slot at ${String(start)}`);
  await fireEvent.click(slot);
  await fireEvent.input(screen.getByTestId('booking-name'), { target: { value: 'Ada' } });
  await fireEvent.input(screen.getByTestId('booking-email'), {
    target: { value: 'ada@example.com' },
  });
}

afterEach(() => {
  cleanup();
});

describe('the address of a booking page', () => {
  it('is read and written as /book/<token>', () => {
    expect(parseRoute('/book/abc', '')).toEqual({ kind: 'book', bookToken: 'abc' });
    expect(parseRoute('/app/book/a%2Fb', 'app')).toEqual({ kind: 'book', bookToken: 'a/b' });
    expect(parseRoute('/book', '').kind).not.toBe('book');
    expect(routePath({ kind: 'book', bookToken: 'a/b' }, 'app')).toBe('/app/book/a%2Fb');
  });
});

describe('the slots of a booking page', () => {
  it('fall on the days of the reader’s zone, in order', () => {
    const days = slotsByDay([...SLOTS].reverse(), 'Asia/Seoul');
    expect(days.map(({ day }) => day)).toEqual(['2026-12-14', '2026-12-15']);
    expect(days[0]?.slots.map(({ start }) => start)).toEqual([FIRST, FIRST + HOUR]);
    // 01:00 UTC is still the day before in Los Angeles.
    expect(slotsByDay(SLOTS, 'America/Los_Angeles')[0]?.day).toBe('2026-12-13');
  });

  it('are changed by the settings of a page alone, which the server refuses with anything else', () => {
    const page = {
      id: 'p1',
      boardId: 'b1',
      hostId: 'u1',
      token: 'secret',
      createdAt: 1,
      updatedAt: 2,
      title: 'Office hours',
      description: '',
      timeZone: 'Asia/Seoul',
      windows: [{ weekday: 1, start: '09:00', end: '10:00' }],
      slotMinutes: 30,
      daysAhead: 14,
      enabled: true,
    };
    const settings = settingsOf(page);
    expect(Object.keys(settings).sort()).toEqual([
      'daysAhead',
      'description',
      'enabled',
      'slotMinutes',
      'timeZone',
      'title',
      'windows',
    ]);
    expect(settings.windows).toEqual(page.windows);
    expect(settings.windows[0]).not.toBe(page.windows[0]);
  });

  it('come of weekly hours that end after they start, including midnight 24:00', () => {
    expect(windowsHold([{ weekday: 1, start: '09:00', end: '10:00' }])).toBe(true);
    expect(windowsHold([{ weekday: 1, start: '23:00', end: '24:00' }])).toBe(true);
    expect(windowsHold([{ weekday: 1, start: '24:00', end: '24:00' }])).toBe(false);
    expect(windowsHold([{ weekday: 1, start: '09:00', end: '24:01' }])).toBe(false);
    expect(windowsHold([{ weekday: 1, start: '10:00', end: '10:00' }])).toBe(false);
    expect(windowsHold([{ weekday: 8, start: '09:00', end: '10:00' }])).toBe(false);
    expect(windowsHold([{ weekday: 1, start: '9:00', end: '10:00' }])).toBe(false);
  });
});

describe('the page of a booking page', () => {
  it('books the slot chosen, for the name and address given', async () => {
    const claim = vi.fn<PublicBookings['claim']>((_token, asked) =>
      Promise.resolve({
        id: 'booking-1',
        slotStart: asked.slotStart,
        slotEnd: asked.slotStart + HOUR / 2,
        timeZone: 'Asia/Seoul',
      }),
    );
    shown(claim);
    expect(await screen.findByText('Office hours')).toBeTruthy();
    expect(screen.getAllByTestId('booking-slot')).toHaveLength(3);
    await fill(FIRST + HOUR);
    await fireEvent.submit(screen.getByTestId('booking-form'));
    await screen.findByTestId('booking-booked');
    expect(claim).toHaveBeenCalledWith('secret', {
      slotStart: FIRST + HOUR,
      name: 'Ada',
      email: 'ada@example.com',
      note: '',
    });
    expect(screen.getByTestId('booking-booked').textContent).toContain('ada@example.com');
  });

  it('says a slot is free no more, reads the slots again, and keeps what was typed', async () => {
    const claim = vi.fn<PublicBookings['claim']>(() =>
      Promise.reject(new BackendError(409, { reason: 'slot_taken', title: 'Slot taken' })),
    );
    const { read } = shown(claim, [PAGE, { ...PAGE, slots: SLOTS.slice(1) }]);
    await fill(FIRST);
    await fireEvent.submit(screen.getByTestId('booking-form'));
    await waitFor(() => {
      // Not that somebody booked it: a buffer or a full day takes a slot nobody booked.
      expect(screen.getByTestId('booking-problem')).toHaveTextContent(
        'That time is no longer available. Choose another.',
      );
    });
    expect(read).toHaveBeenCalledTimes(2);
    await waitFor(() => {
      expect(screen.getAllByTestId('booking-slot')).toHaveLength(2);
    });
    // The taken slot is chosen no more; the next one chosen keeps the name and address.
    expect(screen.queryByTestId('booking-form')).toBeNull();
    const [next] = screen.getAllByTestId('booking-slot');
    if (!next) throw new Error('no slot left');
    await fireEvent.click(next);
    expect(screen.getByTestId<HTMLInputElement>('booking-name').value).toBe('Ada');
  });

  it('says only that it is not there for an address that offers no slots', async () => {
    const bookings: PublicBookings = {
      read: () => Promise.reject(new BackendError(404, { title: 'Not found' })),
      claim: vi.fn(),
    };
    render(BookingApp, { bookings: Promise.resolve(bookings), token: 'gone' });
    expect(await screen.findByTestId('booking-missing')).toBeTruthy();
  });

  it('aborts an in-flight read when unmounted', async () => {
    let seenSignal: AbortSignal | undefined;
    const bookings: PublicBookings = {
      read: (_token, signal) => {
        seenSignal = signal;
        return new Promise(() => undefined);
      },
      claim: vi.fn(),
    };
    const { unmount } = render(BookingApp, {
      bookings: Promise.resolve(bookings),
      token: 'pending',
    });
    await waitFor(() => {
      expect(seenSignal).toBeDefined();
    });
    expect(seenSignal?.aborted).toBe(false);
    unmount();
    expect(seenSignal?.aborted).toBe(true);
  });
});

describe('host booking management lifecycle and concurrency', () => {
  it('guards double-clicking New booking page against duplicate creates and reloads on board change', async () => {
    let resolveCreate: ((page: BookingPage) => void) | undefined;
    const boardA = { ...createTestBoard(), id: 'b-a' };
    const boardB = { ...createTestBoard(), id: 'b-b' };
    const pageB: BookingPage = {
      id: 'p-b',
      boardId: 'b-b',
      hostId: 'u1',
      token: 'tok-b',
      createdAt: 1,
      updatedAt: 1,
      title: 'Board B hours',
      description: '',
      timeZone: 'UTC',
      windows: [{ weekday: 1, start: '09:00', end: '10:00' }],
      slotMinutes: 30,
      daysAhead: 14,
      enabled: true,
    };
    const list = vi.fn(() => Promise.resolve([pageB]));
    const create = vi.fn(
      () =>
        new Promise<BookingPage>((resolve) => {
          resolveCreate = resolve;
        }),
    );
    const bookings: Bookings = {
      list,
      create,
      update: vi.fn(),
      rotate: vi.fn(),
      remove: vi.fn(),
      slots: vi.fn(() => Promise.resolve([])),
      cancel: vi.fn(),
    };
    const workspace = {
      info: { id: 'ws1' },
      locale: 'en-US',
      regional: { timeZone: 'UTC', hourCycle: 'h23' },
      backend: { bookings: () => Promise.resolve(bookings) },
    } as unknown as Workspace;

    const { rerender } = render(BookingPagesSection, {
      workspace,
      board: boardA,
      bookUrl: (token: string) => `/book/${token}`,
    });
    const newButton = await screen.findByTestId('booking-pages-new');
    await fireEvent.click(newButton);
    await fireEvent.click(newButton);
    expect(create).toHaveBeenCalledTimes(1);
    expect(newButton).toBeDisabled();

    resolveCreate?.({ ...pageB, id: 'p-a', boardId: 'b-a', title: 'Board A hours' });
    await waitFor(() => {
      expect(newButton).not.toBeDisabled();
    });

    await rerender({ workspace, board: boardB, bookUrl: (token: string) => `/book/${token}` });
    await waitFor(() => {
      expect(screen.getByText('Board B hours')).toBeInTheDocument();
    });
    expect(list).toHaveBeenCalledTimes(2);
  });

  it('tracks concurrent slot cancellations independently so finishing one keeps the other disabled', async () => {
    const slotA: BookedSlot = {
      id: 's1',
      pageId: 'p1',
      cardId: 'c1',
      slotStart: FIRST,
      slotEnd: FIRST + HOUR / 2,
      guestName: 'Ada',
      guestEmail: 'ada@example.com',
      note: '',
      status: 'booked',
      createdAt: 1,
    };
    const slotB: BookedSlot = {
      ...slotA,
      id: 's2',
      slotStart: FIRST + HOUR,
      slotEnd: FIRST + HOUR + HOUR / 2,
      guestName: 'Grace',
      guestEmail: 'grace@example.com',
    };
    const resolvers = new Map<string, (slot: BookedSlot) => void>();
    const calls = () =>
      Promise.resolve({
        slots: () => Promise.resolve([slotA, slotB]),
        cancel: (_ws: string, _pageId: string, slotId: string) =>
          new Promise<BookedSlot>((resolve) => {
            resolvers.set(slotId, resolve);
          }),
      } as unknown as Bookings);

    render(BookedSlots, {
      props: {
        calls,
        workspaceId: 'ws1',
        pageId: 'p1',
        context: { locale: 'en-US', timeZone: 'UTC', hourCycle: 'h23' },
      },
    });
    const buttons = await screen.findAllByTestId('booked-slot-cancel');
    expect(buttons).toHaveLength(2);
    const [firstBtn, secondBtn] = buttons;
    if (!firstBtn || !secondBtn) throw new Error('missing cancel buttons');
    await fireEvent.click(firstBtn);
    await fireEvent.click(secondBtn);
    expect(firstBtn).toBeDisabled();
    expect(secondBtn).toBeDisabled();

    resolvers.get('s1')?.({ ...slotA, status: 'cancelled' });
    await waitFor(() => {
      expect(screen.getAllByTestId('booked-slot-cancel')).toHaveLength(1);
    });
    expect(screen.getByTestId('booked-slot-cancel')).toBeDisabled();

    resolvers.get('s2')?.({ ...slotB, status: 'cancelled' });
    await waitFor(() => {
      expect(screen.queryAllByTestId('booked-slot-cancel')).toHaveLength(0);
    });
  });

  it('removes windows by stable key, allows non-5-minute slotMinutes, and strips internal keys on save', async () => {
    const onSave = vi.fn(() => Promise.resolve());
    render(BookingPageEditor, {
      settings: {
        title: 'Hours',
        description: '',
        timeZone: 'UTC',
        windows: [
          { weekday: 1, start: '09:00', end: '10:00' },
          { weekday: 3, start: '14:00', end: '16:00' },
        ],
        slotMinutes: 12,
        daysAhead: 14,
        enabled: true,
      },
      locale: 'en-US',
      onSave,
      onCancel: vi.fn(),
    });
    expect(screen.getByTestId('booking-editor-minutes')).toHaveAttribute('step', '1');
    const removeButtons = screen.getAllByRole('button', { name: 'Remove these hours' });
    const firstRemove = removeButtons[0];
    if (!firstRemove) throw new Error('missing remove button');
    await fireEvent.click(firstRemove);
    await fireEvent.submit(screen.getByTestId('booking-editor'));
    await waitFor(() => {
      expect(onSave).toHaveBeenCalledOnce();
    });
    expect(onSave).toHaveBeenCalledWith({
      title: 'Hours',
      description: '',
      timeZone: 'UTC',
      windows: [{ weekday: 3, start: '14:00', end: '16:00' }],
      slotMinutes: 12,
      daysAhead: 14,
      enabled: true,
    });
  });
});
