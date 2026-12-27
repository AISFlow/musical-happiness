/**
 * Static check: only `wire*.ts` of the logic knows the wire shapes.
 *
 * No other module of `src/lib/logic` looks inside the `fields` of a block or parses or
 * writes JSON itself, and no test of `tests/logic` but those of wire.ts reads `fields`.
 * The rules are those of `tests/logic/wire-boundary.test.ts`, line by line, said here
 * before any test runs; the folders inside `src/lib/logic` are read as well, which that
 * test does not.
 */
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';

const READS_FIELDS = /\.fields\b/;

/** What a folder's files may not do. `tests/logic` is read as its test reads it: itself alone. */
const RULES = [
  {
    folder: 'src/lib/logic',
    recursive: true,
    pattern: READS_FIELDS,
    what: 'reads the `fields` of a block; ask wire.ts',
  },
  {
    folder: 'src/lib/logic',
    recursive: true,
    pattern: /JSON\.(?:parse|stringify)/,
    what: 'parses or writes JSON; ask wire.ts',
  },
  {
    folder: 'tests/logic',
    recursive: false,
    pattern: READS_FIELDS,
    what: 'reads the `fields` of a block; test wire.ts in `wire*.test.ts`',
  },
];

/** A file of the wire shapes: `wire.ts`, `wire-blocks.ts`. */
const WIRE = /^wire[.-]/;

/** The lines of `text` that break a rule of `folder`, as `file:line: what`. */
function findWireReads(folder: string, file: string, text: string): string[] {
  const rules = RULES.filter((rule) => rule.folder === folder);
  return text
    .split('\n')
    .flatMap((line, index) =>
      rules
        .filter(({ pattern }) => pattern.test(line))
        .map(({ what }) => `${file}:${index + 1}: ${what}`),
    );
}

export function checkWireBoundary(root: string): { files: string[]; problems: string[] } {
  const files: string[] = [];
  const problems: string[] = [];
  for (const { folder, recursive } of new Map(RULES.map((rule) => [rule.folder, rule])).values()) {
    if (!existsSync(path.join(root, folder))) continue;
    for (const name of readdirSync(path.join(root, folder), { recursive, encoding: 'utf8' })) {
      if (!name.endsWith('.ts') || WIRE.test(path.basename(name))) continue;
      const file = `${folder}/${name.split(path.sep).join('/')}`;
      files.push(file);
      problems.push(...findWireReads(folder, file, readFileSync(path.join(root, file), 'utf8')));
    }
  }
  return { files, problems };
}
