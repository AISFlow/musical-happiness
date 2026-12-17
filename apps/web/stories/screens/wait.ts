/**
 * Shared deterministic wait helpers for assembled FVOCI full-screen stories.
 */
import { waitFor } from 'storybook/test';

export const SCREEN_TIMEOUT = 15_000;

export async function waitForScreenReady(canvasElement: HTMLElement): Promise<HTMLElement> {
  return waitFor(
    () => {
      const ready = canvasElement.querySelector<HTMLElement>('[data-screen-ready="true"]');
      if (!ready) throw new Error('ScreenShell not ready yet');
      return ready;
    },
    { timeout: SCREEN_TIMEOUT },
  );
}

export async function waitForTestId(root: ParentNode, testId: string): Promise<HTMLElement> {
  return waitFor(
    () => {
      const element = root.querySelector<HTMLElement>(`[data-testid="${testId}"]`);
      if (!element) throw new Error(`Element not ready: [data-testid="${testId}"]`);
      return element;
    },
    { timeout: SCREEN_TIMEOUT },
  );
}

export async function waitForSelector<T extends Element = HTMLElement>(
  root: ParentNode,
  selector: string,
): Promise<T> {
  return waitFor(
    () => {
      const element = root.querySelector<T>(selector);
      if (!element) throw new Error(`Element not ready: ${selector}`);
      return element;
    },
    { timeout: SCREEN_TIMEOUT },
  );
}
