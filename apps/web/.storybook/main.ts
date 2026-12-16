import path from 'node:path';

import type { StorybookConfig } from '@storybook/svelte-vite';
import type { Plugin } from 'vite';

/**
 * Storybook renders offline deterministic previews and deploys to Cloudflare
 * Workers Static Assets (25 MiB per-file cap). Stub heavy build-only virtual
 * WASM/data modules (`rhwp_bg.wasm` alone is 26 MiB) so assembled shell stories
 * bundle cleanly without shipping unused megabyte binaries.
 */
function storybookVirtualStubs(): Plugin {
  const stubs: Record<string, string> = {
    'virtual:rhwp-wasm': 'export default "";',
    'virtual:tidy-wasm': 'export default "";',
    'virtual:pdfjs-data': 'export const cMaps = {}; export const decoders = {};',
  };
  return {
    name: 'storybook:virtual-stubs',
    resolveId(id) {
      return id in stubs ? `\0${id}` : undefined;
    },
    load(id) {
      if (!id.startsWith('\0')) return undefined;
      const code = stubs[id.slice(1)];
      return code !== undefined ? { code, moduleSideEffects: false } : undefined;
    },
  };
}

/**
 * Removes fallback `new URL('..._bg.wasm', import.meta.url)` asset copies inside
 * `tidyrs-wasm` and `@rhwp/core` loaders so Vite never emits multi-megabyte
 * `.wasm` binaries into `storybook-static/` (including from worker builds).
 */
function storybookTidyWasmStub(): Plugin {
  const fallbacks = [
    {
      file: 'tidy.js',
      pkg: 'tidyrs-wasm',
      target: "module_or_path = new URL('tidy_bg.wasm', import.meta.url);",
    },
    {
      file: 'rhwp.js',
      pkg: '@rhwp',
      target: "module_or_path = new URL('rhwp_bg.wasm', import.meta.url);",
    },
  ] as const;
  return {
    name: 'storybook:wasm-fallback-stub',
    transform(code, id) {
      const clean = id.split('?')[0] ?? '';
      const base = path.basename(clean);
      const match = fallbacks.find((entry) => entry.file === base && clean.includes(entry.pkg));
      if (!match || !code.includes(match.target)) return undefined;
      return {
        code: code.replace(match.target, "throw new Error('WASM is disabled in Storybook');"),
        map: null,
      };
    },
  };
}

const WORKER_OUTPUT_NAMES = {
  entryFileNames: 'assets/[name]-[hash].js',
  chunkFileNames: 'assets/[name]-[hash].js',
  assetFileNames: 'assets/[name]-[hash][extname]',
} as const;

const config: StorybookConfig = {
  framework: '@storybook/svelte-vite',
  stories: ['../stories/**/*.stories.ts'],
  // Keep Storybook's internal `sb-common-assets` from `node_modules`, but do not copy
  // the product app's `public/static/` directory into `storybook-static/`.
  staticDirs: (dirs = []) =>
    dirs.filter((entry) => {
      const from = typeof entry === 'string' ? entry : entry.from;
      return from.includes('node_modules');
    }),
  addons: [],
  core: {
    // Nothing leaves the machine: no usage statistics, crash reports or news.
    disableTelemetry: true,
    enableCrashReports: false,
    disableWhatsNewNotifications: true,
    disableProjectJson: true,
  },
  viteFinal(viteConfig) {
    // The app's build steps (hashed names for the server, notices, compression)
    // shape the product's output directory and do not apply to Storybook's.
    return {
      ...viteConfig,
      // Do not copy the product app's `public/static/` directory into `storybook-static/`.
      publicDir: false,
      define: {
        ...viteConfig.define,
        'import.meta.env.STORYBOOK': 'true',
      },
      plugins: [
        ...(viteConfig.plugins ?? [])
          .flat()
          .filter(
            (plugin) =>
              !(
                plugin &&
                typeof plugin === 'object' &&
                'name' in plugin &&
                plugin.name.startsWith('fvoci:')
              ),
          ),
        storybookVirtualStubs(),
        storybookTidyWasmStub(),
      ],
      worker: {
        format: 'iife',
        plugins: () => [storybookVirtualStubs(), storybookTidyWasmStub()],
        rolldownOptions: { output: WORKER_OUTPUT_NAMES },
      },
      experimental: {},
      build: {
        ...viteConfig.build,
        sourcemap: false,
        license: false,
        rolldownOptions: {
          output: {
            codeSplitting: {
              groups: [
                {
                  // Keep Paraglide's message modules together so multi-viewport
                  // overview frames do not issue thousands of tiny HTTP fetches.
                  name: 'i18n',
                  test: /src[\\/]lib[\\/]i18n[\\/]paraglide[\\/]messages[\\/]/,
                  minShareCount: 1,
                  includeDependenciesRecursively: false,
                },
                {
                  // Bundle Lucide icon modules together to cut hundreds of tiny icon requests.
                  name: 'icons',
                  test: /node_modules[\\/]@lucide[\\/]svelte[\\/]/,
                  minShareCount: 1,
                  includeDependenciesRecursively: false,
                },
              ],
            },
          },
        },
        assetsDir: 'assets',
      },
    };
  },
};

export default config;
