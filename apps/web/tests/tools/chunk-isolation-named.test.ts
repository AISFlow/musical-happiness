/**
 * A lazy feature in what an entry before sign-in names to preload: the chunks it lists
 * for what it imports on demand (tools/build/chunk-isolation.ts). The memory backend is
 * such an import, and a value it takes from a feature's folder is named by every entry.
 */
import { describe, expect, it } from 'vitest';

import { lazyFeatureLeaks, type ChunkGraphNode } from '../../tools/build/chunk-isolation.ts';
import { LAZY_FEATURES } from '../../tools/build/chunk-isolation-rules.ts';

const file = (stem: string): string => `static/${stem}-0000000000000000.js`;

const chunk = (stem: string, more: Partial<ChunkGraphNode> = {}): ChunkGraphNode => ({
  fileName: file(stem),
  imports: [],
  moduleIds: [`/repo/apps/web/src/app/${stem}.svelte`],
  ...more,
});

describe('what an entry before sign-in names to preload', () => {
  it('holds no module of any lazy feature folder, however the backend it imports on demand came by it', () => {
    for (const { directory } of LAZY_FEATURES) {
      const module = `${directory}anything.ts`;
      // The backend imports a value from the feature: it is in a chunk the backend imports.
      const graph = [
        chunk('App', { dynamicImports: [file('backend')] }),
        chunk('backend', { imports: [file('shared')] }),
        chunk('shared', { moduleIds: [`/repo/apps/web/${module}`] }),
      ];
      expect(lazyFeatureLeaks(graph)).toEqual([
        `"App" closure leaks lazy feature module "${module}" via "${file('shared')}"`,
      ]);
      // Two steps on demand is nobody's list: the page that opens the feature imports it so.
      const opened = [
        chunk('App', { dynamicImports: [file('backend')] }),
        chunk('backend', { dynamicImports: [file('shared')] }),
        chunk('shared', { moduleIds: [`/repo/apps/web/${module}`] }),
      ];
      expect(lazyFeatureLeaks(opened)).toEqual([]);
    }
  });

  it('is told apart from what the entry holds itself', () => {
    const directory = LAZY_FEATURES[0]?.directory ?? '';
    const held = [chunk('App', { moduleIds: [`/repo/apps/web/${directory}anything.ts`] })];
    expect(lazyFeatureLeaks(held)).toEqual([
      `"App" static closure leaks lazy feature module "${directory}anything.ts" via "${file('App')}"`,
    ]);
  });

  it('is asked of the entries before sign-in alone: a page names what it opens', () => {
    const directory = LAZY_FEATURES[0]?.directory ?? '';
    const graph = [
      chunk('BoardPage', { dynamicImports: [file('studio')] }),
      chunk('studio', { moduleIds: [`/repo/apps/web/${directory}anything.ts`] }),
    ];
    expect(lazyFeatureLeaks(graph)).toEqual([]);
  });
});
