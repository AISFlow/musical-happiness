/**
 * Fails when a file (> 500 lines) or function (> 100 lines) under `src` exceeds its limit
 * (zero-exception gate, `lengths.ts`), or one of `tests`, `e2e` or `e2e-live` is past the
 * same limits and longer than it was where the change parted from master
 * (`test-lengths.ts`).
 *
 *   node tools/lint/check-lengths.ts
 */
import path from 'node:path';

import { MAX_FILE_LINES, MAX_FUNCTION_LINES, check, type Length } from './lengths.ts';
import { MAX_TEST_FILE_LINES, MAX_TEST_FUNCTION_LINES, checkTests } from './test-lengths.ts';

const WEB_ROOT = path.resolve(import.meta.dirname, '../..');

if (process.argv.length > 2) {
  console.error('usage: node tools/lint/check-lengths.ts (no arguments)');
  process.exit(2);
}

function counted(measured: readonly Length[]): string {
  const files = measured.filter((length) => length.kind === 'file').length;
  return `${files} files and ${measured.length - files} functions`;
}

try {
  const { measured, problems } = await check(WEB_ROOT);
  const tests = await checkTests(WEB_ROOT);
  const found = [...problems, ...tests.problems];
  if (found.length > 0) {
    for (const problem of found) console.error(problem);
    console.error(
      `lengths: ${found.length} violation(s). Split or shorten files over ${MAX_FILE_LINES} ` +
        `lines and functions over ${MAX_FUNCTION_LINES} lines (zero exceptions allowed; tests ` +
        'that were longer already may only shrink).',
    );
    process.exit(1);
  }
  const limits = `${MAX_FILE_LINES} and ${MAX_FUNCTION_LINES} lines`;
  console.log(`lengths: ${counted(measured)} within ${limits} (0 exceptions)`);
  console.log(
    tests.commit === undefined
      ? `lengths: ${counted(tests.measured)} of tests within ${MAX_TEST_FILE_LINES} and ` +
          `${MAX_TEST_FUNCTION_LINES} lines; no commit of master to measure their growth from`
      : `lengths: ${counted(tests.measured)} of tests, none grown past ${limits} since ` +
          tests.commit.slice(0, 12),
  );
} catch (error) {
  console.error(`lengths: ${error instanceof Error ? error.message : String(error)}`);
  process.exit(1);
}
