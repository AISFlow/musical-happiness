/**
 * The length of the web app's tests: a file and a function of `tests`, `e2e`, `e2e-live`
 * and `stories`, whose `play` functions CI runs, grow only while they are short.
 *
 * One past the limits of `src` (`lengths.ts`: 500 lines a file, 100 a function) where the
 * change is measured from may shrink or stay, never grow; one within them, or new, stays
 * within them. There is no list of the long ones: what each had is read from git. A
 * function is the one it was by its file (a file moved, once git is told of the move with
 * `git mv` or `git add`, is the file it was) and its name,
 * a test's title among it; of several with one name the longest now is held to the longest
 * then. One whose place is gone is found again by its name in another file, so that a long
 * file can be split without rewriting its tests. What `describe` is handed holds tests as
 * a file does and has no limit but the file's.
 *
 * Without a commit to measure from, `MAX_TEST_FILE_LINES` and `MAX_TEST_FUNCTION_LINES`
 * hold alone; they hold everywhere.
 */
import { execFileSync } from 'node:child_process';
import { readFileSync, statSync } from 'node:fs';
import path from 'node:path';

import {
  byPlace,
  judge,
  limitOf,
  measure,
  measureTexts,
  shown,
  type Length,
  type Subject,
} from './lengths.ts';

/** The folders of tests, from the web app's root. */
export const TEST_FOLDERS = ['tests', 'e2e', 'e2e-live', 'stories'];
/** The most lines any file of tests has, however long it was: only ever lowered. */
export const MAX_TEST_FILE_LINES = 1000;
/** The most lines any function of tests has, however long it was: only ever lowered. */
export const MAX_TEST_FUNCTION_LINES = 500;

type Environment = Readonly<Record<string, string | undefined>>;

/** A file the change touched: its path now and its path then, where it has one. */
export interface Change {
  now?: string;
  then?: string;
}

function hardLimitOf(subject: Subject): number {
  return subject.kind === 'file' ? MAX_TEST_FILE_LINES : MAX_TEST_FUNCTION_LINES;
}

