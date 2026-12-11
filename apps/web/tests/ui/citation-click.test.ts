/**
 * A citation drawn as a button (editor/citation-keys.ts) is one for a click too, which
 * is how assistive technology presses a button: a click wakes the previews and opens
 * its preview, as Enter does, but the end of a drag that selected text does not. The
 * citation whose preview is open says so (`aria-expanded`, `aria-controls`) until it
 * closes. On a narrow touch screen, where no preview opens, no citation is a button.
 */
import { Editor } from '@tiptap/core';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import CitationPreviews from '../../src/app/CitationPreviews.svelte';
import { Router } from '../../src/app/router.svelte.ts';

import { NARROW_TOUCH, previewsHere, watchCitationIntent } from '$lib/editor/citation-intent.ts';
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
  document.getSelection()?.removeAllRanges();
});

/** The citation drawn as a button of a body only read that cites `[@kim2026]`. */
function citation(): HTMLElement {
  const element = document.createElement('div');
  document.body.append(element);
  const editor = new Editor({
    element,
    injectCSS: false,
    editable: false,
    extensions: bodyExtensions(),
    content: doc(paragraph(text('As shown [@kim2026] here.'))),
  });
  editors.push(editor);
  const button = editor.view.dom.querySelector<HTMLElement>(`[${CITATION_ATTRIBUTE}]`);
  if (!button) throw new Error('no citation drawn');
  return button;
}

describe('a click on a citation drawn as a button', () => {
  it('wakes the previews with that citation, but the end of a drag does not', async () => {
    const button = citation();
    const wake = vi.fn();
    const stop = watchCitationIntent(document.body, wake);
    const selection = document.getSelection();
    selection?.selectAllChildren(button);
    await fireEvent.click(button);
    expect(wake).not.toHaveBeenCalled();
    selection?.removeAllRanges();
    await fireEvent.click(button);
    expect(wake).toHaveBeenCalledWith(undefined, button);
    stop();
  });

  it('opens its preview, which the citation says is open until it closes', async () => {
    const button = citation();
    const made = setup();
    const workspaces = await made.backend.workspaces();
    const shared = workspaces.find((one) => one.kind !== 'personal');
    if (!shared) throw new Error('no shared workspace');
    await made.workspace.load(shared.id);
    const api = { resolveCitekeys: () => Promise.resolve({ citations: [] }) };
    render(CitationPreviewHost, {
      props: {
        workspace: made.workspace,
        loadApi: () => Promise.resolve(api as unknown as LibraryApi),
        onOpenLibrary: vi.fn(),
      },
    });
    expect(button.getAttribute('aria-expanded')).toBe('false');

    await fireEvent.click(button);
    const preview = await screen.findByTestId('citation-preview');
    expect(button.getAttribute('aria-expanded')).toBe('true');
    expect(button.getAttribute('aria-controls')).toBe(preview.id);

    await fireEvent.keyDown(document.activeElement ?? document.body, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByTestId('citation-preview')).toBeNull();
    });
    expect(button.getAttribute('aria-expanded')).toBe('false');
    expect(button.hasAttribute('aria-controls')).toBe(false);
  });
});

describe('the previews on a narrow touch screen', () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  /** Whether the previews, set on a screen `touch` says, draw citations as buttons. */
  async function buttonsDrawn(touch: boolean): Promise<boolean> {
    vi.spyOn(window, 'matchMedia').mockImplementation(
      (query: string) =>
        ({
          matches: touch && query.includes('hover: none') && query.includes('max-width'),
          media: query,
          addEventListener: vi.fn(),
          removeEventListener: vi.fn(),
        }) as unknown as MediaQueryList,
    );
    const made = setup();
    Object.assign(made.backend, { library: () => Promise.resolve({} as LibraryApi) });
    render(CitationPreviews, { props: { workspace: made.workspace, router: new Router('') } });
    await tick();
    const drawn = document.documentElement.hasAttribute(PREVIEWS_ATTRIBUTE);
    cleanup();
    return drawn;
  }

  it('draw no citation as a button, where no preview would open', async () => {
    document.documentElement.removeAttribute(PREVIEWS_ATTRIBUTE);
    expect(await buttonsDrawn(false)).toBe(true);
    expect(await buttonsDrawn(true)).toBe(false);
  });

  it('are told by the one query of the screen that the shell draws the buttons by', async () => {
    const asked: string[] = [];
    vi.spyOn(window, 'matchMedia').mockImplementation((query: string) => {
      asked.push(query);
      return {
        matches: false,
        media: query,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      } as unknown as MediaQueryList;
    });
    previewsHere(window);
    const ofPreviews = asked.splice(0);
    const made = setup();
    Object.assign(made.backend, { library: () => Promise.resolve({} as LibraryApi) });
    render(CitationPreviews, { props: { workspace: made.workspace, router: new Router('') } });
    await tick();
    expect(ofPreviews).toEqual([NARROW_TOUCH]);
    expect(asked).toContain(NARROW_TOUCH);
  });
});
