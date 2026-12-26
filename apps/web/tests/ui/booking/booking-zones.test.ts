/**
 * The clock a booking page is read on: the reader's zone, or the one they pick,
 * with the host's beside it where the two differ; and the invite of the slot
 * booked, saved with one press and telling nothing of the board.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { isKnownZone, zoneChoices, zoneText } from '$lib/features/booking/booking-slots.ts';
import BookingApp from '$lib/features/booking/BookingApp.svelte';
import { DEFAULT_REGIONAL_SETTINGS } from '$lib/logic/regional.ts';
import { setRegionalSettings } from '$lib/regional.ts';
import type { PublicBookingPage, PublicBookings } from '$lib/state/booking-types.ts';

const HOUR = 3_600_000;
/** 10:00 in Seoul on Monday 14 December, 20:00 the day before in New York. */
const FIRST = Date.UTC(2026, 11, 14, 1);

const PAGE: PublicBookingPage = {
  title: 'Office hours; week 1',
  description: 'Bring your draft.',
  timeZone: 'Asia/Seoul',
  slotMinutes: 30,
  slots: [{ start: FIRST, end: FIRST + HOUR / 2 }],
};

function shown(page: PublicBookingPage = PAGE): void {
  const bookings: PublicBookings = {
    read: () => Promise.resolve(page),
    claim: (_token, asked) =>
      Promise.resolve({
        id: 'booking-1',
        slotStart: asked.slotStart,
        slotEnd: asked.slotStart + HOUR / 2,
        timeZone: page.timeZone,
      }),
  };
  render(BookingApp, { bookings: Promise.resolve(bookings), token: 'secret-token' });
}

const pickZone = (value: string) =>
  fireEvent.change(screen.getByTestId('booking-zone'), { target: { value } });

async function book(): Promise<HTMLElement> {
  await fireEvent.click(await screen.findByTestId('booking-slot'));
  await fireEvent.input(screen.getByTestId('booking-name'), { target: { value: 'Ada' } });
  await fireEvent.input(screen.getByTestId('booking-email'), {
    target: { value: 'ada@example.com' },
  });
  await fireEvent.submit(screen.getByTestId('booking-form'));
  return screen.findByTestId('booking-booked');
}

beforeEach(() => {
  setRegionalSettings({
    ...DEFAULT_REGIONAL_SETTINGS,
    timeZone: 'America/New_York',
    hourCycle: 'h23',
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  setRegionalSettings(DEFAULT_REGIONAL_SETTINGS);
});

describe('the zones of a booking page', () => {
  it('are named with how far they are from UTC then, and by name alone where unknown', () => {
    expect(zoneText('Asia/Seoul', FIRST, 'en')).toBe('Asia/Seoul (GMT+9)');
    expect(zoneText('America/New_York', FIRST, 'en')).toBe('America/New_York (GMT-5)');
    expect(zoneText('America/New_York', Date.UTC(2026, 6, 1), 'en')).toBe(
      'America/New_York (GMT-4)',
    );
    expect(zoneText('Mars/Olympus', FIRST, 'en')).toBe('Mars/Olympus');
    expect(isKnownZone('Mars/Olympus')).toBe(false);
    const choices = zoneChoices('Asia/Seoul', 'America/New_York');
    expect(choices).toContain('UTC');
    expect(new Set(choices).size).toBe(choices.length);
  });

  it('start as the reader’s own, told beside the host’s', async () => {
    shown();
    expect(await screen.findByTestId('booking-zone')).toHaveValue('America/New_York');
    expect(screen.getByRole('heading', { name: 'Sunday, December 13' })).toBeInTheDocument();
    expect(screen.getByTestId('booking-slot')).toHaveTextContent('20:00');
    expect(screen.getByTestId('booking-zones')).toHaveTextContent(
      'Times are shown in your time zone, America/New_York. The host’s hours are in Asia/Seoul.',
    );
    await fireEvent.click(screen.getByTestId('booking-slot'));
    expect(screen.getByTestId('booking-slot-host')).toHaveTextContent(
      'Host’s time: Monday, December 14, 10:00–10:30, Asia/Seoul (GMT+9)',
    );
  });

  it('move every day and slot to the one picked, and tell one clock where both are the same', async () => {
    shown();
    await fireEvent.click(await screen.findByTestId('booking-slot'));
    await pickZone('Asia/Seoul');
    expect(screen.getByRole('heading', { name: 'Monday, December 14' })).toBeInTheDocument();
    expect(screen.getByTestId('booking-slot')).toHaveTextContent('10:00');
    // The slot chosen stays chosen, on the other clock.
    const form = screen.getByTestId('booking-form');
    expect(form).toHaveTextContent('Monday, December 14, 10:00–10:30, Asia/Seoul (GMT+9)');
    expect(screen.queryByTestId('booking-slot-host')).toBeNull();
    expect(screen.getByTestId('booking-zones')).not.toHaveTextContent('host');
  });

  it('do not break a page whose host is in a zone this browser does not know', async () => {
    shown({ ...PAGE, timeZone: 'Mars/Olympus' });
    await fireEvent.click(await screen.findByTestId('booking-slot'));
    expect(screen.getByTestId('booking-zones')).toHaveTextContent('Mars/Olympus');
    expect(screen.queryByTestId('booking-slot-host')).toBeNull();
    const options = within(screen.getByTestId('booking-zone')).getAllByRole('option');
    expect(options.map((option) => option.textContent.trim())).not.toContain('Mars/Olympus');
  });
});

describe('a slot booked', () => {
  it('is told on both clocks, and saved as an invite that tells nothing else', async () => {
    const saved: Blob[] = [];
    vi.spyOn(URL, 'createObjectURL').mockImplementation((blob) => {
      saved.push(blob as Blob);
      return 'blob:invite';
    });
    const names: string[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      names.push(this.download);
    });
    shown();
    const booked = await book();
    expect(booked).toHaveTextContent('Sunday, December 13, 20:00–20:30, America/New_York (GMT-5)');
    expect(booked).toHaveTextContent('Monday, December 14, 10:00–10:30, Asia/Seoul (GMT+9)');
    const invite = screen.getByRole('button', { name: 'Download .ics invite' });
    await fireEvent.click(invite);
    await waitFor(() => {
      expect(saved).toHaveLength(1);
    });
    expect(names).toEqual(['Office hours; week 1.ics']);
    const [blob] = saved;
    expect(blob?.type).toBe('text/calendar;charset=utf-8');
    const file = ((await blob?.text()) ?? '').replaceAll('\r\n ', '');
    expect(file).toContain('UID:booking-1@fvoci\r\n');
    expect(file).toContain('DTSTART:20261214T010000Z\r\nDTEND:20261214T013000Z\r\n');
    expect(file).toContain(String.raw`SUMMARY:Office hours\; week 1`);
    expect(file).toContain(String.raw`DESCRIPTION:Bring your draft.\n\nHost’s time: Monday\, `);
    for (const kept of ['secret-token', 'ada@example.com', 'http'])
      expect(file).not.toContain(kept);
  });
});
