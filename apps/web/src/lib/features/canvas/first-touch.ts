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

/** Tells `made` of what happens to the touches `changed`. */
function tell(made: Element, type: string, event: TouchEvent, changed: Iterable<Touch>): void {
  const { ctrlKey, shiftKey, altKey, metaKey } = event;
  const [touches, changedTouches] = [Array.from(event.touches), Array.from(changed)];
  const keys = { ctrlKey, shiftKey, altKey, metaKey };
  const init = { bubbles: true, cancelable: true, touches, changedTouches, ...keys };
  made.dispatchEvent(new TouchEvent(type, init));
}

export class FirstTouch {
  /** What was made under the finger, until it is lifted. */
  #made: Element | undefined;

  /** A pointer comes down on the canvas; what is under it was asked for (`CanvasWindow.press`). */
  down(event: PointerEvent): void {
    this.#made = undefined;
    if (event.pointerType !== 'touch' || idOf(event.target) !== undefined) return;
    flushSync();
    const made = document.elementFromPoint(event.clientX, event.clientY);
    if (!made || idOf(made) === undefined) return;
    event.stopPropagation();
    made.setPointerCapture(event.pointerId);
    made.dispatchEvent(new PointerEvent(event.type, event));
    this.#made = made;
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
    const made = this.#made;
    // What the element is told passes here as well.
    if (!made || (event.target instanceof Node && made.contains(event.target))) return;
    if (event.touches.length > 1) {
      this.#made = undefined;
      const [first] = event.touches;
      if (first) tell(made, 'touchcancel', event, [first]);
      return;
    }
    if (event.type === 'touchend' || event.type === 'touchcancel') this.#made = undefined;
    event.stopPropagation();
    tell(made, event.type, event, event.changedTouches);
  };
}
