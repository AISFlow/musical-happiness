/** What no page of the tests against the real server may do, whatever its test is about. */
import type { Frame, Page } from '@playwright/test';

/** What a browser writes on the console when a content security policy refuses something. */
const REFUSED = 'Content Security Policy';

/**
 * Fails the test on anything the page throws, and on anything a content security
 * policy refuses in the page, in a frame of it or in a worker: the browser says so on
 * the console wherever it happened. Call before the page loads.
 */
export function watchErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.stack ?? error.message));
  page.on('console', (message) => {
    if (message.type() === 'error' && message.text().includes(REFUSED)) errors.push(message.text());
  });
  return errors;
}

interface Watched {
  fvociRefused?: string[];
}

/**
 * Keeps every `securitypolicyviolation` of the page and of each frame in it, the
 * sandboxed ones too. Call before the page loads; `refusals` reads what was kept.
 */
export async function watchRefusals(page: Page): Promise<void> {
  await page.addInitScript(() => {
    const kept: string[] = [];
    (globalThis as Watched).fvociRefused = kept;
    document.addEventListener('securitypolicyviolation', (event) => {
      kept.push(`${event.effectiveDirective} refused ${event.blockedURI}`);
    });
  });
}

const keptIn = (frame: Frame): Promise<string[]> =>
  frame.evaluate(() => (globalThis as Watched).fvociRefused ?? []);

/** What `watchRefusals` kept, by the address of the frame it happened in. */
export async function refusals(page: Page): Promise<string[]> {
  const found = await Promise.all(
    page.frames().map(async (frame) => {
      const where = new URL(frame.url()).pathname;
      return (await keptIn(frame)).map((refused) => `${where}: ${refused}`);
    }),
  );
  return found.flat();
}
