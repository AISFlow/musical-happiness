/** Turning the slides with a finger, for `{@attach}`: one drawn across, and not up or down. */

/** How far a finger goes across before it turns a slide, in pixels. */
const FAR = 48;

/** Something between the finger and `edge` scrolls across itself: a wide table, long code. */
function scrollsAcross(target: EventTarget | null, edge: Element): boolean {
  let at = target instanceof Element ? target : null;
  for (; at && at !== edge; at = at.parentElement) {
    if (at.scrollWidth > at.clientWidth && /auto|scroll/.test(getComputedStyle(at).overflowX)) {
      return true;
    }
  }
  return false;
}

export function swiped(turn: (by: 1 | -1) => void): (element: HTMLElement) => () => void {
  return (element) => {
    /** Its numbers, not the touch: Safari has used one object for all of a finger's events. */
    let start: { x: number; y: number } | undefined;
    const began = (event: TouchEvent): void => {
      const [touch, another] = event.touches;
      // Two fingers look closer, and one moves what is looked at closer.
      const closer = another !== undefined || (window.visualViewport?.scale ?? 1) > 1.01;
      const turns = touch && !closer && !scrollsAcross(event.target, element);
      start = turns ? { x: touch.clientX, y: touch.clientY } : undefined;
    };
    const ended = (event: TouchEvent): void => {
      const [touch] = event.changedTouches;
      if (!start || !touch) return;
      const [across, down] = [touch.clientX - start.x, touch.clientY - start.y];
      start = undefined;
      if (Math.abs(across) >= FAR && Math.abs(across) > 2 * Math.abs(down)) {
        turn(across < 0 ? 1 : -1);
      }
    };
    const until = new AbortController();
    const heard = { passive: true, signal: until.signal };
    element.addEventListener('touchstart', began, heard);
    element.addEventListener('touchend', ended, heard);
    element.addEventListener('touchcancel', () => (start = undefined), heard);
    return () => {
      until.abort();
    };
  };
}
