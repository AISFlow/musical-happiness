import path from 'node:path';

import { svelte } from '@sveltejs/vite-plugin-svelte';
import tailwindcss from '@tailwindcss/vite';
import { svelteTesting } from '@testing-library/svelte/vite';
import { defineConfig } from 'vitest/config';

import { checkChunkIsolation } from './tools/build/chunk-isolation.ts';
import { cspHashes } from './tools/build/inline-scripts.ts';
import { checkHashedNames, precompress } from './tools/build/output.ts';
import { lazyStringChunks } from './tools/build/lazy-strings.ts';
import { namedBy, signedOutStrings } from './tools/build/signed-out-strings.ts';
import { pdfjsData } from './tools/build/pdfjs-data.ts';
import { rhwpWasm } from './tools/build/rhwp-wasm.ts';
import { studioVersion } from './tools/build/rhwp-studio.ts';
import { pptxRenderer } from './tools/build/pptx-renderer.ts';
import { tidyWasm } from './tools/build/tidy-wasm.ts';
import { buildVersion } from './tools/build/version.ts';
import { vitestParaglideMessages } from './tools/build/vitest-paraglide.ts';
import { thirdPartyNotices } from './tools/licenses/notices.ts';
import { workerPackages } from './tools/licenses/worker-packages.ts';
import { vitestWorkers } from './tools/test-cpus.ts';

/**
 * The server serves `index.html` for every page of the app and everything
 * else from `static/`. It also decides the path the app lives under, at run
 * time: it replaces this placeholder in `index.html` with that path (empty for
 * the root). So the build must not fix a base path: `index.html` refers to its
 * files through the placeholder, and scripts and style sheets refer to each
 * other relatively.
 */
const BASE_URL_PLACEHOLDER = '{{.BaseURL}}';

/**
 * The document the file viewer draws in (src/viewer-frame/), a page of its
 * own. It is built under `static/`, the one folder the server serves as
 * files, and is served as it is: it refers to its files relatively, as it
 * lies beside them.
 */
const VIEWER_FRAME = 'static/viewer-frame.html';

/**
 * The document the HWP editor runs in (src/editor-frame/), a page of its own
 * as the viewer's is. The editor is rhwp-studio, brought into the repository
 * as the package `@fvoci/rhwp-studio` and built from its source here: the
 * names below are what the frame's program loads of it, and what the editor's
 * source asks of a build of its own.
 */