function git(root: string, ...args: string[]): string {
  return execFileSync('git', ['-c', 'core.quotePath=false', ...args], {
    cwd: root,
    encoding: 'utf8',
    maxBuffer: 2 ** 28,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
}

/** What git answers, or undefined where it says no: no repository, no such commit. */
function ask(root: string, ...args: string[]): string | undefined {
  try {
    return git(root, ...args).trim();
  } catch {
    return undefined;
  }
}

/**
 * The commit the branch was at before a push: GITHUB_EVENT_BEFORE, else what the event says
 * that GitHub writes to a file for every job. Undefined for a push that made the branch.
 */
function beforePush(env: Environment): string | undefined {
  let before: unknown = env.GITHUB_EVENT_BEFORE;
  if (!before && env.GITHUB_EVENT_PATH) {
    const event: unknown = JSON.parse(readFileSync(env.GITHUB_EVENT_PATH, 'utf8'));
    if (typeof event === 'object' && event && 'before' in event) before = event.before;
  }
  return typeof before === 'string' && /[1-9a-f]/.test(before) ? before : undefined;
}

/** The first parent `HEAD` names, also where the checkout does not hold it. */
function parentOfHead(root: string): string | undefined {
  return /^parent (\w+)$/m.exec(ask(root, 'cat-file', 'commit', 'HEAD') ?? '')?.[1];
}

/**
 * The commit the change is measured from, as `cargo xtask check` has it for Rust: on a
 * machine where HEAD parted from `origin/master` (of a stacked branch, from
 * `origin/<GITHUB_BASE_REF>`); in GitHub's run of a push the commit before it, else, as for
 * a pull request's test merge, the first parent of HEAD. A checkout there holds HEAD alone,
 * so the commit is fetched. Undefined where there is none.
 */
export function baseCommit(root: string, env: Environment): string | undefined {
  if (!env.GITHUB_EVENT_NAME) {
    return ask(root, 'merge-base', `origin/${env.GITHUB_BASE_REF || 'master'}`, 'HEAD');
  }
  const before = env.GITHUB_EVENT_NAME === 'push' ? beforePush(env) : undefined;
  const commit = before ?? parentOfHead(root);
  if (commit !== undefined && ask(root, 'cat-file', '-e', commit) === undefined) {
    git(root, 'fetch', '--quiet', '--no-tags', '--depth=1', 'origin', commit);
  }
  return commit;
}

/** The files of tests that are not as they were at `commit`, those git does not track too. */
export function changesSince(root: string, commit: string): Change[] {
  const diff = ['diff', '--relative', '--name-status', '-z', '-M', commit, '--', ...TEST_FOLDERS];
  const fields = git(root, ...diff).split('\0');
  const changes: Change[] = [];
  for (let at = 0; at + 1 < fields.length; at += 2) {
    const [status = '', path = ''] = fields.slice(at, at + 2);
    if (status.startsWith('R')) {
      changes.push({ then: path, now: fields[at + 2] });
      at += 1;
    } else if (status === 'A') changes.push({ now: path });
    else if (status === 'D') changes.push({ then: path });
    else changes.push({ then: path, now: path });
  }
  const others = git(
    root,
    'ls-files',
    '-z',
    '--others',
    '--exclude-standard',
    '--',
    ...TEST_FOLDERS,
  );
  for (const path of others.split('\0')) if (path !== '') changes.push({ now: path });
  return changes;
}

/** The lengths under each key, the longest last. */
function pools(lengths: readonly [string, number][]): Map<string, number[]> {
  const found = new Map<string, number[]>();
  for (const [key, lines] of [...lengths].sort((a, b) => a[1] - b[1])) {
    const pool = found.get(key);
    if (pool) pool.push(lines);
    else found.set(key, [lines]);
  }
  return found;
}

/**
 * Says each file and function of `now` past the limits of `src` that is longer than it was
 * in `then`, whose files go by their paths now, or was not there.
 */
export function grown(now: readonly Length[], then: readonly Length[], commit: string): string[] {
  const nameOf = ({ kind, name = '' }: Length): string => `${kind} ${name}`;
  const placeOf = (length: Length): string => `${length.file}\0${nameOf(length)}`;
  const inPlace = pools(then.map((length) => [placeOf(length), length.lines]));
  const held: { length: Length; had: number }[] = [];
  const withoutPlace: Length[] = [];
  for (const length of [...now].sort((a, b) => b.lines - a.lines)) {
    const had = inPlace.get(placeOf(length))?.pop();
    if (had === undefined) withoutPlace.push(length);
    else held.push({ length, had });
  }
  const gone = pools(
    [...inPlace].flatMap(([place, pool]) =>
      pool.map((lines): [string, number] => [place.slice(place.indexOf('\0') + 1), lines]),
    ),
  );
  for (const length of withoutPlace) {
    const moved = length.kind === 'file' ? undefined : gone.get(nameOf(length))?.pop();
    held.push({ length, had: moved ?? 0 });
  }
  return held
    .filter(({ length, had }) => length.lines > Math.max(limitOf(length), had))
    .sort((a, b) => byPlace(a.length, b.length))
    .map(
      ({ length, had }) =>
        `${length.file}:${length.at}: ${shown(length)} has ${length.lines} lines, ${had} at ` +
        `${commit.slice(0, 12)}; one of at most ${limitOf(length)} may not grow past them, a ` +
        'longer one not at all',
    );
}

/** The files and functions of tests, what is wrong with them, and what they were held to. */
export async function checkTests(
  root: string,
  env: Environment = process.env,
): Promise<{ measured: Length[]; problems: string[]; commit: string | undefined }> {
  // One whose last test went is not in a checkout.
  const folders = TEST_FOLDERS.filter((folder) =>
    statSync(path.join(root, folder), { throwIfNoEntry: false }),
  );
  const every = await measure(root, folders);
  const measured = every.filter((length) => length.kind !== 'suite');
  const problems = judge(measured, hardLimitOf);
  const commit = baseCommit(root, env);
  if (commit === undefined) return { measured, problems, commit };
  const changes = changesSince(root, commit);
  const touched = new Set(changes.map((change) => change.now));
  const now = measured.filter((length) => touched.has(length.file));
  if (now.some((length) => length.lines > limitOf(length))) {
    const sources = changes.flatMap(({ now: file, then }) =>
      then !== undefined && /\.(?:ts|svelte|js)$/.test(then)
        ? [{ file: file ?? then, text: git(root, 'cat-file', '-p', `${commit}:./${then}`) }]
        : [],
    );
    problems.push(...grown(now, await measureTexts(root, sources), commit));
  }
  return { measured, problems, commit };
}
