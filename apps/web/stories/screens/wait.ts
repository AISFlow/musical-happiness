/**
 * Shared deterministic wait helpers for assembled FVOCI full-screen stories. Those that a
 * story opens its screen with take the `signal` of its shell: a story left before its screen
 * was there finds nothing any more, and does not reach into the dialogs of the one after it.
 */
import { waitFor } from 'storybook/test';

export const SCREEN_TIMEOUT = 15_000;

async function found<T extends Element>(
  root: ParentNode,
  selector: string,
  signal: AbortSignal | undefined,
): Promise<T> {
  const element = await waitFor(
    () => {
      // Nothing more to wait for: said below, as what throws here is tried again.
      if (signal?.aborted) return null;
      const there = root.querySelector<T>(selector);
      if (!there) throw new Error(`Element not ready: ${selector}`);
      return there;
    },
    { timeout: SCREEN_TIMEOUT },
  );
  if (!element || signal?.aborted) throw new DOMException('The story was left', 'AbortError');
  return element;
}

export async function waitForScreenReady(canvasElement: HTMLElement): Promise<HTMLElement> {
  return found(canvasElement, '[data-screen-ready="true"]', undefined);
}

export async function waitForTestId(
  root: ParentNode,
  testId: string,
  signal?: AbortSignal,
): Promise<HTMLElement> {
  return found(root, `[data-testid="${testId}"]`, signal);
}

export async function waitForSelector<T extends Element = HTMLElement>(
  root: ParentNode,
  selector: string,
  signal?: AbortSignal,
): Promise<T> {
  return found(root, selector, signal);
}
