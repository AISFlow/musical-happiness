/**
 * The device's time zone, as a value that is read again when it can have changed.
 *
 * A traveller's browser changes its zone while a tab stays open, and the page is told
 * nothing: the zone is known only when it is asked. So it is asked again each time the
 * page is shown after it was hidden and each time its window gets the focus, and what
 * read it in an effect, the template or a `$derived` (`Workspace.regional`, and so the
 * day of `DeviceToday`) is run again if it is another than the one it last read.
 *
 * Not made with `createSubscriber`, the usual way to follow what is outside Svelte: that
 * makes a render effect each time a `$derived` that reads it is worked out, also where
 * nothing observes it (`Workspace.regional` is read by handlers and plain functions too),
 * and such an effect has no owner to end it, so the subscription would never end and
 * would keep what it saw. This makes no effect: its two listeners are the page's, set
 * once, the first time the zone is read, and all they do is compare two names.
 */
import { on } from 'svelte/events';

import { browserTimeZone } from '../regional.ts';

class DeviceTimeZone {
  /** Raised when a look finds the zone another than the one last read: its readers read again. */
  #changes = $state.raw(0);
  /** The zone the last reader got, and the count it got it under. */
  #read: { zone: string; changes: number } | undefined;
  #listening = false;

  get name(): string {
    this.#listen();
    this.#read = { zone: browserTimeZone(), changes: this.#changes };
    return this.#read.zone;
  }

  #listen(): void {
    if (this.#listening || typeof document === 'undefined') return;
    this.#listening = true;
    const look = (): void => {
      // Only a change is told, and once until its readers have read: the same zone again,
      // or a second look before they did, would run them for nothing.
      const read = this.#read;
      if (read?.changes === this.#changes && read.zone !== browserTimeZone()) {
        this.#changes += 1;
      }
    };
    on(document, 'visibilitychange', () => {
      if (document.visibilityState === 'visible') look();
    });
    on(window, 'focus', look);
  }
}

const device = new DeviceTimeZone();

/** The time zone the browser is set to now, an IANA name; followed where it is read in an effect, the template or a `$derived`. */
export function reactiveBrowserTimeZone(): string {
  return device.name;
}
