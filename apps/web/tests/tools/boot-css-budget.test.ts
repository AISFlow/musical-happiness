/**
 * The build's gate on the stylesheet every page waits for (`static/index-*.css`): it keeps
 * to its size and has one rule for filled-in fields at each place, or `pnpm run build` fails.
 */
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';

import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { BOOT_CSS_MAX_BYTES, bootStylesheet, precompress } from '../../tools/build/output.ts';

import { WEB_ROOT } from './link-pages.ts';

/** The rules as the build writes them: for each theme, and again under forced colours. */
const AUTOFILL =
  '@layer base{:-webkit-autofill{color:red}:is(input,select):autofill{color:red}' +
  '.dark :-webkit-autofill{color:blue}.dark :is(input,select):autofill{color:blue}' +
  '@media (forced-colors:active){:-webkit-autofill{color:auto}.dark :-webkit-autofill{color:auto}}}';
const sheetOf = (bytes: number): string =>
  `${AUTOFILL}/*${'x'.repeat(bytes - AUTOFILL.length - 4)}*/`;

let root = '';
const write = (css: string, name = 'index-0123456789abcdef.css') => {
  writeFileSync(path.join(root, 'dist/static', name), css);
};
const problems = async () => (await bootStylesheet(path.join(root, 'dist/static'))).problems;

beforeEach(() => {
  const cache = path.join(WEB_ROOT, 'node_modules/.cache');
  mkdirSync(cache, { recursive: true });
  root = mkdtempSync(path.join(cache, 'build-boot-css-'));
  mkdirSync(path.join(root, 'dist/static'), { recursive: true });
});
afterEach(() => {
  rmSync(root, { recursive: true, force: true });
});

/** Ends a build that wrote the sheet, as Vite does: what it says, or the error it fails with. */
async function endBuild() {
  const { closeBundle } = precompress();
  if (typeof closeBundle !== 'function') throw new Error('precompress ends no build');
  const said: string[] = [];
  const context = {
    environment: { config: { root, build: { outDir: 'dist' } } },
    info: (message: string) => said.push(message),
    error: (message: string) => {
      throw new Error(message);
    },
  };
  await closeBundle.call(context as never);
  return said;
}

describe('the size of the boot stylesheet', () => {
  it('may be all it is given, and the build says what it is', async () => {
    write(sheetOf(BOOT_CSS_MAX_BYTES));
    write('a'.repeat(BOOT_CSS_MAX_BYTES), 'WikiPage-0123456789abcdef.css');
    expect(await endBuild()).toContain('boot CSS: 186000 of 186000 bytes');
  });

  it('fails the build one byte past that, in bytes and not in letters', async () => {
    write(sheetOf(BOOT_CSS_MAX_BYTES - 1).replace('x', '가'));
    await expect(endBuild()).rejects.toThrow(
      /index-0123456789abcdef\.css\) has 186001 bytes, 1 more than the 186000/,
    );
  });

  it('is that of all its files, and one that is not found is no pass', async () => {
    expect(await problems()).toEqual(['no boot stylesheet static/index-*.css to measure']);
    write(sheetOf(BOOT_CSS_MAX_BYTES));
    write('a{b:c}', 'index-fedcba9876543210.css');
    expect(await problems()).toEqual([expect.stringContaining('6 more than the 186000')]);
  });
});

describe('the rules of the boot stylesheet for filled-in fields', () => {
  it.each([
    [
      'a list built as a rule for each field',
      'input:-webkit-autofill{a:b}select:-webkit-autofill{a:b}',
      '2 × :-webkit-autofill',
    ],
    [
      'one for each state of a field',
      '.dark input:-webkit-autofill{a:b}.dark input:-webkit-autofill:focus{a:b}',
      '2 × .dark :-webkit-autofill',
    ],
    [
      'the same under one at-rule, written twice',
      '@media print{:-webkit-autofill{a:b}}@media print{.a,:-webkit-autofill{a:b}}',
      '2 × @media print :-webkit-autofill',
    ],
  ])('are not %s', async (_, css, said) => {
    write(AUTOFILL);
    expect(await problems()).toEqual([]);
    write(css);
    const [problem, ...others] = await problems();
    expect([
      problem
        ?.split('\n')
        .slice(1)
        .map((line) => line.trim()),
      others,
    ]).toEqual([[said], []]);
    await expect(endBuild()).rejects.toThrow('repeats rules for :-webkit-autofill');
  });
});
