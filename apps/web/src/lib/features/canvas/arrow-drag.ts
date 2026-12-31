/**
 * An arrow dragged from a handle of an element, from the press to where it is let go, which is
 * where it leads to. One made by two clicks is not let go: `onconnect` alone tells of it.
 */
import type { OnConnect, OnConnectEnd } from '@xyflow/svelte';

import type { Whiteboard } from './whiteboard.svelte.ts';

/** A place in the window. */
type Place = Pick<MouseEvent, 'clientX' | 'clientY'>;

export class ArrowDrag {
  readonly #whiteboard: Whiteboard;
  /** The element shown at a place, made or painted; `hit` is what lies topmost there. */
  readonly #shownAt: (place: Place, hit: Element) => string | undefined;
  /** The pointer pressed on a handle last. */
  #by: number | undefined;
  #dragged = false;

  constructor(whiteboard: Whiteboard, shownAt: (place: Place, hit: Element) => string | undefined) {
    this.#whiteboard = whiteboard;
    this.#shownAt = shownAt;
  }

  pressed({ pointerId, target }: PointerEvent): void {
    const onHandle = target instanceof Element && target.closest('.svelte-flow__handle');
    this.#by = onHandle ? pointerId : undefined;
  }

  readonly begun = (): void => {
    this.#dragged = true;
  };

  /** Told before `ended` of an arrow dragged: where that is let go draws it. */
  readonly joined: OnConnect = ({ source, target }) => {
    if (!this.#dragged) void this.#whiteboard.connect(source, target);
  };

  /**
   * It leads to the handle Svelte Flow brought it to, one within 32 pixels, or else to the
   * element it is let go over: never under a button or beside the canvas, where nobody sees
   * what lies there.
   */
  readonly ended: OnConnectEnd = (event, { isValid, fromNode, toNode }) => {
    this.#dragged = false;
    const { clientX, clientY } =
      'changedTouches' in event ? (event.changedTouches[0] ?? {}) : event;
    if (!fromNode || clientX === undefined || clientY === undefined) return;
    const hit = document.elementFromPoint(clientX, clientY);
    if (!hit?.closest('.svelte-flow__pane')) return;
    const to = (isValid && toNode?.id) || this.#shownAt({ clientX, clientY }, hit);
    if (to && this.#whiteboard.boxes.has(to)) void this.#whiteboard.connect(fromNode.id, to);
  };

  /**
   * The system took the pointer over. Svelte Flow 2.1 hears nothing of that, and goes on with
   * the arrow under the next pointer that moves, one not yet moved too. It is told of the
   * release it waits for, which is at no place: `ended` then draws nothing.
   */
  cancel({ pointerId }: PointerEvent): void {
    if (pointerId !== this.#by) return;
    this.#by = undefined;
    // No `TouchEvent`: Safari and Firefox on a desktop have none.
    document.dispatchEvent(new Event('touchend'));
  }
}
