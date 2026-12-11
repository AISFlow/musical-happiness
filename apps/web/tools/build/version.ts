/**
 * The version of a build, for a tab that has been open since an older one
 * (`src/lib/chunk-reload.svelte.ts`).
 *
 * It is the content hash in the name of the entry script. Every chunk is named
 * by the hash of its content and its importers name it, so the entry's hash
 * changes with any script of the app; and the page of a build names its entry
 * script, so a tab knows the version it runs without a byte of script for it.
 * The build writes the same hash to `static/version.json`:
 *
 *   { "version": "0123456789abcdef" }
 *
 * The server sends the file with `Cache-Control: no-cache`, as every file under
 * `static/` whose name has no content hash (`output.ts`).
 */
import type { Plugin } from 'vite';

/** The name of the file, from the output directory. */
export const VERSION_FILE = 'static/version.json';

/** The version the name of the page's entry script carries: what is between `index-` and `.js`. */
export function versionOfScript(fileName: string): string | undefined {
  return /\/index-(\w+)\.js$/.exec(fileName)?.[1];
}

/** Writes `static/version.json` for the entry script of `index.html`. */
export function buildVersion(): Plugin {
  return {
    name: 'fvoci:build-version',
    apply: 'build',
    generateBundle(_options, bundle) {
      const entry = Object.values(bundle).find(
        (file) => file.type === 'chunk' && file.isEntry && file.name === 'index',
      );
      // A build of another entry (a worker's) has no page to tell the version of.
      if (!entry) return;
      const version = versionOfScript(entry.fileName);
      if (!version)
        this.error(`the entry script ${entry.fileName} has no content hash in its name`);
      this.emitFile({
        type: 'asset',
        fileName: VERSION_FILE,
        source: `${JSON.stringify({ version })}\n`,
      });
    },
  };
}
