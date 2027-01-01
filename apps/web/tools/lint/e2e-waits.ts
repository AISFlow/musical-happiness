/**
 * The waits of the browser tests (`e2e`, `e2e-live`) that watch nothing of the page: a while
 * (`page.waitForTimeout`), and the network gone quiet (`networkidle`). A busy machine is
 * slower than any while that was chosen, and a page that polls is never quiet, so a test
 * waits for what it needs instead: an `expect` that retries, the answer to one request, what
 * the server holds, or a helper such as `atRest` (`e2e/shell.support.ts`), `untilRead` (the
 * page, idle, asks for nothing more) and `heardOut` (what a page shows has asked for what it
 * shows; both of `e2e/read.support.ts`). A timer of the app's is moved by the test's clock
 * (`page.clock.runFor`), and what is to be shown not to come is waited out by something that
 * comes after it.
 *
 * Two ceilings hold them, which are only ever lowered: no wait for a quiet network at all, and
 * one while, which a reader of a sample document asks for by a variable of the environment
 * (`e2e/hwp-editor-samples.spec.ts`). They are read from the syntax tree: a comment, or a
 * string that names one, is no wait. A state or an option kept in a constant of the file is
 * counted at each call that is handed it.
 *
 * Not seen, and so for a reader of the change: a state that comes from another file, a
 * parameter or a loop, and a `setTimeout` the page is made to wait for, which at times is
 * the point (an answer held back).
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import ts from 'typescript';

import { measuredFiles } from './lengths.ts';

/** The most calls of `waitForTimeout`: only ever lowered. */
export const MAX_WAIT_FOR_TIMEOUT = 1;
/** The most waits for `networkidle`: only ever lowered. */
export const MAX_NETWORKIDLE = 0;

const FOLDERS = ['e2e', 'e2e-live'];

export type Waits = Record<'waitForTimeout' | 'networkidle', string[]>;

/** What the declaration of `name` nearest to it begins with; undefined for a parameter. */
function declared(name: ts.Identifier): ts.Expression | undefined {
  const isIt = (one: { name: ts.BindingName }): boolean =>
    ts.isIdentifier(one.name) && one.name.text === name.text;
  for (let up = name.parent; !ts.isSourceFile(up); up = up.parent) {
    if (ts.isFunctionLike(up) && up.parameters.some(isIt)) return undefined;
    const found = ts.isBlock(up.parent) || ts.isSourceFile(up.parent) ? up.parent.statements : [];
    for (const statement of found) {
      if (!ts.isVariableStatement(statement)) continue;
      const declaration = statement.declarationList.declarations.find(isIt);
      if (declaration) return declaration.initializer;
    }
  }
  return undefined;
}

/** The value an expression stands for: without `as const` and the like, a constant by what it holds. */
function valueOf(expression: ts.Expression): ts.Expression {
  if (
    ts.isAsExpression(expression) ||
    ts.isSatisfiesExpression(expression) ||
    ts.isParenthesizedExpression(expression)
  ) {
    return valueOf(expression.expression);
  }
  const held = ts.isIdentifier(expression) ? declared(expression) : undefined;
  return held ? valueOf(held) : expression;
}

function isIdle(expression: ts.Expression): boolean {
  const value = valueOf(expression);
  return ts.isStringLiteralLike(value) && value.text === 'networkidle';
}

/** Whether an argument is the options of a visit that ends when the network is quiet. */
function endsIdle(argument: ts.Expression): boolean {
  const value = valueOf(argument);
  return (
    ts.isObjectLiteralExpression(value) &&
    value.properties.some((property) => {
      if (ts.isSpreadAssignment(property)) return endsIdle(property.expression);
      if (property.name.getText() !== 'waitUntil') return false;
      if (ts.isShorthandPropertyAssignment(property)) return isIdle(property.name);
      return ts.isPropertyAssignment(property) && isIdle(property.initializer);
    })
  );
}

/** The name of the method an expression takes from an object: `a.name`, `a['name']`. */
function methodOf(node: ts.Node): string | undefined {
  if (ts.isPropertyAccessExpression(node)) return node.name.text;
  if (!ts.isElementAccessExpression(node)) return undefined;
  const { argumentExpression: name } = node;
  return ts.isStringLiteralLike(name) ? name.text : undefined;
}

/** Adds the raw waits of one file to `waits`, each as `file:line`. */
export function addWaits(waits: Waits, file: string, text: string): void {
  const source = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true);
  const visit = (node: ts.Node): void => {
    const add = (kind: keyof Waits): void => {
      const { line } = source.getLineAndCharacterOfPosition(node.getStart());
      waits[kind].push(`${file}:${line + 1}`);
    };
    // Taken from a page, called there or later.
    if (methodOf(node) === 'waitForTimeout') add('waitForTimeout');
    if (ts.isCallExpression(node)) {
      const [first] = node.arguments;
      const waitsForState = methodOf(node.expression) === 'waitForLoadState';
      // Any call with `waitUntil`: a `goto`, a `reload`, or a helper that hands it on to one.
      if (waitsForState ? first && isIdle(first) : node.arguments.some(endsIdle)) {
        add('networkidle');
      }
    }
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
