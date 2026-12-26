/**
 * Which theme a page is painted in, by the page colour its style sheet declares
 * (`--background` of `:root` and `.dark` in `src/styles/app.css`).
 */
import { readFileSync } from 'node:fs';

import { expect, type Page } from '@playwright/test';

const css = readFileSync(new URL('../src/styles/app.css', import.meta.url), 'utf8');

function declaredBackground(selector: ':root' | '.dark'): string {
  const block = new RegExp(`\\n${selector.replace('.', '\\.')} \\{([^}]*)\\}`).exec(css)?.[1] ?? '';
  const value = /--background:\s*(oklch\([^)]*\))/.exec(block)?.[1];
  if (!value) throw new Error(`app.css has no --background for ${selector}`);
  return value;
}

/** Each is written as the browser serializes it: the build minifies `0.2447` to `24.47%`. */
export async function expectPaintedIn(page: Page, theme: 'light' | 'dark'): Promise<void> {
  const painted = await page.evaluate(
    (declared) => {
      const probe = document.createElement('div');
      document.body.append(probe);
      const computed = (value: string): string => {
        probe.style.backgroundColor = value;
        return getComputedStyle(probe).backgroundColor;
      };
      const colours = {
        body: getComputedStyle(document.body).backgroundColor,
        token: computed('var(--background)'),
        light: computed(declared.light),
        dark: computed(declared.dark),
      };
      probe.remove();
      return colours;
    },
    { light: declaredBackground(':root'), dark: declaredBackground('.dark') },
  );
  expect(painted.light).toMatch(/^oklch\(/);
  expect(painted.dark).toMatch(/^oklch\(/);
  expect(painted.dark).not.toBe(painted.light);
  expect(painted.token, `--background is the ${theme} one`).toBe(painted[theme]);
  expect(painted.body, `the page is painted in the ${theme} one`).toBe(painted[theme]);
}
