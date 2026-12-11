/**
 * The heavy features each stay in chunks of their own: none of their modules leaks
 * statically into the pre-auth pages, the shell or the pages that only open them.
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import {
  chunkStem,
  verifyChunkIsolation,
  type ChunkGraphNode,
} from '../../tools/build/chunk-isolation.ts';

import { linkPageChunks, WEB_ROOT } from './link-pages.ts';

describe('the heavy features of the bundle', () => {
  it('rejects any static leak of maplibre-gl, pmtiles, vector-map, or BoardMapView into pre-auth, Kanban, BoardPage, or WikiPage', () => {
    const baseChunks: ChunkGraphNode[] = [
      {
        fileName: 'static/index-0000000000000001.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/app/main.ts'],
      },
      {
        fileName: 'static/App-0000000000000002.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/app/App.svelte'],
      },
      {
        fileName: 'static/SignInPage-0000000000000003.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/app/SignInPage.svelte'],
      },
      {
        fileName: 'static/InvitePage-0000000000000004.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/app/InvitePage.svelte'],
      },
      {
        fileName: 'static/AccountLeaving-0000000000000005.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/app/AccountLeaving.svelte'],
      },
      {
        fileName: 'static/WorkspaceShellHost-0000000000000006.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/app/WorkspaceShellHost.svelte'],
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
        fileName: 'static/FileViewer-0000000000000009.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/lib/components/file-viewer/FileViewer.svelte'],
      },
      {
        fileName: 'static/Kanban-000000000000000a.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/lib/features/views/kanban/Kanban.svelte'],
      },
      ...linkPageChunks(0x20),
    ];
    expect(verifyChunkIsolation(baseChunks)).toEqual([]);

    const mutations: readonly [string, string][] = [
      [
        'SignInPage',
        '/repo/apps/web/node_modules/.pnpm/maplibre-gl@6.21.0/node_modules/maplibre-gl/dist/maplibre-gl.mjs',
      ],
      [
        'Kanban',
        '/repo/apps/web/node_modules/.pnpm/pmtiles@4.5.0/node_modules/pmtiles/dist/esm/index.js',
      ],
      ['WikiPage', '/repo/apps/web/src/lib/components/vector-map/VectorMap.svelte'],
      ['BoardPage', '/repo/apps/web/src/lib/features/views/map/BoardMapView.svelte'],
      ['BoardPage', '/repo/apps/web/src/lib/features/card/CardLocationMap.svelte'],
    ];
    for (const [hostStem, leakedModule] of mutations) {
      const mutated = baseChunks.map((chunk) =>
        chunkStem(chunk.fileName) === hostStem
          ? { ...chunk, moduleIds: [...chunk.moduleIds, leakedModule] }
          : chunk,
      );
      const problems = verifyChunkIsolation(mutated);
      expect(problems.length, `${hostStem} leaking ${leakedModule}`).toBeGreaterThan(0);
      expect(problems.some((p) => p.includes(hostStem))).toBe(true);
    }
  });

  function isolationBaseChunks(): ChunkGraphNode[] {
    return [
      {
        fileName: 'static/index-0000000000000001.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/app/main.ts'],
      },
      {
        fileName: 'static/App-0000000000000002.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/app/App.svelte'],
      },
      {
        fileName: 'static/SignInPage-0000000000000003.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/app/SignInPage.svelte'],
      },
      {
        fileName: 'static/InvitePage-0000000000000004.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/app/InvitePage.svelte'],
      },
      {
        fileName: 'static/AccountLeaving-0000000000000005.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/app/AccountLeaving.svelte'],
      },
      {
        fileName: 'static/WorkspaceShellHost-0000000000000006.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/app/WorkspaceShellHost.svelte'],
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
        fileName: 'static/FileViewer-0000000000000009.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/lib/components/file-viewer/FileViewer.svelte'],
      },
      {
        fileName: 'static/Kanban-000000000000000a.js',
        imports: [],
        moduleIds: ['/repo/apps/web/src/lib/features/views/kanban/Kanban.svelte'],
      },
      ...linkPageChunks(0x20),
    ];
  }

  it('rejects any static leak of rhwp-studio, @rhwp/core, editor-frame, FileEditor, editing, or rhwp-host into pre-auth, shell, BoardPage, WikiPage, or FileViewer', () => {
    const baseChunks = isolationBaseChunks();
    expect(verifyChunkIsolation(baseChunks)).toEqual([]);

    const mutations: readonly [string, string][] = [
      ['SignInPage', '/repo/apps/web/src/lib/components/file-viewer/FileEditor.svelte'],
      ['App', '/repo/apps/web/src/lib/file-viewer/rhwp-host.ts'],
      ['WorkspaceShellHost', '/repo/apps/web/src/lib/file-viewer/editing.svelte.ts'],
      ['BoardPage', '/repo/apps/web/src/editor-frame/main.ts'],
      ['WikiPage', '/repo/vendor/rhwp-studio/upstream/rhwp-studio/src/main.ts'],
      [
        'FileViewer',
        '/repo/apps/web/node_modules/@fvoci/rhwp-studio/upstream/rhwp-studio/src/main.ts',
      ],
      ['FileViewer', '/repo/apps/web/node_modules/@rhwp/core/pkg/rhwp.js'],
      ['FileViewer', '/repo/apps/web/src/lib/file-viewer/rhwp-host.ts'],
      ['Kanban', '/repo/apps/web/node_modules/@rhwp/core/pkg/rhwp.js'],
    ];
    for (const [hostStem, leakedModule] of mutations) {
      const mutated = baseChunks.map((chunk) =>
        chunkStem(chunk.fileName) === hostStem
          ? { ...chunk, moduleIds: [...chunk.moduleIds, leakedModule] }
          : chunk,
      );
      const problems = verifyChunkIsolation(mutated);
      expect(problems.length, `${hostStem} leaking ${leakedModule}`).toBeGreaterThan(0);
      expect(problems.some((p) => p.includes(hostStem))).toBe(true);
    }
  });

  it('rejects any static leak of katex or FSRS modules into pre-auth, shell, BoardPage, WikiPage, or FileViewer', () => {
    const baseChunks = isolationBaseChunks();
    expect(verifyChunkIsolation(baseChunks)).toEqual([]);

    const mutations: readonly [string, string][] = [
      [
        'SignInPage',
        '/repo/apps/web/node_modules/.pnpm/katex@0.19.1/node_modules/katex/dist/katex.mjs',
      ],
      [
        'BoardPage',
        '/repo/apps/web/node_modules/.pnpm/katex@0.19.1/node_modules/katex/dist/katex.mjs',
      ],
      [
        'WikiPage',
        '/repo/apps/web/node_modules/.pnpm/katex@0.19.1/node_modules/katex/dist/katex.mjs',
      ],
      ['WorkspaceShellHost', '/repo/apps/web/src/lib/features/fsrs/FsrsDeckPanel.svelte'],
      ['BoardPage', '/repo/apps/web/src/lib/api/fsrs.ts'],
      ['WikiPage', '/repo/apps/web/src/lib/state/fsrs.svelte.ts'],
      ['FileViewer', '/repo/apps/web/src/lib/state/memory/fsrs.ts'],
    ];
    for (const [hostStem, leakedModule] of mutations) {
      const mutated = baseChunks.map((chunk) =>
        chunkStem(chunk.fileName) === hostStem
          ? { ...chunk, moduleIds: [...chunk.moduleIds, leakedModule] }
          : chunk,
      );
      const problems = verifyChunkIsolation(mutated);
      expect(problems.length, `${hostStem} leaking ${leakedModule}`).toBeGreaterThan(0);
      expect(problems.some((p) => p.includes(hostStem))).toBe(true);
    }
  });

  it('rejects any static leak of routines modules into pre-auth, shell, BoardPage, WikiPage, or FileViewer', () => {
    const baseChunks = isolationBaseChunks();
    expect(verifyChunkIsolation(baseChunks)).toEqual([]);

    const mutations: readonly [string, string][] = [
      ['SignInPage', '/repo/apps/web/src/lib/features/routines/RoutinesScreen.svelte'],
      ['WorkspaceShellHost', '/repo/apps/web/src/lib/features/routines/TodayRoutinesStrip.svelte'],
      ['BoardPage', '/repo/apps/web/src/lib/api/routines.ts'],
      ['WikiPage', '/repo/apps/web/src/lib/features/routines/GrassHeatmap.svelte'],
      ['FileViewer', '/repo/apps/web/src/lib/state/memory/routines.ts'],
    ];
    for (const [hostStem, leakedModule] of mutations) {
      const mutated = baseChunks.map((chunk) =>
        chunkStem(chunk.fileName) === hostStem
          ? { ...chunk, moduleIds: [...chunk.moduleIds, leakedModule] }
          : chunk,
      );
      const problems = verifyChunkIsolation(mutated);
      expect(problems.length, `${hostStem} leaking ${leakedModule}`).toBeGreaterThan(0);
      expect(problems.some((p) => p.includes(hostStem))).toBe(true);
    }
  });

  it('keeps secret accounting route, nav label, and module code out of boot, pre-auth, and shell (P2-7)', () => {
    const baseChunks = isolationBaseChunks();
    expect(verifyChunkIsolation(baseChunks)).toEqual([]);

    for (const [hostStem, leakedModule] of [
      ['SignInPage', '/repo/apps/web/src/app/AccountingNavButton.svelte'],
      ['WorkspaceShellHost', '/repo/apps/web/src/app/AccountingNavButton.svelte'],
      ['BoardPage', '/repo/apps/web/src/app/AccountingDataPage.svelte'],
      ['WorkspaceShellHost', '/repo/apps/web/src/lib/api/accounting-data.ts'],
    ] as const) {
      const mutated = baseChunks.map((chunk) =>
        chunkStem(chunk.fileName) === hostStem
          ? { ...chunk, moduleIds: [...chunk.moduleIds, leakedModule] }
          : chunk,
      );
      const problems = verifyChunkIsolation(mutated);
      expect(problems.length, `${hostStem} leaking ${leakedModule}`).toBeGreaterThan(0);
      expect(problems.some((p) => p.includes(hostStem))).toBe(true);
    }

    // Neither the router nor the sidebar may statically mention the secret route slug or button label.
    for (const relFile of [
      'src/app/route-path.ts',
      'src/app/course-route.ts',
      'src/app/token-route.ts',
      'src/app/workspace-route.ts',
      'src/lib/features/shell/Sidebar.svelte',
      'src/lib/features/shell/SidebarPages.svelte',
      'src/lib/features/shell/AppShell.svelte',
      'src/lib/editor/citation-intent.ts',
    ]) {
      const source = readFileSync(path.join(WEB_ROOT, relFile), 'utf8');
      expect(source, relFile).not.toContain('accounting-data');
      expect(source, relFile).not.toContain('open-accounting-data');
      expect(source, relFile).not.toContain('sidebar_accounting_data');
    }
  });

  it('rejects any static leak of the goals feature into pre-auth, shell, BoardPage, WikiPage, or FileViewer', () => {
    const baseChunks = isolationBaseChunks();
    expect(verifyChunkIsolation(baseChunks)).toEqual([]);
    const mutations: readonly [string, string][] = [
      ['SignInPage', '/repo/apps/web/src/lib/features/goals/GoalCard.svelte'],
      ['WorkspaceShellHost', '/repo/apps/web/src/lib/features/goals/GoalsWorkspace.svelte'],
      ['BoardPage', '/repo/apps/web/src/lib/api/goals.ts'],
      ['WikiPage', '/repo/apps/web/src/lib/state/goals.svelte.ts'],
      ['FileViewer', '/repo/apps/web/src/lib/features/goals/GoalSparkline.svelte'],
    ];
    for (const [hostStem, leakedModule] of mutations) {
      const mutated = baseChunks.map((chunk) =>
        chunkStem(chunk.fileName) === hostStem
          ? { ...chunk, moduleIds: [...chunk.moduleIds, leakedModule] }
          : chunk,
      );
      const problems = verifyChunkIsolation(mutated);
      expect(problems.length, `${hostStem} leaking ${leakedModule}`).toBeGreaterThan(0);
      expect(problems.some((p) => p.includes(hostStem))).toBe(true);
    }
  });
});
