/**
 * Zero-exception file and function length gate for `src`.
 *
 * Every measured file under `src` must be at most `MAX_FILE_LINES` (500) lines,
 * and every function, snippet, or class static block at most `MAX_FUNCTION_LINES`
 * (100) lines. No exception list exists: code that would exceed a limit is split
 * along a clean responsibility boundary first. Tests are measured the same way and held
 * by `test-lengths.ts`.
 */
import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';

import { ESLint, type Linter, type Rule } from 'eslint';
import svelte from 'eslint-plugin-svelte';
import ts from 'typescript-eslint';

import svelteConfig from '../../svelte.config.js';

/** The most lines a file of `src` may have. */
export const MAX_FILE_LINES = 500;
/** The most lines a function may have. */
export const MAX_FUNCTION_LINES = 100;

/** The folder that is measured, from the web app's root. */
export const MEASURED = 'src';
const EXTENSIONS = ['.ts', '.svelte', '.js'];
const UNMEASURED = ['.mts', '.cts', '.mjs', '.cjs', '.tsx', '.jsx'];
export const GENERATED = [
  'src/lib/i18n/paraglide/',
  'src/lib/api/contract.ts',
  'src/lib/api/contract-bounds.ts',
];

export interface Subject {
  /** A suite is the function a `describe` is handed: what holds tests, not one of them. */
  kind: 'file' | 'function' | 'suite';
  file: string;
  name?: string;
}

export interface Length extends Subject {
  lines: number;
  at: number;
}

/** The most lines a file or a function of `src` may have. */
export function limitOf(subject: Subject): number {
  return subject.kind === 'file' ? MAX_FILE_LINES : MAX_FUNCTION_LINES;
}

export function shown(subject: Subject): string {
  return subject.kind === 'file' ? subject.file : `${subject.file}: function ${subject.name ?? ''}`;
}

/** By file, and in one by where they start. */
export function byPlace(a: Length, b: Length): number {
  return a.file < b.file ? -1 : a.file > b.file ? 1 : a.at - b.at;
}

/**
 * Checks every measured file and function directly against `limit`, for `src`
 * `MAX_FILE_LINES` and `MAX_FUNCTION_LINES`, with zero exceptions.
 */
export function judge(
  measured: readonly Length[],
  limit: (subject: Subject) => number = limitOf,
): string[] {
  return measured
    .filter((length) => length.lines > limit(length))
    .sort(byPlace)
    .map(
      (length) =>
        `${length.file}:${length.at}: ${shown(length)} has ${length.lines} lines, the limit is ${limit(length)}`,
    );
}

export function countLines(text: string): number {
  if (text === '') return 0;
  const lines = text.split(/\r\n|\r|\n/);
  return lines.length - (lines.at(-1) === '' ? 1 : 0);
}

/** The files with code under `folders`, without what a tool writes; each folder is there. */
export function measuredFiles(root: string, folders: readonly string[] = [MEASURED]): string[] {
  const files: string[] = [];
  const walk = (relative: string): void => {
    const entries = readdirSync(path.join(root, relative), { withFileTypes: true });
    for (const entry of entries.sort((a, b) => (a.name < b.name ? -1 : 1))) {
      const child = `${relative}/${entry.name}`;
      if (GENERATED.some((made) => child === made || `${child}/` === made)) continue;
      if (entry.isSymbolicLink()) throw new Error(`${child} is a symbolic link`);
      if (entry.isDirectory()) walk(child);
      else if (EXTENSIONS.some((extension) => entry.name.endsWith(extension))) files.push(child);
      else if (UNMEASURED.some((extension) => entry.name.endsWith(extension))) {
        throw new Error(
          `${child} is code in a form that is not measured: write it as .ts, .svelte or .js`,
        );
      }
    }
  };
  folders.forEach(walk);
  return files;
}

interface Named {
  type: string;
  id?: { type: string; name?: string } | null;
  key?: { type: string; name?: unknown };
  callee?: Named;
  property?: { type: string; name?: string };
  name?: unknown;
  parent?: Named | null;
  object?: Named;
  tag?: Named;
  arguments?: readonly { type: string; value?: unknown; quasis?: { value: { raw: string } }[] }[];
}

const FUNCTIONS = ['FunctionDeclaration', 'FunctionExpression', 'ArrowFunctionExpression'];
const BLOCKS = ['SvelteSnippetBlock', 'StaticBlock'];
const MEMBERS = ['Property', 'MethodDefinition', 'PropertyDefinition'];

function text(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined;
}

/** What a call is told apart by where it is handed a text first: a test's title. */
function titleOf(call: Named): string {
  const [first] = call.arguments ?? [];
  const title =
    text(first?.value) ?? first?.quasis?.map((quasi) => quasi.value.raw).join('${…}') ?? '';
  return title === '' ? '' : `'${title}'`;
}

/** What a call calls, under the calls that make it: `it.each` of ``it.each(rows)('title')``. */
function calledBy(call: Named): Named | undefined {
  let callee = call.callee;
  while (callee?.type === 'CallExpression' || callee?.type === 'TaggedTemplateExpression') {
    callee = callee.callee ?? callee.tag;
  }
  return callee;
}

