/**
 * The waits of the browser tests (`e2e`, `e2e-live`) that watch nothing of the page: a while
 * (`page.waitForTimeout`), and the network gone quiet (`networkidle`). A busy machine is
 * slower than any while that was chosen, and a page that polls is never quiet, so a test
 * waits for what it needs instead: an `expect` that retries, or a helper such as `atRest`
 * and `answered` in `e2e/shell.support.ts`.
 *
 * Those there are stay under two ceilings, which are only ever lowered. They are read from
 * the syntax tree: a comment, or a string that names one, is no wait.
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import ts from 'typescript';

import { measuredFiles } from './lengths.ts';

/** The most calls of `waitForTimeout`: only ever lowered. */
export const MAX_WAIT_FOR_TIMEOUT = 21;
/** The most waits for `networkidle`: only ever lowered. */
export const MAX_NETWORKIDLE = 12;

const FOLDERS = ['e2e', 'e2e-live'];

export type Waits = Record<'waitForTimeout' | 'networkidle', string[]>;

/** Adds the raw waits of one file to `waits`, each as `file:line`. */
export function addWaits(waits: Waits, file: string, text: string): void {
  const source = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true);
  const visit = (node: ts.Node): void => {
    const add = (kind: keyof Waits): void => {
      const { line } = source.getLineAndCharacterOfPosition(node.getStart());
      waits[kind].push(`${file}:${line + 1}`);
    };
    // The word itself, as `waitForLoadState` and the `waitUntil` of a `goto` take it.
    if (ts.isStringLiteralLike(node) && node.text === 'networkidle') add('networkidle');
    // The method taken from a page, called there or later: `.waitForTimeout`, `['waitForTimeout']`.
    const name = ts.isPropertyAccessExpression(node)
      ? node.name
      : ts.isElementAccessExpression(node) && ts.isStringLiteralLike(node.argumentExpression)
        ? node.argumentExpression
        : undefined;
    if (name?.text === 'waitForTimeout') add('waitForTimeout');
    ts.forEachChild(node, visit);
  };
  visit(source);
}

/** What is wrong with `found` waits of a kind where at most `ceiling` may be. */
export function overCeiling(
  kind: keyof Waits,
  found: readonly string[],
  ceiling: number,
): string[] {
  if (found.length <= ceiling) return [];
  return [
    `${found.length} raw waits by ${kind} in the browser tests, the ceiling is ${ceiling}: wait ` +
      `for what the page shows instead (tools/lint/e2e-waits.ts). They are at ${found.join(', ')}`,
  ];
}

/** The raw waits of the browser tests under `root`, what is wrong with them, and a line on both. */
export function checkWaits(root: string): { problems: string[]; summary: string } {
  const waits: Waits = { waitForTimeout: [], networkidle: [] };
  for (const file of measuredFiles(root, FOLDERS)) {
    addWaits(waits, file, readFileSync(path.join(root, file), 'utf8'));
  }
  const kinds = [
    ['waitForTimeout', MAX_WAIT_FOR_TIMEOUT, 'MAX_WAIT_FOR_TIMEOUT'],
    ['networkidle', MAX_NETWORKIDLE, 'MAX_NETWORKIDLE'],
  ] as const;
  const counted = kinds.map(([kind, ceiling, name]) => {
    const { length } = waits[kind];
    return `${length} by ${kind}${length < ceiling ? ` (lower ${name} from ${ceiling})` : ''}`;
  });
  return {
    problems: kinds.flatMap(([kind, ceiling]) => overCeiling(kind, waits[kind], ceiling)),
    summary: `raw waits of the browser tests: ${counted.join(', ')}, none past its ceiling`,
  };
}
