/**
 * The device's time zone, as a value that is read again when it can have changed.
 *
 * A traveller's browser changes its zone while a tab stays open, and the page is told
 * nothing: the zone is known only when it is asked. So it is asked again each time the
 * page is shown after it was hidden and each time its window gets the focus, and what
 * read it in an effect, the template or a `$derived` (`Workspace.regional`, and so the
 * day of `DeviceToday`) is run again if it is another than the one it last saw. Read
 * anywhere else, it is the zone as it is.
 */
import { on } from 'svelte/events';
import { createSubscriber } from 'svelte/reactivity';

import { browserTimeZone } from '../regional.ts';

const subscribe = createSubscriber((update) => {
  let seen = browserTimeZone();
  // Only a change is told: the same zone again would run its readers for nothing.
  const look = (): void => {
    const now = browserTimeZone();
    if (now === seen) return;
    seen = now;
    update();
  };
  const offs = [
    on(document, 'visibilitychange', () => {
      if (document.visibilityState === 'visible') look();
    }),
    on(window, 'focus', look),
  ];
  return () => {
    for (const off of offs) off();
  };
});

/** The time zone the browser is set to now, an IANA name; followed where it is read in an effect, the template or a `$derived`. */
export function reactiveBrowserTimeZone(): string {
  subscribe();
  return browserTimeZone();
}
