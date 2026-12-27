/**
 * The room a page's hours keep, as its host sets it: one buffer before, one
 * after and one daily limit for every window, those that differ from window to
 * window left as they are until one is written for all, and none sent where
 * there is none.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { roomOf, withRoom } from '$lib/features/booking/booking-room.ts';
import { settingsOf } from '$lib/features/booking/booking-slots.ts';
import BookingPageEditor from '$lib/features/booking/BookingPageEditor.svelte';
import type { BookingPageSettings, BookingWindow } from '$lib/state/booking-types.ts';

afterEach(() => {
  cleanup();
});

const MONDAY: BookingWindow = { weekday: 1, start: '09:00', end: '10:00' };
const FRIDAY: BookingWindow = { weekday: 5, start: '14:00', end: '16:00' };

/** The windows the editor sends of a page of `windows`, once `act` changed it. */
async function saved(
  windows: BookingWindow[],
  act: () => Promise<unknown>,
): Promise<BookingWindow[]> {
  const onSave = vi.fn<(settings: BookingPageSettings) => Promise<void>>(() => Promise.resolve());
  const settings: BookingPageSettings = {
    title: 'Hours',
    description: '',
    timeZone: 'UTC',
    windows,
    slotMinutes: 30,
    daysAhead: 14,
    enabled: true,
  };
  render(BookingPageEditor, { settings, locale: 'en-US', onSave, onCancel: vi.fn() });
  await act();
  await fireEvent.submit(screen.getByTestId('booking-editor'));
  await waitFor(() => {
    expect(onSave).toHaveBeenCalledOnce();
  });
  return onSave.mock.calls[0]?.[0].windows ?? [];
}

const field = (member: string) => screen.getByTestId<HTMLInputElement>(`booking-editor-${member}`);
const write = (member: string, value: string) =>
  fireEvent.input(field(member), { target: { value } });

describe('the room of a page', () => {
  it('is what every window has, or varies, and is written over all or left alone', () => {
    const buffered = { ...MONDAY, bufferAfterMinutes: 10, maxBookingsPerDay: 3 };
    expect(roomOf([])).toEqual(roomOf([MONDAY, FRIDAY]));
    expect(roomOf([buffered, { ...buffered, weekday: 2 }]).bufferAfterMinutes).toEqual({
      value: 10,
      varies: false,
    });
    const mixed = roomOf([buffered, FRIDAY]);
    expect(mixed.maxBookingsPerDay).toEqual({ value: null, varies: true });
    expect(withRoom(buffered, mixed)).toEqual({ ...buffered, bufferBeforeMinutes: 0 });
    expect(withRoom(FRIDAY, mixed).maxBookingsPerDay).toBeUndefined();
  });

  it('is sent with every window, and not at all where there is none', async () => {
    const windows = await saved([MONDAY, FRIDAY], async () => {
      expect(field('bufferBeforeMinutes')).toHaveValue(0);
      expect(field('maxBookingsPerDay')).toHaveValue(null);
      expect(field('maxBookingsPerDay')).toHaveAttribute('placeholder', 'No limit');
      expect(field('bufferAfterMinutes')).toHaveAttribute('max', '120');
      expect(field('maxBookingsPerDay')).toHaveAttribute('max', '50');
      await write('bufferAfterMinutes', '15');
      await write('maxBookingsPerDay', '4');
    });
    const room = { bufferAfterMinutes: 15, maxBookingsPerDay: 4 };
    expect(windows).toStrictEqual([
      { ...MONDAY, ...room },
      { ...FRIDAY, ...room },
    ]);
  });

  it('is taken away by emptying it, and never sent as a limit of 0', async () => {
    const kept = { bufferBeforeMinutes: 5, maxBookingsPerDay: 2 };
    const windows = await saved([{ ...MONDAY, ...kept }], async () => {
      expect(field('bufferBeforeMinutes')).toHaveValue(5);
      await write('bufferBeforeMinutes', '');
      await write('maxBookingsPerDay', '');
    });
    expect(windows).toStrictEqual([MONDAY]);
  });

  it('that varies stays with each window, goes on to one added, and is written over once typed', async () => {
    const mixed = [
      { ...MONDAY, bufferBeforeMinutes: 5 },
      { ...FRIDAY, bufferBeforeMinutes: 20, maxBookingsPerDay: 2 },
    ];
    const untouched = await saved(mixed, async () => {
      expect(field('bufferBeforeMinutes')).toHaveValue(null);
      expect(field('bufferBeforeMinutes')).toHaveAttribute('placeholder', 'Varies by hours');
      await fireEvent.click(screen.getByTestId('booking-window-add'));
    });
    expect(untouched).toStrictEqual([...mixed, { ...mixed[1], weekday: 6 }]);
    cleanup();
    const written = await saved(mixed, () => write('bufferBeforeMinutes', '10'));
    expect(written.map((window) => window.bufferBeforeMinutes)).toEqual([10, 10]);
    expect(written.map((window) => window.maxBookingsPerDay)).toEqual([undefined, 2]);
  });

  it('is part of the settings a change sends', () => {
    const window = { ...MONDAY, bufferBeforeMinutes: 5, maxBookingsPerDay: 1 };
    const page = {
      title: '',
      description: '',
      timeZone: 'UTC',
      windows: [window],
      slotMinutes: 30,
      daysAhead: 1,
      enabled: true,
    };
    expect(settingsOf(page).windows).toStrictEqual([window]);
  });
});
