/**
 * The day a study schedule calls today. The server says it with every schedule, in the time
 * zone of the reader's setting (`auto`: UTC), and is not asked again by itself: past a
 * midnight, or in a tab left open since yesterday, what is shown is of the day before.
 */
import { untrack } from 'svelte';

import { DeviceToday } from './device-today.svelte.ts';
import type { Workspace } from './workspace.svelte.ts';

/** The time zone the server reckons a schedule's today in. */
export const scheduleTimeZone = ({ settings }: Pick<Workspace, 'settings'>): string =>
  settings.timeZone === 'auto' ? 'UTC' : settings.timeZone;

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
