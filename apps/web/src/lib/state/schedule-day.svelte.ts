/**
 * The day a study schedule calls today. The server says it with every schedule, in the time
 * zone of the reader's setting (`auto`: the device's), and is not asked again by itself: past
 * a midnight, or in a tab left open since yesterday, what is shown is of the day before.
 */
import { untrack } from 'svelte';

import { deviceTimeZone } from '../regional.ts';

import { reactiveBrowserTimeZone } from './device-time-zone.svelte.ts';
import { DeviceToday } from './device-today.svelte.ts';
import type { Workspace } from './workspace.svelte.ts';

/**
 * The time zone the server reckons in for an account whose setting is `setting`: for `auto`
 * the device's, as each request names it (`X-Fvoci-Time-Zone`), and UTC where the device has
 * none to name.
 */
export const effectiveTimeZone = (setting: string): string =>
  setting === 'auto' ? (deviceTimeZone() ?? 'UTC') : setting;

/**
 * The time zone the server reckons a schedule's today in (`effectiveTimeZone`). Where it is the
 * device's, it is followed as the device travels, for what reads it in an effect or a `$derived`.
 */
export const scheduleTimeZone = (reader: { settings: { timeZone: string } }): string => {
  const { timeZone } = reader.settings;
  if (timeZone === 'auto') reactiveBrowserTimeZone();
  return effectiveTimeZone(timeZone);
};

/**
 * Calls `readAgain` when that day moves on, or becomes another with the time zone, and when
 * the page is shown again after it was hidden (`DeviceToday`); not as it is set up. Called as
 * a component is made, for as long as it is there.
 */
export function onScheduleDay(workspace: () => Workspace, readAgain: () => void): void {
  const day = new DeviceToday(() => scheduleTimeZone(workspace()));
  let read: string | undefined;
  $effect(() => {
    const today = day.date;
    untrack(() => {
      if (read !== undefined) readAgain();
      read = today;
    });
  });
}
