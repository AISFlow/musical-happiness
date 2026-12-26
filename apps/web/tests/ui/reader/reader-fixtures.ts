/** An article of the reader and its screen, for the tests of its keys and its races. */
import { render, screen } from '@testing-library/svelte';
import { vi } from 'vitest';

import type { ReaderApi, ReaderItem } from '$lib/state/reader-types.ts';

import ReaderScreenHarness from './ReaderScreenHarness.svelte';

/** Shows the screen, which goes where it asks to; `go` is a link of the page followed. */
export async function showReader(api: ReaderApi, itemId: string | undefined) {
  Element.prototype.scrollIntoView = vi.fn();
  let go: (id: string | undefined) => void = () => undefined;
  const onOpen = vi.fn((id: string | undefined) => {
    go(id);
  });
  render(ReaderScreenHarness, {
    reader: () => Promise.resolve(api),
    itemId,
    opens: (open: typeof go) => {
      go = open;
    },
    onOpen,
  });
  await screen.findAllByTestId('reader-card');
  if (itemId) await screen.findByTestId('reader-article');
  return { onOpen, go };
}

export function item(id: string, change: Partial<ReaderItem> = {}): ReaderItem {
  return {
    id,
    workspaceId: 'ws',
    feedId: null,
    savedBy: 'u',
    sourceKind: 'clip',
    url: `https://example.com/${id}`,
    canonicalUrl: `https://example.com/${id}`,
    title: `Title ${id}`,
    siteName: '',
    author: '',
    excerpt: '',
    readingMinutes: 1,
    publishedAt: null,
    isRead: true,
    isStarred: false,
    isArchived: false,
    tags: [],
    highlightCount: 0,
    createdAt: 1,
    updatedAt: 1,
    ...change,
  };
}
