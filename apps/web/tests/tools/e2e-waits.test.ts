/** The ceilings on the raw waits of the browser tests (`tools/lint/e2e-waits.ts`). */
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import { addWaits, checkWaits, overCeiling, type Waits } from '../../tools/lint/e2e-waits.ts';

function waitsOf(text: string): Waits {
  const waits: Waits = { waitForTimeout: [], networkidle: [] };
  addWaits(waits, 'e2e/a.spec.ts', text);
  return waits;
}

describe('a raw wait', () => {
  it.each([
    ['a while', 'await page.waitForTimeout(300);'],
    ['over two lines', 'await page\n  .waitForTimeout(300);'],
    ['of a page that may be missing', 'await other?.waitForTimeout(300);'],
    ['by its name in brackets', "await page['waitForTimeout'](300);"],
    ['kept for later', 'const wait = page.waitForTimeout.bind(page);'],
    ['in a template', 'const said = `${await page.waitForTimeout(300)}`;'],
  ])('is counted: %s', (_, text) => {
    expect(waitsOf(text)).toMatchObject({ waitForTimeout: [expect.any(String)], networkidle: [] });
  });

  it.each([
    ['the state of a page', "await page.waitForLoadState('networkidle');"],
    ['in a template without a hole', 'await page.waitForLoadState(`networkidle`);'],
    ['the end of a visit', "await page.goto('/', { waitUntil: 'networkidle' });"],
  ])('is counted when the network is waited for: %s', (_, text) => {
    expect(waitsOf(text)).toEqual({ waitForTimeout: [], networkidle: ['e2e/a.spec.ts:1'] });
  });

  it.each([
    ['a comment', '// page.waitForTimeout(300)\n/* waitForLoadState("networkidle") */'],
    ['a string', "test('no page.waitForTimeout(300), no networkidle', run);"],
    ['a regular expression', '/page.waitForTimeout(300)/.test(text);'],
    ['another state', "await page.waitForLoadState('domcontentloaded');"],
    ['a wait for something', "await page.waitForFunction(() => 'networkidle?');"],
  ])('is not %s', (_, text) => {
    expect(waitsOf(text)).toEqual({ waitForTimeout: [], networkidle: [] });
  });

  it('is told by its file and line', () => {
    expect(waitsOf('\n\npage.waitForTimeout(1);').waitForTimeout).toEqual(['e2e/a.spec.ts:3']);
  });
});

describe('the ceiling', () => {
  it('lets as many as it says, and tells where all are once there is one more', () => {
    expect(overCeiling('networkidle', ['a:1', 'b:2'], 2)).toEqual([]);
    expect(overCeiling('networkidle', ['a:1', 'b:2'], 1)).toEqual([
      expect.stringMatching(/^2 raw waits by networkidle .* the ceiling is 1: .* at a:1, b:2$/),
    ]);
  });

  it('is kept by the browser tests', () => {
    expect(checkWaits(path.resolve(import.meta.dirname, '../..')).problems).toEqual([]);
  });
});
