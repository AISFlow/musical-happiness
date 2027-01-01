/**
 * An arrow from a handle of an element: one dragged leads to where it is let go, one of two
 * clicks to the second handle.
 */
import type { Connection, OnConnect, OnConnectEnd } from '@xyflow/svelte';

import type { Whiteboard } from './whiteboard.svelte.ts';

/** A place in the window. */
type Place = Pick<MouseEvent, 'clientX' | 'clientY'>;

/** What a pointer does last. */
const ENDS = ['pointerup', 'pointercancel'] as const;

export class ArrowDrag {
  readonly #whiteboard: Whiteboard;
  readonly #root: () => Element | undefined;
  /** The element shown at a place, made or painted; `hit` is what lies topmost there. */
  readonly #shownAt: (place: Place, hit: Element) => string | undefined;
  /** The pointer pressed on a handle last, until it is lifted. */
  #by: number | undefined;
  /** What Svelte Flow joined, until it says in its next call whether by a drag or by clicks. */
  #joined: Connection | undefined;

  constructor(
    whiteboard: Whiteboard,
    root: () => Element | undefined,
    shownAt: (place: Place, hit: Element) => string | undefined,
  ) {
    this.#whiteboard = whiteboard;
    this.#root = root;
    this.#shownAt = shownAt;
  }

  pressed({ pointerId, target }: PointerEvent): void {
    this.#forget();
    if (!(target instanceof Element && target.closest('.svelte-flow__handle'))) return;
    this.#by = pointerId;
    // Heard here, the canvas may be gone by then and tell nothing; and heard first: with Shift
    // the press began a rectangle too, which ends a cancelled one with a `pointerup` of its own.
    for (const end of ENDS) window.addEventListener(end, this.#over, { capture: true });
  }

  /** A press that began no arrow is told of nowhere else: once over, none of it can be cancelled. */
  readonly #over = (event: PointerEvent): void => {
    if (event.type === 'pointercancel') this.cancel(event);
    else if (event.pointerId === this.#by) this.#forget();
  };

  #forget(): void {
    this.#by = undefined;
    for (const end of ENDS) window.removeEventListener(end, this.#over, { capture: true });
  }

  readonly #clicked = (): void => {
    const joined = this.#joined;
    this.#joined = undefined;
    if (joined) void this.#whiteboard.connect(joined.source, joined.target);
  };

  /**
   * It leads to the handle Svelte Flow brought it to, one within 32 pixels, or else to the
   * element it is let go over: never under a button or beside this canvas, where nobody sees
   * what lies there.
   */
  readonly #ended: OnConnectEnd = (event, { isValid, fromNode, toNode }) => {
    this.#forget();
    this.#joined = undefined;
    const { clientX, clientY } =
      'changedTouches' in event ? (event.changedTouches[0] ?? {}) : event;
    if (!fromNode || clientX === undefined || clientY === undefined) return;
    const hit = document.elementFromPoint(clientX, clientY);
    // Svelte Flow goes on listening when the canvas is gone: another may lie there by then.
    if (!hit || !this.#root()?.querySelector('.svelte-flow__pane')?.contains(hit)) return;
    const to = (isValid && toNode?.id) || this.#shownAt({ clientX, clientY }, hit);
    if (to && this.#whiteboard.boxes.has(to)) void this.#whiteboard.connect(fromNode.id, to);
  };

  /** What Svelte Flow tells of arrows. */
  readonly heard = {
    onconnect: ((connection) => (this.#joined = connection)) satisfies OnConnect,
    onconnectend: this.#ended,
    onclickconnectend: this.#clicked,
  };

  /**
   * The system took the pointer over. Svelte Flow 2.1 hears nothing of that, and goes on with
   * the arrow under the next pointer that moves, one not yet moved too. It is told of the
   * release it waits for, which is at no place: `ended` then draws nothing.
   */
  cancel({ pointerId }: PointerEvent): void {
    if (pointerId !== this.#by) return;
    this.#forget();
    // No `TouchEvent`: Safari and Firefox on a desktop have none.
    document.dispatchEvent(new Event('touchend'));
  }
}
