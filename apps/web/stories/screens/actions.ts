/**
 * What a story presses and writes to bring a screen to the state it shows, as its reader
 * would, and what it keeps the browser from doing meanwhile. Each stops at the `signal` of
 * the shell, before it presses or writes anything (`wait.ts`).
 */
import { getLocale } from '$lib/i18n/paraglide/runtime.js';

import type { StoryLocaleCode } from './ids.ts';
import { waitForSelector } from './wait.ts';

/** The language the story is shown in, which its seeds were written in. */
export const storyLocale = (): StoryLocaleCode => (getLocale() === 'ko' ? 'ko' : 'en');

export async function clickTrigger(
  root: ParentNode,
  selector: string,
  signal?: AbortSignal,
): Promise<void> {
  const trigger = await waitForSelector(root, selector, signal);
  trigger.click();
}

/** Writes `value` in a field, as typing it at once does. */
export async function typeInto(
  root: ParentNode,
  selector: string,
  value: string,
  signal?: AbortSignal,
): Promise<void> {
  const field = await waitForSelector<HTMLInputElement | HTMLTextAreaElement>(
    root,
    selector,
    signal,
  );
  field.value = value;
  field.dispatchEvent(new Event('input', { bubbles: true }));
}

/** Whether a reader could scroll what is in `box`; one that only clips is moved by script alone. */
const scrolls = (box: HTMLElement): boolean =>
  box.scrollHeight > box.clientHeight && /auto|scroll/.test(getComputedStyle(box).overflowY);

/**
 * Scrolls to `part` as its reader would, where it is not all in sight: in the pane it is in, to the
 * middle or, of one higher than the pane, to its start. `scrollIntoView` moves the frame of the app
 * as well, which only clips, and takes its bar off the screen.
 */
export function reveal(part: HTMLElement): void {
  let pane = part.parentElement;
  while (pane && !scrolls(pane)) pane = pane.parentElement;
  const box = pane ?? document.documentElement;
  const start = part.getBoundingClientRect().top - (pane?.getBoundingClientRect().top ?? 0);
  const room = box.clientHeight - part.offsetHeight;
  if (start < 0 || start > room) box.scrollTop += start - Math.max(0, room / 2);
}

/** Takes the choice `value` of a native select, as its reader does. */
export async function choose(
  root: ParentNode,
  selector: string,
  value: string,
  signal?: AbortSignal,
): Promise<void> {
  const select = await waitForSelector<HTMLSelectElement>(root, selector, signal);
  select.value = value;
  select.dispatchEvent(new Event('change', { bubbles: true }));
}

/** Presses a line of the menu at the end of a board's view header. */
export async function openViewMoreAction(
  root: HTMLElement,
  actionId: string,
  signal?: AbortSignal,
): Promise<void> {
  await waitForSelector(root, '[data-testid="board-page"]', signal);
  const more = await waitForSelector(
    root,
    '[data-testid="view-header"] [data-tool="more"]',
    signal,
  );
  if (more.getAttribute('aria-haspopup') === 'dialog') {
    more.click();
  } else {
    more.dispatchEvent(
      new PointerEvent('pointerdown', {
        button: 0,
        ctrlKey: false,
        pointerType: 'mouse',
        bubbles: true,
      }),
    );
  }
  await clickTrigger(document, `[data-action="${actionId}"]`, signal);
}

/**
 * Has the browser refuse the whole screen, for a story's `beforeEach`; what it gives back
 * undoes that. A talk asks for it as it begins, and a story opened by a press in the
 * sidebar would be given it: the slides are shown over the page without it just the same.
 */
export function refuseFullScreen(): () => void {
  const given = Object.getOwnPropertyDescriptor(Element.prototype, 'requestFullscreen');
  // An iPhone's browser has none to refuse.
  if (!given) return () => undefined;
  Object.defineProperty(Element.prototype, 'requestFullscreen', {
    ...given,
    value: () => Promise.reject(new TypeError('a story is never given the whole screen')),
  });
  return () => {
    Object.defineProperty(Element.prototype, 'requestFullscreen', given);
  };
}
