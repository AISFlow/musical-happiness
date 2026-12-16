/**
 * Lazy-chunk invariants for `MarkdownSourceEditor`:
 * - When focus moves to another control while the Markdown source chunk is still
 *   downloading, finishing the load does not steal focus away from that control.
 * - When focus stays on the activating control, finishing the load focuses the
 *   Markdown textarea as expected.
 * - Chunk-load failures run `loadModule` recovery (`staleBuild.check`), surface
 *   an inline editor alert with a Retry action, and recover cleanly once loaded.
 */
import { Editor } from '@tiptap/core';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';

import { bodyExtensions } from '$lib/editor/extensions.ts';

beforeAll(async () => {
  await import('$lib/features/card/MarkdownSourceEditor.svelte');
}, 30_000);

interface Deferred {
  promise: Promise<void>;
  resolve: () => void;
}

function deferred(): Deferred {
  let resolve!: () => void;
  const promise = new Promise<void>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

const editors: Editor[] = [];
let unmountActive: (() => void) | undefined;

function createEditor(): Editor {
  const made = new Editor({
    element: document.createElement('div'),
    extensions: bodyExtensions({ history: true }),
    content: {
      type: 'doc',
      content: [{ type: 'paragraph', content: [{ type: 'text', text: 'Hello' }] }],
    },
  });
  editors.push(made);
  return made;
}

afterEach(() => {
  unmountActive?.();
  unmountActive = undefined;
  for (const made of editors.splice(0)) made.destroy();
  document.body.replaceChildren();
  vi.restoreAllMocks();
  vi.doUnmock('$lib/editor/markdown-source.ts');
  vi.resetModules();
});

describe('MarkdownSourceEditor delayed chunk load focus & error handling', () => {
  it('does not steal focus when the user focuses another control while the chunk is pending', async () => {
    const gate = deferred();
    vi.resetModules();
    vi.doMock('$lib/editor/markdown-source.ts', async () => {
      await gate.promise;
      return vi.importActual('$lib/editor/markdown-source.ts');
    });

    const { createRawSnippet, tick } = await import('svelte');
    const { fireEvent, render, screen, waitFor } = await import('@testing-library/svelte');
    const { default: MarkdownSourceEditor } =
      await import('$lib/features/card/MarkdownSourceEditor.svelte');
    const editor = createEditor();
    const outside = document.createElement('input');
    outside.setAttribute('aria-label', 'Card title');
    document.body.append(outside);

    const mounted = render(MarkdownSourceEditor, {
      props: {
        editor,
        enabled: true,
        children: createRawSnippet(() => ({ render: () => '<div data-testid="rich">rich</div>' })),
      },
    });
    unmountActive = mounted.unmount;

    const sourceButton = screen.getByTestId('body-mode-source');
    sourceButton.focus();
    expect(document.activeElement).toBe(sourceButton);

    await fireEvent.click(sourceButton);
    // Focus moves to another field while the Markdown source chunk is still downloading.
    outside.focus();
    expect(document.activeElement).toBe(outside);

    gate.resolve();
    await waitFor(() => {
      expect(screen.getByTestId('markdown-source')).toBeInTheDocument();
    });
    await tick();
    expect(document.activeElement).toBe(outside);
  });

  it('does not steal focus when triggered via Ctrl+Shift+M and focus moves away before the chunk resolves', async () => {
    const gate = deferred();
    vi.resetModules();
    vi.doMock('$lib/editor/markdown-source.ts', async () => {
      await gate.promise;
      return vi.importActual('$lib/editor/markdown-source.ts');
    });

    const { createRawSnippet, tick } = await import('svelte');
    const { fireEvent, render, screen, waitFor } = await import('@testing-library/svelte');
    const { default: MarkdownSourceEditor } =
      await import('$lib/features/card/MarkdownSourceEditor.svelte');
    const editor = createEditor();
    const outside = document.createElement('input');
    outside.setAttribute('aria-label', 'Sidebar search');
    document.body.append(outside);

    const mounted = render(MarkdownSourceEditor, {
      props: {
        editor,
        enabled: true,
        children: createRawSnippet(() => ({
          render: () => '<div data-testid="rich" tabindex="0">rich</div>',
        })),
      },
    });
    unmountActive = mounted.unmount;

    const rich = screen.getByTestId('rich');
    rich.focus();
    expect(document.activeElement).toBe(rich);
    await fireEvent.keyDown(rich, { key: 'M', code: 'KeyM', ctrlKey: true, shiftKey: true });

    outside.focus();
    expect(document.activeElement).toBe(outside);

    gate.resolve();
    await waitFor(() => {
      expect(screen.getByTestId('markdown-source')).toBeInTheDocument();
    });
    await tick();
    expect(document.activeElement).toBe(outside);
  });

  it('focuses the Markdown textarea when focus stays on the activating control during load', async () => {
    const gate = deferred();
    vi.resetModules();
    vi.doMock('$lib/editor/markdown-source.ts', async () => {
      await gate.promise;
      return vi.importActual('$lib/editor/markdown-source.ts');
    });

    const { createRawSnippet, tick } = await import('svelte');
    const { fireEvent, render, screen } = await import('@testing-library/svelte');
    const { default: MarkdownSourceEditor } =
      await import('$lib/features/card/MarkdownSourceEditor.svelte');
    const editor = createEditor();

    const mounted = render(MarkdownSourceEditor, {
      props: {
        editor,
        enabled: true,
        children: createRawSnippet(() => ({ render: () => '<div data-testid="rich">rich</div>' })),
      },
    });
    unmountActive = mounted.unmount;

    const sourceButton = screen.getByTestId('body-mode-source');
    sourceButton.focus();
    await fireEvent.click(sourceButton);

    gate.resolve();
    const area = await screen.findByTestId<HTMLTextAreaElement>('markdown-source');
    await tick();
    expect(document.activeElement).toBe(area);
  });

  it('surfaces an inline retry alert when the chunk fails to load and recovers on retry', async () => {
    let fail = true;
    vi.resetModules();
    vi.doMock('$lib/editor/markdown-source.ts', () => {
      if (fail) return Promise.reject(new Error('markdown chunk drop'));
      return vi.importActual('$lib/editor/markdown-source.ts');
    });

    const { createRawSnippet, tick } = await import('svelte');
    const { fireEvent, render, screen } = await import('@testing-library/svelte');
    const { staleBuild } = await import('$lib/chunk-reload.svelte.ts');
    const { default: MarkdownSourceEditor } =
      await import('$lib/features/card/MarkdownSourceEditor.svelte');
    const staleSpy = vi.spyOn(staleBuild, 'check').mockResolvedValue(false);
    const editor = createEditor();

    const mounted = render(MarkdownSourceEditor, {
      props: {
        editor,
        enabled: true,
        children: createRawSnippet(() => ({ render: () => '<div data-testid="rich">rich</div>' })),
      },
    });
    unmountActive = mounted.unmount;

    await fireEvent.click(screen.getByTestId('body-mode-source'));
    const alert = await screen.findByTestId('markdown-source-load-error');
    expect(alert).toHaveAttribute('role', 'alert');
    expect(staleSpy).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId('markdown-source')).toBeNull();

    // Retry once the network recovers: alert clears and Markdown source opens.
    fail = false;
    const retry = screen.getByTestId('markdown-source-retry');
    retry.focus();
    await fireEvent.click(retry);
    const area = await screen.findByTestId<HTMLTextAreaElement>('markdown-source');
    await tick();
    expect(screen.queryByTestId('markdown-source-load-error')).toBeNull();
    expect(document.activeElement).toBe(area);
  });
});