const EDITOR_FRAME = 'static/editor-frame.html';
const FRAMES = [VIEWER_FRAME, EDITOR_FRAME];
const STUDIO = path.resolve(
  import.meta.dirname,
  'node_modules/@fvoci/rhwp-studio/upstream/rhwp-studio',
);
const EDITOR_SOURCE = path.resolve(import.meta.dirname, 'src/editor-frame');
const STUDIO_ALIASES = [
  { find: 'rhwp-studio:page', replacement: `${STUDIO}/index.html?raw` },
  { find: 'rhwp-studio:style', replacement: `${STUDIO}/src/style.css` },
  { find: 'rhwp-studio:theme-init', replacement: `${STUDIO}/public/theme-init.js` },
  { find: 'rhwp-studio:locale-init', replacement: `${STUDIO}/public/locale-init.js` },
  { find: 'rhwp-studio:main', replacement: `${STUDIO}/src/main.ts` },
  // The engine: `@rhwp/core` from npm, given its bytes and without the PDF import (rhwp.ts).
  { find: '@wasm/rhwp.js', replacement: `${EDITOR_SOURCE}/rhwp.ts` },
  // The editor's other renderer, CanvasKit, is left out (no-canvaskit.ts), and so are the
  // two plugins its build can do without: neither is in the repository.
  { find: '@/view/canvaskit-renderer', replacement: `${EDITOR_SOURCE}/no-canvaskit.ts` },
  { find: /^@\//, replacement: `${STUDIO}/src/` },
];
/** What the editor's source reads of its build: its version, and what is left out of it. */
const STUDIO_CONSTANTS = {
  __APP_VERSION__: JSON.stringify(studioVersion()),
  __RHWP_DISABLE_EXTERNAL_WEBFONTS__: 'true',
  __RHWP_HWPCTRL__: 'false',
  __RHWP_AI__: 'false',
};

/** Names of the output files: hexadecimal hashes, which the server recognises (see `build`). */
const OUTPUT_NAMES = {
  hashCharacters: 'hex',
  entryFileNames: 'static/[name]-[hash:16].js',
  // A set of strings is named by its hash alone: Rolldown names it by its entries, a long name
  // every chunk that loads it would carry in its list of what to preload.
  chunkFileNames: ({ name }: { name: string }) =>
    /^i18n(~|$)/.test(name) ? 'static/i18n-[hash:16].js' : 'static/[name]-[hash:16].js',
  assetFileNames: 'static/[name]-[hash:16][extname]',
} as const;

/**
 * Unit tests skip Tailwind CSS scanning and build-only plugins, and collapse
 * Paraglide's 6,000+ message files into one module. Checking `command !== 'build'`
 * keeps `configFactory({ command: 'build', ... })` tests on the exact production config.
 */
const isVitestRun = (command: string): boolean =>
  Boolean(process.env.VITEST) && command !== 'build';

export default defineConfig(({ command }) => ({
  define: {
    ...STUDIO_CONSTANTS,
    ...(isVitestRun(command) ? {} : { 'import.meta.env.STORYBOOK': 'false' }),
  },
  plugins: [
    ...(isVitestRun(command) ? [vitestParaglideMessages(import.meta.dirname)] : [tailwindcss()]),
    svelte(),
    svelteTesting(),
    pdfjsData(),
    rhwpWasm(),
    tidyWasm(),
    pptxRenderer(),
    ...(isVitestRun(command)
      ? []
      : [
          thirdPartyNotices(),
          buildVersion(),
          checkChunkIsolation(import.meta.dirname),
          checkHashedNames(),
          precompress(),
          cspHashes(),
        ]),
  ],
  resolve: {
    alias: [
      { find: '$lib', replacement: path.resolve(import.meta.dirname, 'src/lib') },
      // The diagram library's ELK layout engine is under a licence the project
      // does not allow, so it is left out of the build: this stub takes its
      // place (see the file). The notices step fails the build if the real
      // package is ever bundled.
      {
        find: /^elkjs(\/.*)?$/,
        replacement: path.resolve(import.meta.dirname, 'src/lib/editor/no-elk.ts'),
      },
      // The file viewer's PowerPoint renderer draws charts with echarts; the
      // viewer shows a box in their place, and this stub takes the library's
      // (see the file and tools/build/pptx-renderer.ts).
      {
        find: /^echarts(\/.*)?$/,
        replacement: path.resolve(import.meta.dirname, 'src/viewer-frame/no-echarts.ts'),
      },
      ...STUDIO_ALIASES,
    ],
  },
  experimental:
    command === 'build'
      ? {
          renderBuiltUrl(fileName, { hostId, hostType }) {
            if (hostType !== 'html') return { relative: true };
            if (FRAMES.includes(hostId)) {
              return `./${path.posix.relative(path.posix.dirname(hostId), fileName)}`;
            }
            return `${BASE_URL_PLACEHOLDER}/${fileName}`;
          },
        }
      : {},
  build: {
    outDir: 'dist',
    assetsDir: 'static',
    // Every asset is a file of its own. Vite would otherwise write a small
    // one (the smallest formula font) into the style sheet as a `data:`
    // address, which the page's content security policy does not allow.
    assetsInlineLimit: 0,
    // Raw data for tools/licenses: which packages ended up in the bundle.
    license: { fileName: '.vite/license.json' },
    rolldownOptions: {
      input: {
        index: path.resolve(import.meta.dirname, 'index.html'),
        'viewer-frame': path.resolve(import.meta.dirname, VIEWER_FRAME),
        'editor-frame': path.resolve(import.meta.dirname, EDITOR_FRAME),
      },
      // Hexadecimal, because that is what the server recognises as a
      // content hash. Sixteen digits: a hash of letters a-f only, which the
      // server would not recognise, has a chance of 1 in 6.6 million.
      output: {
        ...OUTPUT_NAMES,
        codeSplitting: {
          // Every group sets `includeDependenciesRecursively: false` (Rolldown defaults to
          // `true`): pulling transitive dependencies into a shared group would attach UI and
          // state code back onto `index.html`'s `<link rel="modulepreload">` list.
          groups: [
            {
              // Keep Svelte's client runtime and its legacy-mode flag (`bits-ui`) in one chunk
              // so no circular edge forms between the runtime and flag modules.
              name: 'svelte',
              test: /[\\/]node_modules[\\/]svelte[\\/]/,
              minShareCount: 2,
              includeDependenciesRecursively: false,
            },
            {
              // Merge tiny leaf constant modules (<150 B minified) so their combined chunk
              // shrinks under gzip as well as brotli/zstd (`fvoci:precompress` checks all three).
              name: 'leaf-constants',
              test: /src[\\/](?:lib[\\/](?:state[\\/](?:assistant|file-versions|diary-types|course-types|presence|knowledge-types|site-reader)|editor[\\/]body-editor)|viewer-frame[\\/]yield-thread)\.ts$/,
              minShareCount: 2,
              includeDependenciesRecursively: false,
            },
            {
              // Boot, error, and generic UI strings needed before sign-in or shell mount (the
              // shell's problem line says the two import lines), with the name a space of one's
              // own is shown by (`workspace-name.ts`), which the boot and a public link name.
              name: 'i18n-boot',
              test: /src[\\/]lib[\\/]i18n[\\/]paraglide[\\/]messages[\\/](?:(?:app|error|problem|ui|shared|centerpanel)_|boardpage_newversion|people_deleted_user|shell_workspace_unnamed|own_space_name\.|import_problem_(?:server_)?busy\.)/i,
              minShareCount: 2,
              includeDependenciesRecursively: false,
            },
            {
              // Pre-authentication, account, invitation, password-reset, legal, and lock-gate
              // strings that a page read without a session names (`SESSIONLESS_PAGES`); the
              // rest, an account's own settings, go with the strings after sign-in.
              name: namedBy(import.meta.dirname, 'i18n-auth'),
              test: /src[\\/]lib[\\/]i18n[\\/]paraglide[\\/]messages[\\/](?:account|auth|login|sign_in|register|reset|invite|verify|password|email|oidc|sso|own_space|terms|legal)_/i,
              minShareCount: 2,
              includeDependenciesRecursively: false,
            },
            {
              // The strings of intake forms, shared by a form's public page and the editor
              // of a board's forms: a page read before signing in loads these alone of them.
              name: 'i18n-forms',
              test: /src[\\/]lib[\\/]i18n[\\/]paraglide[\\/]messages[\\/](?:intake|boardform)_/i,
              minShareCount: 2,
              includeDependenciesRecursively: false,
            },
            {
              // The strings of the pages a signed-out reader opens past the entry (a booking
              // page, a public link's readers, a published site: `SIGNED_OUT_PAGES`), in chunks
              // by the set of those pages whose own modules name them, `i18n-open-*`: such a
              // page loads its own strings and none of the strings after sign-in. Those the
              // shell names as well (untitled names, references) have one chunk of their own,
              // which the shell loads in place of the readers' sets.
              name: signedOutStrings(import.meta.dirname),
              test: /src[\\/]lib[\\/]i18n[\\/]paraglide[\\/]messages[\\/]/,
              minShareCount: 2,
              includeDependenciesRecursively: false,
            },
            {
              // The journal R&R studio's strings, shared by the studio and the module that
              // makes an R&R board: kept whole, as merged sets of others would grow the studio.
              name: 'i18n-rnr',
              test: /src[\\/]lib[\\/]i18n[\\/]paraglide[\\/]messages[\\/]rnr_/i,
              minShareCount: 2,
              includeDependenciesRecursively: false,
            },
            {
              // The strings only lazy code names (a lazy feature, a lazy-split module), in a
              // chunk for each family of such code that shares strings: merged into a set
              // after sign-in, a few would ride in a chunk the shell or the board loads.
              name: lazyStringChunks(import.meta.dirname),
              test: /src[\\/]lib[\\/]i18n[\\/]paraglide[\\/]messages[\\/]/,
              minShareCount: 2,
              includeDependenciesRecursively: false,
            },
            {
              // Every other string goes by the entries that use it (Rolldown's own graph, after
              // linking: the messages' one barrel hides from `getModuleInfo` which entry uses
              // which), so a signed-in page loads the strings of what it draws and few more.
              // A set under 16 KiB joins its nearest neighbour: smaller sets mean more chunks,
              // and a longer list of them to preload in every chunk before them (`App`'s too),
              // larger ones more strings a page does not draw. No page before sign-in, and no
              // page a signed-out reader opens, loads one of these (`FORBIDDEN_IN_PREAUTH`).
              name: 'i18n',
              test: /src[\\/]lib[\\/]i18n[\\/]paraglide[\\/]messages[\\/]/,
              minShareCount: 2,
              entriesAware: true,
              entriesAwareMergeThreshold: 16 * 1024,
              includeDependenciesRecursively: false,
            },
          ],
        },
      },
    },
  },
  // pdf.js's and rhwp's workers, which the viewer's frame starts from their
  // own text (src/viewer-frame/pdf-worker.ts, hwp-worker.ts): classic
  // scripts, as a `blob:` worker of an opaque origin cannot load modules.
  worker: {
    format: 'iife',
    // What each worker bundles, for the notices (their step does not see inside a worker).
    plugins: () => [rhwpWasm(), tidyWasm(), workerPackages()],
    rolldownOptions: { output: OUTPUT_NAMES },
  },
  test: {
    // FVOCI_TEST_CPUS, when it is set (tools/test-cpus.ts); read under Vitest only, so
    // that a wrong value stops no build.
    maxWorkers: process.env.VITEST ? vitestWorkers() : undefined,
    projects: [
      {
        extends: true,
        test: {
          name: 'logic',
          environment: 'node',
          include: [
            'tests/logic/**/*.test.ts',
            'tests/editor/**/*.test.ts',
            'tests/tokens/**/*.test.ts',
            'tests/tools/**/*.test.ts',
          ],
        },
      },
      {
        extends: true,
        test: {
          name: 'ui',
          environment: 'jsdom',
          include: ['tests/ui/**/*.test.ts', 'tests/state/**/*.test.ts'],
          setupFiles: ['tests/ui/setup.ts'],
        },
      },
    ],
  },
}));