/** Whether a function is handed to `describe`, `test.describe.serial`, `describe.each(…)`. */
function isSuite(node: Named): boolean {
  if (node.parent?.type !== 'CallExpression') return false;
  if (node.parent.callee === node) return false;
  let callee = calledBy(node.parent);
  while (callee !== undefined) {
    if (callee.name === 'describe' || callee.property?.name === 'describe') return true;
    callee = callee.object;
  }
  return false;
}

function ownName(node: Named): string {
  const { id, parent } = node;
  if (node.type === 'StaticBlock') return 'static{}';
  if (id?.name !== undefined && node.type !== 'ArrowFunctionExpression') return id.name;
  if (parent === undefined || parent === null) return '<anonymous>';
  if (parent.type === 'VariableDeclarator' && parent.id?.type === 'Identifier') {
    return parent.id.name ?? '<anonymous>';
  }
  if (MEMBERS.includes(parent.type) && parent.key !== undefined) {
    const name = text(parent.key.name);
    if (parent.key.type === 'Identifier' && name !== undefined) return name;
    if (parent.key.type === 'PrivateIdentifier' && name !== undefined) return `#${name}`;
  }
  if (
    (parent.type === 'CallExpression' || parent.type === 'NewExpression') &&
    parent.callee !== node
  ) {
    const callee = calledBy(parent);
    const called = callee?.type === 'MemberExpression' ? callee.property?.name : text(callee?.name);
    if (called !== undefined) return `${called}(${titleOf(parent)})`;
  }
  if (parent.type === 'SvelteMustacheTag' && parent.parent?.key !== undefined) {
    const attribute = text(parent.parent.key.name);
    if (attribute !== undefined) return attribute;
  }
  return '<anonymous>';
}

function nameOf(node: Rule.Node): string {
  const self: Named = node;
  const names = [ownName(self)];
  for (let outer = self.parent; outer; outer = outer.parent) {
    if (FUNCTIONS.includes(outer.type) || BLOCKS.includes(outer.type)) {
      // A test is the one it was when what holds it is given another title.
      if (!isSuite(outer)) names.unshift(ownName(outer));
    } else if (outer.type === 'ClassDeclaration' || outer.type === 'ClassExpression') {
      names.unshift(outer.id?.name ?? ownName(outer));
    }
  }
  return names.join('/');
}

const everyFunction: Rule.RuleModule = {
  meta: {
    type: 'suggestion',
    docs: { description: 'reports the length of every function' },
    schema: [],
    messages: { function: '{{lines}} {{name}}', suite: '{{lines}} {{name}}' },
  },
  create(context) {
    const report = (node: Rule.Node): void => {
      if (node.loc === null || node.loc === undefined) return;
      const lines = node.loc.end.line - node.loc.start.line + 1;
      context.report({
        node,
        messageId: isSuite(node) ? 'suite' : 'function',
        data: { lines: String(lines), name: nameOf(node) },
      });
    };
    return Object.fromEntries([...FUNCTIONS, ...BLOCKS].map((type) => [type, report]));
  },
};

const RULE = 'fvoci-lengths/every-function';

export const measuringConfig: Linter.Config[] = [
  ...svelte.configs.base,
  { files: ['**/*.ts'], ignores: ['**/*.svelte.ts'], languageOptions: { parser: ts.parser } },
  {
    files: ['**/*.svelte', '**/*.svelte.ts', '**/*.svelte.js'],
    languageOptions: { parserOptions: { parser: ts.parser, svelteConfig } },
  },
  {
    linterOptions: { noInlineConfig: true, reportUnusedDisableDirectives: 'off' },
    plugins: { 'fvoci-lengths': { rules: { 'every-function': everyFunction } } },
    rules: { [RULE]: 'error', 'svelte/comment-directive': 'off' },
  },
];

const NOT_OBEYED = "has no effect because you have 'noInlineConfig'";

export function functionsOf(file: string, messages: readonly Linter.LintMessage[]): Length[] {
  const functions: Length[] = [];
  for (const message of messages) {
    if (message.ruleId === RULE) {
      const kind = message.messageId === 'suite' ? 'suite' : 'function';
      const [lines = ''] = message.message.split(' ', 1);
      const name = message.message.slice(lines.length + 1);
      functions.push({ kind, file, name, lines: Number(lines), at: message.line });
    } else if (!message.message.includes(NOT_OBEYED)) {
      throw new Error(`${file}:${message.line}: not measured: ${message.message}`);
    }
  }
  return functions;
}

/** The length of each source, a file of `root` by its name, and of the functions in it. */
export async function measureTexts(
  root: string,
  sources: Iterable<{ file: string; text: string }>,
): Promise<Length[]> {
  const eslint = new ESLint({
    cwd: root,
    overrideConfigFile: true,
    overrideConfig: measuringConfig,
    ignore: false,
  });
  const measured: Length[] = [];
  for (const { file, text } of sources) {
    measured.push({ kind: 'file', file, lines: countLines(text), at: 1 });
    const results = await eslint.lintText(text, { filePath: path.join(root, file) });
    for (const result of results) measured.push(...functionsOf(file, result.messages));
  }
  return measured;
}

export async function measure(
  root: string,
  folders: readonly string[] = [MEASURED],
): Promise<Length[]> {
  const sources = measuredFiles(root, folders).map((file) => ({
    file,
    text: readFileSync(path.join(root, file), 'utf8'),
  }));
  return measureTexts(root, sources);
}

export async function check(root: string): Promise<{ measured: Length[]; problems: string[] }> {
  const measured = await measure(root);
  return { measured, problems: judge(measured) };
}
