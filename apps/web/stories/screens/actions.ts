/**
 * What a story presses and writes to bring a screen to the state it shows, as its reader
 * would, and what it keeps the browser from doing meanwhile.
 */
import { waitForSelector } from './wait.ts';

export async function clickTrigger(root: ParentNode, selector: string): Promise<void> {
  const trigger = await waitForSelector(root, selector);
  trigger.click();
}

/** Writes `value` in a field, as typing it at once does. */
export async function typeInto(root: ParentNode, selector: string, value: string): Promise<void> {
  const field = await waitForSelector<HTMLInputElement | HTMLTextAreaElement>(root, selector);
  field.value = value;
  field.dispatchEvent(new Event('input', { bubbles: true }));
}

/** Presses a line of the menu at the end of a board's view header. */
export async function openViewMoreAction(root: HTMLElement, actionId: string): Promise<void> {
  await waitForSelector(root, '[data-testid="board-page"]');
  const more = await waitForSelector(root, '[data-testid="view-header"] [data-tool="more"]');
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
  await clickTrigger(document, `[data-action="${actionId}"]`);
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
