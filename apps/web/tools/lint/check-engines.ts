/**
 * Fails when a `.svelte` or `.svelte.ts` file under `src` keeps a heavy engine
 * (`engines.ts` names them) in `$state` in place of `$state.raw`.
 *
 *   node tools/lint/check-engines.ts
 *
 * Part of `pnpm run check`. Takes no arguments and writes nothing.
 */
import path from 'node:path';

import { checkEngines } from './engines.ts';

const WEB_ROOT = path.resolve(import.meta.dirname, '../..');

if (process.argv.length > 2) {
  console.error('usage: node tools/lint/check-engines.ts (no arguments)');
  process.exit(2);
}

const { files, problems } = checkEngines(WEB_ROOT);
if (problems.length > 0) {
  for (const problem of problems) console.error(problem);
  console.error(`engines: ${problems.length} engine(s) kept in deep reactive state`);
  process.exit(1);
}
console.log(`engines: ${files.length} files keep their engines out of deep state`);
