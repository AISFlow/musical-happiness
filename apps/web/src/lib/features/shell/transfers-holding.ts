/**
 * The finished transfers stay while a mouse is over their stack or the focus in it
 * (Transfers.svelte; asked when one would go: a focused button that goes takes no event
 * with it), and their whole moment once it leaves. A finger's touch rests nowhere.
 */
import type { Attachment } from 'svelte/attachments';
import { on } from 'svelte/events';

import type { Transfers } from '$lib/state/transfers.svelte.ts';

export const holding =
  (transfers: Pick<Transfers, 'holdWhile' | 'restart'>): Attachment<HTMLElement> =>
  (element) => {
    let over = false;
    const stopHolding = transfers.holdWhile(
      () => over || element.contains(element.ownerDocument.activeElement),
    );
    const stops = [
      // A press here is no press outside an open dialog: Bits UI lets a stopped one be.
      on(element, 'pointerdown', (event) => {
        event.stopPropagation();
      }),
      on(element, 'pointerenter', (event) => {
        over = event.pointerType === 'mouse';
      }),
      on(element, 'pointerleave', () => {
        over = false;
        transfers.restart();
      }),
      on(element, 'focusout', (event) => {
        if (!element.contains(event.relatedTarget as Node | null)) transfers.restart();
      }),
    ];
    return () => {
      for (const stop of stops) stop();
      stopHolding();
    };
  };
