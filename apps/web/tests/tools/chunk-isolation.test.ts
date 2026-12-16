/**
 * How the build splits the bundle into chunks, and the guard that keeps the lazy
 * features out of the boot, the pre-auth pages and the shell: the groups it pins, the
 * cycles and leaks it finds, and how it fails a build.
 */
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import {
  checkChunkIsolation,
  chunkStem,
  findChunkCycles,
  lazyFeatureLeaks,
  verifyChunkIsolation,
  type ChunkGraphNode,
} from '../../tools/build/chunk-isolation.ts';
import configFactory from '../../vite.config.ts';

import { linkPageBundle, linkPageChunks, WEB_ROOT } from './link-pages.ts';

describe('bundle codeSplitting and lazy-chunk isolation invariants', () => {
  it('pins the exact ordered codeSplitting groups with includeDependenciesRecursively: false and minShareCount >= 2', () => {
    const resolved =
      typeof configFactory === 'function'
        ? configFactory({ command: 'build', mode: 'production' })
        : configFactory;
    const output = resolved.build?.rolldownOptions?.output;
    const singleOutput = Array.isArray(output) ? output[0] : output;
    const splitting = singleOutput?.codeSplitting;
    const groups = typeof splitting === 'object' ? (splitting.groups ?? []) : [];
    // The pre-auth strings a page without a session names, and those of the pages a
    // signed-out reader opens, are named by the pages that name them
    // (`signed-out-pages.test.ts`); those only lazy code names, by its family
    // (`lazy-strings.test.ts`); the rest go by the entries that use them, by hash.
    expect(groups.map((group) => group.name)).toEqual([
      'svelte',
      'leaf-constants',
      'i18n-boot',
      expect.any(Function),
      'i18n-forms',
      expect.any(Function),
      'i18n-rnr',
      expect.any(Function),
      'i18n',
    ]);
    expect(groups.at(-1)).toMatchObject({ entriesAware: true });
    const names = singleOutput?.chunkFileNames;
    if (typeof names !== 'function') throw new Error('chunkFileNames is a function');
    const named = (name: string): unknown => names({ name } as Parameters<typeof names>[0]);
    expect(named('i18n~BoardPage~WikiPage')).toBe('static/i18n-[hash:16].js');
    expect(named('i18n')).toBe('static/i18n-[hash:16].js');
    expect(named('i18n-auth')).toBe('static/[name]-[hash:16].js');
    expect(named('BoardPage')).toBe('static/[name]-[hash:16].js');
    for (const group of groups) {
      const groupLabel = typeof group.name === 'string' ? group.name : 'dynamic-group';
      expect(group.includeDependenciesRecursively, groupLabel).toBe(false);
      expect(group.minShareCount ?? 0, groupLabel).toBeGreaterThanOrEqual(2);
    }
  });

  it('keeps tailwindcss and every production build plugin under command=build even when VITEST is set', () => {
    expect(process.env.VITEST).toBeTruthy();
    const flattenNames = (plugins: unknown): string[] => {
      if (Array.isArray(plugins)) return plugins.flatMap(flattenNames);
      if (
        plugins &&
        typeof plugins === 'object' &&
        'name' in plugins &&
        typeof plugins.name === 'string'
      ) {
        return [plugins.name];
      }
      return [];
    };
    const resolve = (command: 'build' | 'serve', mode: string) =>
      typeof configFactory === 'function' ? configFactory({ command, mode }) : configFactory;

    const prodPlugins = flattenNames(resolve('build', 'production').plugins);
    expect(prodPlugins.some((name) => name.startsWith('@tailwindcss/vite:'))).toBe(true);
    for (const required of [
      'fvoci:third-party-notices',
      'fvoci:build-version',
      'fvoci:check-chunk-isolation',
      'fvoci:check-hashed-names',
      'fvoci:precompress',
      'fvoci:csp-hashes',
    ]) {
      expect(prodPlugins, required).toContain(required);
    }
    expect(prodPlugins).not.toContain('fvoci:vitest-paraglide-messages');

    const vitestPlugins = flattenNames(resolve('serve', 'test').plugins);
    expect(vitestPlugins).toContain('fvoci:vitest-paraglide-messages');
    expect(vitestPlugins.some((name) => name.startsWith('@tailwindcss/vite:'))).toBe(false);
    expect(vitestPlugins).not.toContain('fvoci:precompress');
  });

  it('keeps heavy shell, header, search, notification, and org subtrees behind LazyChunk or dynamic import()', () => {
    const checkLazy = (relFile: string, forbiddenStatic: readonly string[]): void => {
      const source = readFileSync(path.join(WEB_ROOT, relFile), 'utf8');
      for (const spec of forbiddenStatic) {
        expect(source, `${relFile} must not statically import ${spec}`).not.toMatch(
          new RegExp(`^\\s*import\\s+[^;]*from\\s+['"]${spec.replaceAll('.', '\\.')}['"]`, 'm'),
        );
      }
      expect(source, `${relFile} must use dynamic import() or LazyDialog/LazyView`).toMatch(
        /\bimport\s*\(|\bLazy(?:Dialog|View|Surface|Chunk)\b/,
      );
    };

    checkLazy('src/app/App.svelte', ['./OrgHost.svelte', './WorkspaceShellHost.svelte']);
    checkLazy('src/app/WorkspaceShellHost.svelte', ['./PasswordNoticeHost.svelte']);
    checkLazy('src/app/TopBarTools.svelte', ['./TimeHost.svelte']);
    checkLazy('src/lib/features/view-header/ViewHeader.svelte', [
      './PropertiesPanel.svelte',
      './FilterEditor.svelte',
      './SortEditor.svelte',
      './view-csv.ts',
      './view-ics.ts',
    ]);
    checkLazy('src/lib/features/view-header/view-export.ts', ['./view-csv.ts', './view-ics.ts']);
    checkLazy('src/lib/features/search/SearchDialog.svelte', ['./SearchDialogBody.svelte']);
    checkLazy('src/lib/features/notifications/NotificationBell.svelte', [
      './NotificationBellPanel.svelte',
    ]);
    checkLazy('src/lib/features/shell/WorkspaceSwitcher.svelte', [
      './NewOrganizationDialog.svelte',
    ]);
    checkLazy('src/lib/features/shell/ShortcutsDialog.svelte', ['./ShortcutsDialogBody.svelte']);
    expect(
      readFileSync(path.join(WEB_ROOT, 'src/lib/features/shell/dialog-chunks.ts'), 'utf8'),
    ).toContain("import('./NewOrganizationDialog.svelte')");
    expect(
      readFileSync(path.join(WEB_ROOT, 'src/lib/features/shell/dialog-chunks.ts'), 'utf8'),
    ).toContain("import('./ShortcutsDialogBody.svelte')");
    expect(
      readFileSync(path.join(WEB_ROOT, 'src/lib/features/search/search-chunk.ts'), 'utf8'),
    ).toContain("import('./SearchDialogBody.svelte')");
  });

  it('detects Tarjan SCC cycles, unexpected index.html preloads, pre-auth leaks, and lazy-module leaks', () => {
    expect(chunkStem('static/chunk-reload.svelte-481f36c3a2b16276.js')).toBe('chunk-reload.svelte');

    const cleanGraph: ChunkGraphNode[] = [
      {
        fileName: 'static/index-0000000000000001.js',
        imports: ['static/svelte-0000000000000002.js'],
        moduleIds: ['/repo/apps/web/src/app/main.ts'],
      },
      {
        fileName: 'static/svelte-0000000000000002.js',
        imports: [],
        moduleIds: ['/repo/node_modules/svelte/src/index-client.js'],
      },
      {
        fileName: 'static/App-0000000000000003.js',
        imports: ['static/i18n-auth-0000000000000004.js'],
        moduleIds: ['/repo/apps/web/src/app/App.svelte'],
      },
      {
        fileName: 'static/SignInPage-0000000000000008.js',
        imports: ['static/i18n-auth-0000000000000004.js'],
        moduleIds: ['/repo/apps/web/src/app/SignInPage.svelte'],
      },
      {
        fileName: 'static/InvitePage-0000000000000009.js',
        imports: ['static/i18n-auth-0000000000000004.js'],
        moduleIds: ['/repo/apps/web/src/app/InvitePage.svelte'],
      },
      {
        fileName: 'static/AccountLeaving-000000000000000a.js',
        imports: ['static/i18n-auth-0000000000000004.js'],
        moduleIds: ['/repo/apps/web/src/app/AccountLeaving.svelte'],
      },
      {
        fileName: 'static/i18n-auth-0000000000000004.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/lib/i18n/paraglide/messages/login_title.js'],
      },
      {
        fileName: 'static/WorkspaceShellHost-0000000000000005.js',
        imports: ['static/i18n-0000000000000006.js'],
        moduleIds: ['/repo/apps/web/src/app/WorkspaceShellHost.svelte'],
      },
      {
        fileName: 'static/i18n-0000000000000006.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/lib/i18n/paraglide/messages/shell_search.js'],
      },
      {
        fileName: 'static/BoardPage-0000000000000007.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/app/BoardPage.svelte'],
      },
      {
        fileName: 'static/WikiPage-0000000000000008.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/app/WikiPage.svelte'],
      },
      {
        fileName: 'static/FileViewer-000000000000000b.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/lib/components/file-viewer/FileViewer.svelte'],
      },
      ...linkPageChunks(0x20),
    ];
    const validHtml =
      '<link rel="modulepreload" crossorigin href="{{.BaseURL}}/static/svelte-0000000000000002.js">';
    expect(verifyChunkIsolation(cleanGraph, validHtml)).toEqual([]);

    // (a) Tarjan SCC cycle & self-loop
    expect(
      findChunkCycles([
        {
          fileName: 'static/a-1111111111111111.js',
          imports: ['static/b-2222222222222222.js'],
          moduleIds: [],
        },
        {
          fileName: 'static/b-2222222222222222.js',
          imports: ['static/a-1111111111111111.js'],
          moduleIds: [],
        },
      ]),
    ).toHaveLength(1);
    expect(
      findChunkCycles([
        {
          fileName: 'static/self-1111111111111111.js',
          imports: ['static/self-1111111111111111.js'],
          moduleIds: [],
        },
      ]),
    ).toHaveLength(1);

    // (b) Unexpected preload in index.html
    const badPreloadHtml =
      '<link rel="modulepreload" href="{{.BaseURL}}/static/WorkspaceShellHost-0000000000000005.js">';
    expect(verifyChunkIsolation(cleanGraph, badPreloadHtml)[0]).toContain(
      'unexpected modulepreload',
    );

    // (c) Pre-auth static closure (`index` or `App`) reaching the strings after sign-in
    const indexLeak = cleanGraph.map((node) =>
      node.fileName.startsWith('static/index-')
        ? { ...node, imports: [...node.imports, 'static/i18n-0000000000000006.js'] }
        : node,
    );
    expect(verifyChunkIsolation(indexLeak)[0]).toContain('pre-auth chunk "index"');

    const preAuthLeak = cleanGraph.map((node) =>
      node.fileName.startsWith('static/App-')
        ? { ...node, imports: [...node.imports, 'static/i18n-0000000000000006.js'] }
        : node,
    );
    expect(verifyChunkIsolation(preAuthLeak)[0]).toContain('pre-auth chunk "App"');

    // The R&R studio's words are the board's: the sign-in page reaches none of them.
    const rnrWords = 'static/i18n-rnr-0000000000000031.js';
    const rnrLeak = [
      ...cleanGraph.map((node) =>
        node.fileName.startsWith('static/SignInPage-')
          ? { ...node, imports: [...node.imports, rnrWords] }
          : node,
      ),
      { fileName: rnrWords, imports: [], moduleIds: [] },
    ];
    expect(verifyChunkIsolation(rnrLeak)).toContainEqual(
      expect.stringContaining('pre-auth chunk "SignInPage" statically imports forbidden chunk'),
    );

    // A page a mailed link opens is held to the same: it reaches no shell.
    const linkPageLeak = cleanGraph.map((node) =>
      node.fileName.startsWith('static/VerifyEmailApp-')
        ? { ...node, imports: ['static/WorkspaceShellHost-0000000000000005.js'] }
        : node,
    );
    expect(verifyChunkIsolation(linkPageLeak)).toContainEqual(
      expect.stringContaining('pre-auth chunk "VerifyEmailApp" statically imports forbidden chunk'),
    );

    // (e) Missing required pre-auth or host stems fail closed
    expect(
      verifyChunkIsolation(
        cleanGraph.filter((node) => !node.fileName.startsWith('static/SignInPage-')),
      )[0],
    ).toContain('missing expected pre-auth chunk stem "SignInPage"');
    expect(
      verifyChunkIsolation(
        cleanGraph.filter((node) => !node.fileName.startsWith('static/BoardPage-')),
      )[0],
    ).toContain('missing expected host chunk stem "BoardPage"');

    // (d) Lazy-split module leaking into BoardPage or WorkspaceShellHost static closure
    const lazyLeak = cleanGraph.map((node) =>
      node.fileName.startsWith('static/BoardPage-')
        ? {
            ...node,
            moduleIds: [
              ...node.moduleIds,
              '/repo/apps/web/src/lib/features/view-header/FilterEditor.svelte',
            ],
          }
        : node,
    );
    expect(verifyChunkIsolation(lazyLeak)[0]).toContain('FilterEditor.svelte');

    // (f) OperatorAdminHost, operator modules, and memory admin/org stubs must never leak into
    // pre-auth entries, WorkspaceShellHost, or BoardPage static closures.
    for (const mod of [
      '/repo/apps/web/src/app/OperatorAdminHost.svelte',
      '/repo/apps/web/src/lib/features/operator-admin/OperatorAdminPage.svelte',
      '/repo/apps/web/src/lib/features/operator-admin/SecretModulesForm.svelte',
      '/repo/apps/web/src/lib/features/operator-admin/operator-export.ts',
      '/repo/apps/web/src/lib/state/operator-admin.svelte.ts',
      '/repo/apps/web/src/lib/api/operator.ts',
      '/repo/apps/web/src/lib/state/memory/organizations.ts',
      '/repo/apps/web/src/lib/state/memory/operator.ts',
      '/repo/apps/web/src/lib/state/memory/secret-modules.ts',
    ]) {
      const preAuthModLeak = cleanGraph.map((node) =>
        node.fileName.startsWith('static/App-')
          ? { ...node, moduleIds: [...node.moduleIds, mod] }
          : node,
      );
      expect(verifyChunkIsolation(preAuthModLeak)[0]).toContain(path.posix.basename(mod));

      const shellModLeak = cleanGraph.map((node) =>
        node.fileName.startsWith('static/WorkspaceShellHost-')
          ? { ...node, moduleIds: [...node.moduleIds, mod] }
          : node,
      );
      expect(verifyChunkIsolation(shellModLeak)[0]).toContain(path.posix.basename(mod));

      const boardModLeak = cleanGraph.map((node) =>
        node.fileName.startsWith('static/BoardPage-')
          ? { ...node, moduleIds: [...node.moduleIds, mod] }
          : node,
      );
      expect(verifyChunkIsolation(boardModLeak)[0]).toContain(path.posix.basename(mod));
    }

    // (g) ImportDocumentDialog must remain lazy-split out of App, WorkspaceShellHost, BoardPage, and WikiPage.
    const importDialogMod = '/repo/apps/web/src/lib/features/wiki/ImportDocumentDialog.svelte';
    for (const prefix of [
      'static/App-',
      'static/WorkspaceShellHost-',
      'static/BoardPage-',
      'static/WikiPage-',
    ]) {
      const leaked = cleanGraph.map((node) =>
        node.fileName.startsWith(prefix)
          ? { ...node, moduleIds: [...node.moduleIds, importDialogMod] }
          : node,
      );
      expect(verifyChunkIsolation(leaked)[0]).toContain('ImportDocumentDialog.svelte');
    }

    // (g2) The spreadsheet import, dialog and mapping, stays out of App, WorkspaceShellHost
    // and BoardPage: a board's "…" loads it on first open.
    for (const mod of [
      '/repo/apps/web/src/lib/features/board-import/ImportSpreadsheetDialog.svelte',
      '/repo/apps/web/src/lib/features/board-import/spreadsheet-mapping.ts',
    ]) {
      for (const prefix of ['static/App-', 'static/WorkspaceShellHost-', 'static/BoardPage-']) {
        const leaked = cleanGraph.map((node) =>
          node.fileName.startsWith(prefix)
            ? { ...node, moduleIds: [...node.moduleIds, mod] }
            : node,
        );
        expect(verifyChunkIsolation(leaked)[0]).toContain(path.posix.basename(mod));
      }
    }

    // (g3) The citations' previews are fetched apart: out of the shell and the pages that
    // fetch them, the library's host out of every page.
    for (const mod of [
      '/repo/apps/web/src/app/CitationPreviews.svelte',
      '/repo/apps/web/src/lib/editor/citation-intent.ts',
      '/repo/apps/web/src/lib/features/library/CitationPreviewHost.svelte',
    ]) {
      for (const prefix of [
        'static/WorkspaceShellHost-',
        'static/WikiPage-',
        'static/BoardPage-',
      ]) {
        const leaked = cleanGraph.map((node) =>
          node.fileName.startsWith(prefix)
            ? { ...node, moduleIds: [...node.moduleIds, mod] }
            : node,
        );
        expect(verifyChunkIsolation(leaked)[0]).toContain(path.posix.basename(mod));
      }
    }

    // (h) FileVersionDiffDialog must remain lazy-split out of App, WorkspaceShellHost,
    // BoardPage, WikiPage, and FileViewer static closures.
    const diffDialogMod =
      '/repo/apps/web/src/lib/components/file-viewer/FileVersionDiffDialog.svelte';
    for (const prefix of [
      'static/App-',
      'static/WorkspaceShellHost-',
      'static/BoardPage-',
      'static/WikiPage-',
      'static/FileViewer-',
    ]) {
      const leaked = cleanGraph.map((node) =>
        node.fileName.startsWith(prefix)
          ? { ...node, moduleIds: [...node.moduleIds, diffDialogMod] }
          : node,
      );
      expect(verifyChunkIsolation(leaked)[0]).toContain('FileVersionDiffDialog.svelte');
    }
  });

  it('keeps the filing comparison studio out of the boot, pre-auth and shell closures, and all but its opener out of the pages', () => {
    const feature = '/repo/apps/web/src/lib/features/filing-compare/';
    const graph = (extra: Record<string, readonly string[]>): ChunkGraphNode[] =>
      ['index', 'App', 'WorkspaceShellHost', 'BoardPage', 'WikiPage', 'FileViewer'].map(
        (stem, at) => ({
          fileName: `static/${stem}-000000000000000${String(at)}.js`,
          imports: stem === 'BoardPage' ? ['static/shared-00000000000000aa.js'] : [],
          moduleIds: [`/repo/apps/web/src/app/${stem}.svelte`, ...(extra[stem] ?? [])],
        }),
      );
    const opener = [`${feature}FilingCompareHost.svelte`, `${feature}opener.svelte.ts`];
    expect(
      lazyFeatureLeaks(graph({ BoardPage: opener, WikiPage: opener, FileViewer: opener })),
    ).toEqual([]);

    for (const stem of ['index', 'App', 'WorkspaceShellHost']) {
      const leaks = lazyFeatureLeaks(graph({ [stem]: [`${feature}opener.svelte.ts`] }));
      expect(leaks).toHaveLength(1);
      expect(leaks[0]).toContain(`"${stem}" static closure leaks lazy feature module`);
    }
    for (const stem of ['BoardPage', 'WikiPage', 'FileViewer']) {
      const studio = `${feature}FilingCompareStudio.svelte`;
      expect(lazyFeatureLeaks(graph({ [stem]: [studio] }))[0]).toContain(
        'FilingCompareStudio.svelte',
      );
      const parser = `${feature}parse/read.ts`;
      expect(lazyFeatureLeaks(graph({ [stem]: [parser] }))[0]).toContain('parse/read.ts');
      // The opener's name in another folder of the feature is no opener.
      const nested = `${feature}report/opener.svelte.ts`;
      expect(lazyFeatureLeaks(graph({ [stem]: [nested] }))).toHaveLength(1);
    }

    // Through a chunk the page imports, and through `verifyChunkIsolation`.
    const shared: ChunkGraphNode = {
      fileName: 'static/shared-00000000000000aa.js',
      imports: [],
      moduleIds: [`${feature}compare/compare.ts`],
    };
    const leaks = verifyChunkIsolation([...graph({}), shared]).filter((problem) =>
      problem.includes('lazy feature'),
    );
    expect(leaks).toEqual([
      `"BoardPage" static closure leaks lazy feature module "src/lib/features/filing-compare/compare/compare.ts" via "static/shared-00000000000000aa.js"`,
    ]);
    // Windows paths count too.
    const windows = graph({
      App: ['C:\\repo\\apps\\web\\src\\lib\\features\\filing-compare\\words.ts'],
    });
    expect(lazyFeatureLeaks(windows)).toHaveLength(1);
  });

  it('keeps the board insights out of the boot, pre-auth and shell closures, and out of the board page that loads them', () => {
    const feature = 'src/lib/features/board-insights/';
    const stems = ['index', 'App', 'WorkspaceShellHost', 'BoardPage'];
    const chunkOf = (stem: string): string =>
      `static/${stem}-000000000000000${String(stems.indexOf(stem))}.js`;
    const graph = (extra: Record<string, readonly string[]>): ChunkGraphNode[] =>
      stems.map((stem) => ({
        fileName: chunkOf(stem),
        imports: [],
        moduleIds: [`/repo/apps/web/src/app/${stem}.svelte`, ...(extra[stem] ?? [])],
      }));
    expect(lazyFeatureLeaks(graph({}))).toEqual([]);
    for (const stem of stems) {
      for (const module of ['BoardInsightsDialog.svelte', 'insights-math.ts']) {
        expect(lazyFeatureLeaks(graph({ [stem]: [`/repo/apps/web/${feature}${module}`] }))).toEqual(
          [
            `"${stem}" static closure leaks lazy feature module "${feature}${module}" via "${chunkOf(stem)}"`,
          ],
        );
      }
    }
  });

  it('keeps the webhooks of an organization and their state out of the boot, pre-auth and shell closures, and out of the organization screen that opens them', () => {
    const feature = 'src/lib/features/organization/webhooks/';
    const stems = ['index', 'App', 'WorkspaceShellHost', 'OrgHost'];
    const chunkOf = (stem: string): string =>
      `static/${stem}-000000000000000${String(stems.indexOf(stem))}.js`;
    const graph = (extra: Record<string, readonly string[]>): ChunkGraphNode[] =>
      stems.map((stem) => ({
        fileName: chunkOf(stem),
        imports: [],
        moduleIds: [`/repo/apps/web/src/app/${stem}.svelte`, ...(extra[stem] ?? [])],
      }));
    // The memory backend's own module, in every pre-auth closure, is none of them.
    const memory = '/repo/apps/web/src/lib/state/memory/org-webhooks.ts';
    expect(lazyFeatureLeaks(graph({ App: [memory], index: [memory] }))).toEqual([]);
    for (const stem of stems) {
      const module = `/repo/apps/web/${feature}OrgWebhooks.svelte`;
      expect(lazyFeatureLeaks(graph({ [stem]: [module] }))).toEqual([
        `"${stem}" static closure leaks lazy feature module "${feature}OrgWebhooks.svelte" via "${chunkOf(stem)}"`,
      ]);
      // Their state, outside the folder, a value of which would come with it.
      const state = '/repo/apps/web/src/lib/state/org-webhooks.ts';
      expect(lazyFeatureLeaks(graph({ [stem]: [state] }))).toEqual([
        `"${stem}" closure leaks lazy feature module "src/lib/state/org-webhooks.ts" via "${chunkOf(stem)}"`,
      ]);
    }
    // A chunk imported on demand that holds the state: a pre-auth entry names it to
    // preload (the memory backend's organizations, a value imported), the screen
    // that opens the webhooks loads it with them.
    const onDemand: ChunkGraphNode = {
      fileName: 'static/organizations-00000000000000bb.js',
      imports: [],
      moduleIds: ['/repo/apps/web/src/lib/state/org-webhooks.ts'],
    };
    const importing = (stem: string): ChunkGraphNode[] => [
      ...graph({}).map((chunk) =>
        chunk.fileName === chunkOf(stem)
          ? { ...chunk, dynamicImports: [onDemand.fileName] }
          : chunk,
      ),
      onDemand,
    ];
    expect(lazyFeatureLeaks(importing('App'))).toEqual([
      `"App" closure leaks lazy feature module "src/lib/state/org-webhooks.ts" via "${onDemand.fileName}"`,
    ]);
    expect(lazyFeatureLeaks(importing('OrgHost'))).toEqual([]);
  });

  it('fails closeBundle via this.error when dist/index.html cannot be read instead of silently skipping preload verification', async () => {
    const cache = path.join(WEB_ROOT, 'node_modules/.cache');
    mkdirSync(cache, { recursive: true });
    const emptyOutDir = mkdtempSync(path.join(cache, 'chunk-isolation-missing-html-'));
    try {
      const plugin = checkChunkIsolation();
      const generate =
        typeof plugin.generateBundle === 'function'
          ? plugin.generateBundle
          : plugin.generateBundle?.handler;
      const close =
        typeof plugin.closeBundle === 'function' ? plugin.closeBundle : plugin.closeBundle?.handler;
      if (!generate || !close) throw new Error('expected generateBundle and closeBundle hooks');
      const errors: string[] = [];
      const ctx = {
        environment: { config: { root: emptyOutDir, build: { outDir: 'dist' } } },
        error(message: string): never {
          errors.push(message);
          throw new Error(message);
        },
      };
      const bundle = {
        'static/index-0000000000000001.js': {
          type: 'chunk' as const,
          fileName: 'static/index-0000000000000001.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/app/main.ts'],
        },
        'static/App-0000000000000002.js': {
          type: 'chunk' as const,
          fileName: 'static/App-0000000000000002.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/app/App.svelte'],
        },
        'static/SignInPage-0000000000000003.js': {
          type: 'chunk' as const,
          fileName: 'static/SignInPage-0000000000000003.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/app/SignInPage.svelte'],
        },
        'static/InvitePage-0000000000000004.js': {
          type: 'chunk' as const,
          fileName: 'static/InvitePage-0000000000000004.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/app/InvitePage.svelte'],
        },
        'static/AccountLeaving-0000000000000005.js': {
          type: 'chunk' as const,
          fileName: 'static/AccountLeaving-0000000000000005.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/app/AccountLeaving.svelte'],
        },
        'static/WorkspaceShellHost-0000000000000006.js': {
          type: 'chunk' as const,
          fileName: 'static/WorkspaceShellHost-0000000000000006.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/app/WorkspaceShellHost.svelte'],
        },
        'static/BoardPage-0000000000000007.js': {
          type: 'chunk' as const,
          fileName: 'static/BoardPage-0000000000000007.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/app/BoardPage.svelte'],
        },
        'static/WikiPage-0000000000000008.js': {
          type: 'chunk' as const,
          fileName: 'static/WikiPage-0000000000000008.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/app/WikiPage.svelte'],
        },
        'static/FileViewer-0000000000000009.js': {
          type: 'chunk' as const,
          fileName: 'static/FileViewer-0000000000000009.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/lib/components/file-viewer/FileViewer.svelte'],
        },
        ...linkPageBundle(0x20),
      };
      await generate.call(ctx as never, {} as never, bundle as never, false);
      await expect(close.call(ctx as never)).rejects.toThrow(/could not read .*index\.html/);
      expect(errors).toHaveLength(1);
    } finally {
      rmSync(emptyOutDir, { recursive: true, force: true });
    }
  });

  it('clears cached chunks on generateBundle failure so closeBundle does not mask leak errors with ENOENT', async () => {
    const cache = path.join(WEB_ROOT, 'node_modules/.cache');
    mkdirSync(cache, { recursive: true });
    const emptyOutDir = mkdtempSync(path.join(cache, 'chunk-isolation-mask-'));
    try {
      const plugin = checkChunkIsolation();
      const generate =
        typeof plugin.generateBundle === 'function'
          ? plugin.generateBundle
          : plugin.generateBundle?.handler;
      const close =
        typeof plugin.closeBundle === 'function' ? plugin.closeBundle : plugin.closeBundle?.handler;
      if (!generate || !close) throw new Error('expected generateBundle and closeBundle hooks');
      const errors: string[] = [];
      const ctx = {
        environment: { config: { root: emptyOutDir, build: { outDir: 'dist' } } },
        error(message: string): never {
          errors.push(message);
          throw new Error(message);
        },
      };
      const leakingBundle = {
        'static/index-0000000000000001.js': {
          type: 'chunk' as const,
          fileName: 'static/index-0000000000000001.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/app/main.ts'],
        },
        'static/App-0000000000000002.js': {
          type: 'chunk' as const,
          fileName: 'static/App-0000000000000002.js',
          imports: [],
          moduleIds: [
            '/repo/apps/web/src/app/App.svelte',
            '/repo/apps/web/src/lib/state/memory/organizations.ts',
          ],
        },
        'static/SignInPage-0000000000000003.js': {
          type: 'chunk' as const,
          fileName: 'static/SignInPage-0000000000000003.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/app/SignInPage.svelte'],
        },
        'static/InvitePage-0000000000000004.js': {
          type: 'chunk' as const,
          fileName: 'static/InvitePage-0000000000000004.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/app/InvitePage.svelte'],
        },
        'static/AccountLeaving-0000000000000005.js': {
          type: 'chunk' as const,
          fileName: 'static/AccountLeaving-0000000000000005.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/app/AccountLeaving.svelte'],
        },
        'static/WorkspaceShellHost-0000000000000006.js': {
          type: 'chunk' as const,
          fileName: 'static/WorkspaceShellHost-0000000000000006.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/app/WorkspaceShellHost.svelte'],
        },
        'static/BoardPage-0000000000000007.js': {
          type: 'chunk' as const,
          fileName: 'static/BoardPage-0000000000000007.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/app/BoardPage.svelte'],
        },
        'static/WikiPage-0000000000000008.js': {
          type: 'chunk' as const,
          fileName: 'static/WikiPage-0000000000000008.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/app/WikiPage.svelte'],
        },
        'static/FileViewer-0000000000000009.js': {
          type: 'chunk' as const,
          fileName: 'static/FileViewer-0000000000000009.js',
          imports: [],
          moduleIds: ['/repo/apps/web/src/lib/components/file-viewer/FileViewer.svelte'],
        },
        ...linkPageBundle(0x20),
      };
      expect(() => generate.call(ctx as never, {} as never, leakingBundle as never, false)).toThrow(
        /organizations\.ts/,
      );
      // Rolldown may invoke closeBundle() with no error argument before dist/index.html exists.
      await expect(close.call(ctx as never)).resolves.toBeUndefined();
      expect(errors).toHaveLength(1);
    } finally {
      rmSync(emptyOutDir, { recursive: true, force: true });
    }
  });
});
