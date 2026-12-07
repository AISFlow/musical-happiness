/**
 * The page of a booking page's address (`/book/<token>`): its free slots by
 * day, booking one, and a slot booked first by someone else, which says so
 * and reads the slots again with what was typed kept. Its address, and the
 * helpers of its slots and of a host's weekly hours.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { settingsOf, slotsByDay, windowsHold } from '$lib/features/booking/booking-slots.ts';
import BookingApp from '$lib/features/booking/BookingApp.svelte';
import { BackendError } from '$lib/state/backend.ts';
import type { PublicBookingPage, PublicBookings } from '$lib/state/booking-types.ts';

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

  it('come of weekly hours that end after they start', () => {
    expect(windowsHold([{ weekday: 1, start: '09:00', end: '10:00' }])).toBe(true);
    expect(windowsHold([{ weekday: 1, start: '10:00', end: '10:00' }])).toBe(false);
    expect(windowsHold([{ weekday: 8, start: '09:00', end: '10:00' }])).toBe(false);
    expect(windowsHold([{ weekday: 1, start: '9:00', end: '10:00' }])).toBe(false);
  });
});

describe('the page of a booking page', () => {
  it('books the slot chosen, for the name and address given', async () => {
    const claim = vi.fn<PublicBookings['claim']>((_token, asked) =>
      Promise.resolve({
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

  it('says a slot booked first is taken, reads the slots again, and keeps what was typed', async () => {
    const claim = vi.fn<PublicBookings['claim']>(() =>
      Promise.reject(new BackendError(409, { reason: 'slot_taken', title: 'Slot taken' })),
    );
    const { read } = shown(claim, [PAGE, { ...PAGE, slots: SLOTS.slice(1) }]);
    await fill(FIRST);
    await fireEvent.submit(screen.getByTestId('booking-form'));
    await waitFor(() => {
      expect(screen.getByTestId('booking-problem').textContent).toContain('booked that time first');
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
});
