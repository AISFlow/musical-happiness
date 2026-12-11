/**
 * The host of the previews of inline citations (CitationPreviewHost.svelte): a resize of
 * the window closes the preview open, whose place it no longer knows; and what it read
 * is kept for a while to be shown again without asking, at most 64 answers, the oldest
 * dropped first.
 */
import { Editor } from '@tiptap/core';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { CITATION_ATTRIBUTE, PREVIEWS_ATTRIBUTE } from '$lib/editor/citations.ts';
import { bodyExtensions } from '$lib/editor/extensions.ts';
import CitationPreviewHost from '$lib/features/library/CitationPreviewHost.svelte';
import type { LibraryApi } from '$lib/state/library-types.ts';

import { doc, paragraph, text } from '../support/body-docs.ts';
import { setup } from '../state/support.ts';

// A preview is placed by the size of its citation's text: jsdom has none.
Range.prototype.getBoundingClientRect = function getBoundingClientRect() {
  return new DOMRect();
};

let editors: Editor[] = [];

beforeEach(() => {
  document.documentElement.setAttribute(PREVIEWS_ATTRIBUTE, '');
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe = vi.fn();
      unobserve = vi.fn();
      disconnect = vi.fn();
    },
  );
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  for (const each of editors) each.destroy();
  editors = [];
  document.body.replaceChildren();
  document.documentElement.removeAttribute(PREVIEWS_ATTRIBUTE);
});

/** The citations, drawn as buttons, of a body only read that cites each of `keys` once. */
function citations(keys: readonly string[]): HTMLElement[] {
  const element = document.createElement('div');
  document.body.append(element);
  const editor = new Editor({
    element,
    injectCSS: false,
    editable: false,
    extensions: bodyExtensions(),
    content: doc(...keys.map((key) => paragraph(text(`See [@${key}].`)))),
  });
  editors.push(editor);
  return Array.from(editor.view.dom.querySelectorAll<HTMLElement>(`[${CITATION_ATTRIBUTE}]`));
}

/** The host drawn over a shared workspace, and how many times it asked for keys. */
async function host(): Promise<{ asked: () => number }> {
  const made = setup();
  const shared = (await made.backend.workspaces()).find((one) => one.kind !== 'personal');
  if (!shared) throw new Error('no shared workspace');
  await made.workspace.load(shared.id);
  const resolveCitekeys = vi.fn((_: string, keys: readonly string[]) =>
    Promise.resolve({ citations: keys.map((key) => ({ key, item: null })) }),
  );
  const api = { resolveCitekeys };
  render(CitationPreviewHost, {
    props: {
      workspace: made.workspace,
      loadApi: () => Promise.resolve(api as unknown as LibraryApi),
      onOpenLibrary: vi.fn(),
    },
  });
  return { asked: () => resolveCitekeys.mock.calls.length };
}

/** Opens the preview of `citation`, and waits until it shows what its key names. */
async function opened(citation: HTMLElement, key: string): Promise<void> {
  await fireEvent.click(citation);
  await waitFor(() => {
    expect(screen.getByTestId('citation-preview-key').textContent).toContain(`@${key}`);
    expect(screen.queryByRole('status')).toBeNull();
  });
}

describe('the host of the previews', () => {
  it('closes the preview open when the window is resized', async () => {
    const [citation] = citations(['kim2026']);
    if (!citation) throw new Error('no citation');
    await host();
    await opened(citation, 'kim2026');
    await fireEvent(window, new Event('resize'));
    await waitFor(() => {
      expect(screen.queryByTestId('citation-preview')).toBeNull();
    });
  });

  it('keeps at most 64 answers, and reads again the oldest past them', async () => {
    const keys = Array.from({ length: 65 }, (_, at) => `key${String(at)}`);
    const drawn = citations(keys);
    const { asked } = await host();
    for (const [at, key] of keys.entries()) {
      const citation = drawn[at];
      if (!citation) throw new Error(`no citation of ${key}`);
      await opened(citation, key);
    }
    expect(asked()).toBe(65);
    // The newest is kept: shown again without asking, once its preview was closed.
    const [first] = drawn;
    const last = drawn.at(-1);
    if (!first || !last) throw new Error('no citations');
    await fireEvent(window, new Event('resize'));
    await waitFor(() => {
      expect(screen.queryByTestId('citation-preview')).toBeNull();
    });
    await opened(last, 'key64');
    expect(asked()).toBe(65);
    // The oldest was dropped for it: read again.
    await opened(first, 'key0');
    expect(asked()).toBe(66);
  }, 30_000);
});
