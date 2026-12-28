/** The ratchet of the lengths of tests (`tools/lint/test-lengths.ts`). */
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import type { Length } from '../../tools/lint/lengths.ts';
import { checkTests, grown, MAX_TEST_FILE_LINES } from '../../tools/lint/test-lengths.ts';

/** Lengths written `file name lines`; a file's own as `file - lines`. */
function lengths(...written: string[]): Length[] {
  return written.map((one) => {
    const [file = '', name = '', lines] = one.split(' ');
    const subject = name === '-' ? { kind: 'file' as const } : { kind: 'function' as const, name };
    return { ...subject, file, lines: Number(lines), at: 1 };
  });
}

describe('what a test may grow to', () => {
  it.each([
    ['new, at the limits', [], ['a - 500', 'a t 100'], 0],
    ['new, past them', [], ['a - 501', 'a t 101'], 2],
    ['past them now', ['a - 500', 'a t 100'], ['a - 501', 'a t 101'], 2],
    ['long, and as it was or shorter', ['a - 900', 'a t 150'], ['a - 900', 'a t 149'], 0],
    ['long, and a line longer', ['a - 900', 'a t 150'], ['a - 901', 'a t 151'], 2],
    ['two of one name, the shorter grown', ['a t 150', 'a t 120'], ['a t 121', 'a t 150'], 1],
    ['moved to another file', ['a t 150'], ['b t 150'], 0],
    ['moved and grown', ['a t 150'], ['b t 151'], 1],
    ['copied to another file', ['a t 150'], ['a t 150', 'b t 150'], 1],
    ['a long file under another name', ['a - 900'], ['b - 900'], 1],
  ])('%s', (_, then, now, refused) => {
    expect(grown(lengths(...now), lengths(...then), 'abc')).toHaveLength(refused);
  });
});

describe('the base a test is held to', () => {
  let root = '';
  beforeEach(() => {
    root = mkdtempSync(path.join(tmpdir(), 'fvoci-test-lengths-'));
  });
  afterEach(() => {
    rmSync(root, { recursive: true, force: true });
  });
  const write = (name: string, lines: number): void => {
    mkdirSync(path.dirname(path.join(root, name)), { recursive: true });
    writeFileSync(path.join(root, name), '// a\n'.repeat(lines));
  };
  const git = (cwd: string, ...args: string[]): string => {
    const own = ['user.name=a', 'user.email=a@example.invalid', 'commit.gpgsign=false'];
    const all = [...own.flatMap((one) => ['-c', one]), ...args];
    return execFileSync('git', all, { cwd, stdio: 'pipe', encoding: 'utf8' });
  };
  const refused = async (at: string, env = {}): Promise<string[]> =>
    (await checkTests(at, env)).problems.map((problem) => problem.replace(/^(.*?):.*?has/, '$1'));

  it('is where HEAD parted from master, the parent of a test merge, or none', async () => {
    const app = path.join(root, 'apps/web');
    write('apps/web/tests/long.ts', 600);
    write('apps/web/e2e/moved.ts', 700);
    write('apps/web/e2e/huge.ts', MAX_TEST_FILE_LINES + 1);
    const huge: unknown = expect.stringContaining('e2e/huge.ts 1001 lines, the limit is 1000');
    expect(await refused(app)).toEqual([huge]);

    write('apps/web/e2e/huge.ts', MAX_TEST_FILE_LINES);
    git(root, 'init', '--quiet', '--initial-branch=master');
    git(root, 'add', '--all');
    git(root, 'commit', '--quiet', '-m', 'base');
    git(root, 'update-ref', 'refs/remotes/origin/master', 'HEAD');
    git(root, 'switch', '--quiet', '-c', 'change');
    write('apps/web/tests/long.ts', 601);
    git(root, 'mv', 'apps/web/e2e/moved.ts', 'apps/web/e2e/renamed.ts');
    git(root, 'commit', '--quiet', '--all', '-m', 'change');
    const long: unknown = expect.stringContaining('tests/long.ts 601 lines, 600 at');
    expect(await refused(app)).toEqual([long]);
    write('apps/web/e2e/new.ts', 501);
    const added: unknown = expect.stringContaining('e2e/new.ts 501 lines, 0 at');
    expect(await refused(app)).toEqual([added, long]);

    // GitHub's checkout of a test merge: the merge alone, its parents only named.
    git(root, 'switch', '--quiet', 'master');
    git(root, 'merge', '--quiet', '--no-ff', '-m', 'test merge', 'change');
    const checkout = path.join(root, 'checkout');
    git(root, 'clone', '--quiet', '--depth=1', `file://${root}`, checkout);
    const run = { GITHUB_EVENT_NAME: 'pull_request' };
    expect(await refused(path.join(checkout, 'apps/web'), run)).toEqual([long]);

    // A push of two commits, the first of which made the test long.
    const before = git(root, 'rev-parse', 'HEAD^1').trim();
    git(root, 'commit', '--quiet', '--allow-empty', '-m', 'another');
    const event = path.join(root, 'event.json');
    writeFileSync(event, JSON.stringify({ before }));
    const push = { GITHUB_EVENT_NAME: 'push', GITHUB_EVENT_PATH: event };
    rmSync(path.join(app, 'e2e/new.ts'));
    expect(await refused(app, push)).toEqual([long]);
  }, 60_000);
});
