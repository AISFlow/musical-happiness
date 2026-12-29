/**
 * Where the pictures taken with `FVOCI_SCREENS=1` go: `target/screens/<area>/`
 * at the top of the repository, a folder that is not committed.
 */
import path from 'node:path';

import { test, type Page } from '@playwright/test';

export const SCREENS_ROOT = path.resolve(import.meta.dirname, '../../../target/screens');

/** The folder for the pictures of one area, such as `card` or `kanban`. */
export function screensDir(area: string): string {
  return path.join(SCREENS_ROOT, area);
}

/** The stage each project is, as the pictures are named by it. */
const STAGES: Record<string, string> = { desktop: 'expanded', middle: 'medium', mobile: 'compact' };

/**
 * Shows the page in a colour scheme, and gives what takes a picture of it as it stands, into
 * `<area>/<name>-<stage>-<scheme>.png`: the letters there, and what fades or slides at its end.
 */
export async function camera(
  page: Page,
  area: string,
  scheme: 'light' | 'dark',
): Promise<(name: string) => Promise<void>> {
  const project = test.info().project.name;
  const end = `${STAGES[project] ?? project}-${scheme}.png`;
  await page.emulateMedia({ colorScheme: scheme, reducedMotion: 'reduce' });
  return async (name) => {
    await page.evaluate(() => document.fonts.ready.then(() => undefined));
    // One pixel of the picture per pixel of the layout: the files stay small.
    const file = path.join(screensDir(area), `${name}-${end}`);
    await page.screenshot({ path: file, animations: 'disabled', scale: 'css' });
  };
}
