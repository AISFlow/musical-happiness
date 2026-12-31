/**
 * A finger set down on an element that is painted and not made (canvas-window.svelte.ts). A
 * mouse is over an element before it is pressed, and has it made by then. A finger comes from
 * nowhere, and all it does until it is lifted is told to what was there first: the empty plane,
 * which would move. So the element is made as the finger comes down and is told of it instead,
 * and is dragged, pressed or passed over like any other. A second finger ends that: the two of
 * them zoom the plane.
 */
import { flushSync } from 'svelte';
import { on } from 'svelte/events';

import { idOf } from './focus-sight.svelte.ts';

/** Tells `made` of what happens to the touches `changed`, and heeds what it says to the browser's own answer. */
function tell(made: Element, type: string, event: TouchEvent, changed: TouchList): void {
  const { ctrlKey, shiftKey, altKey, metaKey } = event;
  // The very lists of the browser: WebKit takes no array for them, and the others take either.
  const [touches, changedTouches] = [event.touches, changed] as unknown as [Touch[], Touch[]];
  const keys = { ctrlKey, shiftKey, altKey, metaKey };
  const init = { bubbles: true, cancelable: true, touches, changedTouches, ...keys };
  if (!made.dispatchEvent(new TouchEvent(type, init))) event.preventDefault();
}

/** What lies topmost at a place of the window, where that is within an element of the canvas. */
function madeAt({ clientX, clientY }: { clientX: number; clientY: number }): Element | undefined {
  const made = document.elementFromPoint(clientX, clientY);
  return made && idOf(made) !== undefined ? made : undefined;
}

export class FirstTouch {
  /** What was made under the finger, until it is lifted. */
  #made: Element | undefined;

  /** A pointer comes down on the canvas; what is under it was asked for (`CanvasWindow.press`). */
  down(event: PointerEvent): void {
    this.#made = undefined;
    if (event.pointerType !== 'touch' || idOf(event.target) !== undefined) return;
    flushSync();
    const made = madeAt(event);
    if (!made) return;
    event.stopPropagation();
    made.dispatchEvent(new PointerEvent(event.type, event));
    this.#made = made;
    try {
      made.setPointerCapture(event.pointerId);
    } catch (error) {
      // The browser refuses a pointer already gone; its pointerup or pointercancel follows.
      if (!(error instanceof DOMException)) throw error;
    }
  }

  /** An attachment of the canvas: what the finger does then goes to the element. */
  readonly follow = (canvas: HTMLElement): (() => void) => {
    const stops = (['touchstart', 'touchmove', 'touchend', 'touchcancel'] as const).map((type) =>
      on(canvas, type, this.#touched, { capture: true }),
    );
    return () => {
      for (const stop of stops) stop();
    };
  };

  readonly #touched = (event: TouchEvent): void => {
    const [touch, second] = event.touches;
    const isFirst = event.type === 'touchstart' && !second && idOf(event.target) === undefined;
    // Not found at the press, or drawn anew since: it is looked for again, or the plane moves.
    if (isFirst && touch && !this.#made?.isConnected) this.#made = madeAt(touch);
    const made = this.#made;
    // What the element is told passes here as well.
    if (!made || (event.target instanceof Node && made.contains(event.target))) return;
    if (second) {
      this.#made = undefined;
      tell(made, 'touchcancel', event, event.touches);
      return;
    }
    if (event.type === 'touchend' || event.type === 'touchcancel') this.#made = undefined;
    // Kept from the plane only once the element has it.
    tell(made, event.type, event, event.changedTouches);
    event.stopPropagation();
  };
}
