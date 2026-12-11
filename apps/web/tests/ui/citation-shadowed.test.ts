/**
 * A citation whose key names a paper shared in the workspace, where the reader's own
 * private paper has the key too: the preview tells its owner so, and what they can do
 * to cite theirs. No route edits a key, so the advice is to share it, which gives it a
 * key of its own there (store/paper/citekeys.rs).
 */
import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import CitationPreviewPopover from '$lib/features/library/CitationPreviewPopover.svelte';
import type { LibraryItemView } from '$lib/state/library-types.ts';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const paper = (itemKey: string, title: string, mine: boolean): LibraryItemView => ({
  ownerId: mine ? 'bob' : 'alice',
  libraryId: 'library',
  itemKey,
  visibility: mine ? 'owner' : 'workspace',
  isOwner: mine,
  canOpenFile: false,
  title,
  citekey: 'kim2026deep',
  pageCount: 0,
  ingestStatus: 'done',
  backlinkCount: 0,
  createdAt: 0,
  updatedAt: 0,
});

describe('a citation whose key names a shared paper over the reader’s own', () => {
  it('tells the reader to share theirs to cite it, an action there is', () => {
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe = vi.fn();
        unobserve = vi.fn();
        disconnect = vi.fn();
      },
    );
    render(CitationPreviewPopover, {
      props: {
        rect: new DOMRect(),
        within: document.body,
        id: 'citation-preview',
        status: 'ready',
        cited: [
          {
            key: 'kim2026deep',
            item: paper('SHARED23', 'Shared paper', false),
            shadowedOwn: paper('OWN23456', 'My draft', true),
          },
        ],
        onOpen: vi.fn(),
        onEnter: vi.fn(),
        onLeave: vi.fn(),
        onFocusOut: vi.fn(),
      },
    });
    const told = screen.getByTestId('citation-preview-shadowed').textContent;
    expect(told).toContain('“My draft”');
    expect(told).toContain('share it into this workspace');
    expect(told).not.toContain('another key in the library');
  });
});
