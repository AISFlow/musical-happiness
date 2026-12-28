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
    ['by its name in brackets', "await page['waitForLoadState']('networkidle');"],
    ['the end of a visit', "await page.goto('/', { waitUntil: 'networkidle' });"],
    ['handed on by a helper', "await open(page, { waitUntil: 'networkidle' as const });"],
  ])('is counted when the network is waited for: %s', (_, text) => {
    expect(waitsOf(text)).toEqual({ waitForTimeout: [], networkidle: ['e2e/a.spec.ts:1'] });
  });

  it.each([
    ['a state', "const state = 'networkidle';", 'page.waitForLoadState(state);'],
    ['one of two names', "const a = 'networkidle', b = a;", 'page.waitForLoadState(b);'],
    ['the option', "const waitUntil = 'networkidle';", "page.goto('/', { waitUntil });"],
    ['the options', "const quiet = { waitUntil: 'networkidle' };", "page.goto('/', quiet);"],
    ['spread options', "const quiet = { waitUntil: 'networkidle' };", 'page.reload({ ...quiet });'],
  ])('is counted at each call that shares a constant: %s', (_, constant, call) => {
    const { networkidle } = waitsOf(`${constant}\nasync () => {\n${call}\n${call}\n};`);
    expect(networkidle).toEqual(['e2e/a.spec.ts:3', 'e2e/a.spec.ts:4']);
  });

  it.each([
    ['a comment', '// page.waitForTimeout(300)\n/* waitForLoadState("networkidle") */'],
    ['a string', "test('no page.waitForTimeout(300), no networkidle', run);"],
    ['a regular expression', '/page.waitForTimeout(300)/.test(text);'],
    ['the title of a test', "test('networkidle', async () => {});"],
    ['a constant nothing waits for', "const label = 'networkidle';"],
    ['another state', "await page.waitForLoadState('domcontentloaded');"],
    [
      'another state of the same name nearer by',
      "const s = 'networkidle';\nasync () => { const s = 'load'; await page.waitForLoadState(s); };",
    ],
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
