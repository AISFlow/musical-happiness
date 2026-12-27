/**
 * Fails when the sources break one of the rules of their architecture that a reading of
 * them finds, before any test or build:
 *
 * - a `.svelte` or `.svelte.ts` file keeps a heavy engine in `$state` in place of
 *   `$state.raw` (`engines.ts` names them);
 * - a module of the logic but `wire*.ts` knows the wire shapes (`wire-boundary.ts`);
 * - a heavy library is imported statically out of its lazy folders, or the boot reaches it
 *   (`lazy-chunks.ts`).
 *
 *   node tools/lint/check-engines.ts
 *
 * Part of `pnpm run check`. Takes no arguments and writes nothing.
 */
import path from 'node:path';

import { checkEngines } from './engines.ts';
import { checkLazyChunks } from './lazy-chunks.ts';
import { checkWireBoundary } from './wire-boundary.ts';

const WEB_ROOT = path.resolve(import.meta.dirname, '../..');

if (process.argv.length > 2) {
  console.error('usage: node tools/lint/check-engines.ts (no arguments)');
  process.exit(2);
}

const CHECKS = [
  {
    name: 'engines',
    check: checkEngines,
    broken: 'engine(s) kept in deep reactive state',
    kept: 'files keep their engines out of deep state',
  },
  {
    name: 'wire-boundary',
    check: checkWireBoundary,
    broken: 'line(s) that know the wire shapes outside wire*.ts',
    kept: 'files leave the wire shapes to wire*.ts',
  },
  {
    name: 'lazy-chunks',
    check: checkLazyChunks,
    broken: 'heavy librar(ies) outside their lazy chunks',
    kept: 'files leave the heavy libraries to their lazy chunks',
  },
];

for (const { name, check, broken, kept } of CHECKS) {
  const { files, problems } = check(WEB_ROOT);
  for (const problem of problems) console.error(problem);
  if (problems.length > 0) {
    console.error(`${name}: ${problems.length} ${broken}`);
    process.exitCode = 1;
  } else console.log(`${name}: ${files.length} ${kept}`);
}
