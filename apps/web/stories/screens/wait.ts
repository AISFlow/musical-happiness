/**
 * Shared deterministic wait helpers for assembled FVOCI full-screen stories. Those that a
 * story opens its screen with take the `signal` of its shell: a story left before its screen
 * was there finds nothing any more, and does not reach into the dialogs of the one after it.
 */
import { expect, waitFor } from 'storybook/test';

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

/** What a story's `play` is given that is read here. */
export interface Played {
  readonly canvasElement: HTMLElement;
}
type Play = (played: Played) => Promise<void>;

/** The selector of `target`: the test id of an element, or a selector where it has a mark of one. */
const selectorOf = (target: string): string =>
  /[.#[\s]/.test(target) ? target : `[data-testid="${target}"]`;

function finds(
  rootOf: (canvasElement: HTMLElement) => ParentNode,
  there: readonly string[],
  gone: readonly string[],
): Play {
  return async ({ canvasElement }) => {
    await waitForScreenReady(canvasElement);
    const root = rootOf(canvasElement);
    for (const target of there) await found(root, selectorOf(target), undefined);
    for (const target of gone) await expect(root.querySelector(selectorOf(target))).toBeNull();
  };
}

/** A `play` that finds the screen with each of `there` on it, by test id or selector, and none of `gone`. */
export const shows = (there: readonly string[], gone: readonly string[] = []): Play =>
  finds((canvasElement) => canvasElement, there, gone);

/** The same of what lies over the screen as well: its dialogs, which are drawn beside it. */
export const showsOver = (there: readonly string[], gone: readonly string[] = []): Play =>
  finds((canvasElement) => canvasElement.ownerDocument, there, gone);
