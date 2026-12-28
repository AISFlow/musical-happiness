/**
 * Regression tests for Wave 29K R1 fixes:
 * - `[P1-2]` & `[P1-3]`: transclusion revocation (`containerDeleted`, `evictContainer`),
 *   `resync`, transient resolve error -> `failed` + Retry, depth-3 skipping body fetch,
 *   and ref-counted `acquireTranscluded` deduplication.
 * - `[P2-6]`: `@mention` resolution and cross-container `FileSource` scoping inside `TransclusionBlock`.
 * - `[P2-8]`, `[P2-11]`, `[P3-3]`, `[P3-5]`: `WikiWorkbench` ghost split-pane prevention,
 *   medium-viewport tabbed breakpoint, mobile `beside` navigation tab switch, and `LocalGraphPanel`
 *   native Cmd/Ctrl+click pass-through.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { createRawSnippet, tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import TransclusionBlock from '../../src/app/embedded/TransclusionBlock.svelte';
import TransclusionHost from '../../src/app/embedded/TransclusionHost.svelte';
import WikiPage from '../../src/app/WikiPage.svelte';
import WikiWorkbench from '../../src/app/WikiWorkbench.svelte';
import type { Router } from '../../src/app/router.svelte.ts';
import { setFileSource } from '$lib/editor/files.ts';
import type { DocNode } from '$lib/editor/schema.ts';
import LocalGraphPanel from '$lib/features/graph/LocalGraphPanel.svelte';
import { BackendError, type Change } from '$lib/state/backend.ts';
import type { GraphNode } from '$lib/state/graph-types.ts';
import { embeddedTransclusions } from '$lib/state/embedded-transclusions.svelte.ts';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
import { splitOpener } from '$lib/state/split-pane.svelte.ts';
import { acquireTranscluded, Transcluded } from '$lib/state/transcluded.svelte.ts';
import { WikiStore } from '$lib/state/wiki.svelte.ts';

import { openFirstBoard } from '../state/support.ts';

afterEach(() => {
  cleanup();
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

const emptyNested = () => () => undefined;

function stubMedia(matches: (query: string) => boolean): void {
  window.matchMedia = ((query: string) => ({
    matches: matches(query),
    media: query,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  })) as unknown as typeof window.matchMedia;
}

describe('Transcluded lifecycle, deduplication, and revocation', () => {
  it('marks unseen and stops watching on containerDeleted, and re-reads on resync', async () => {
    const { workspace, backend, world } = await openFirstBoard();
    const alpha = [...world.blocks.values()].find((b) => b.type === 'card' && b.title === 'Alpha');
    if (!alpha) throw new Error('no alpha');

    let listener: ((change: Change) => void) | undefined;
    const stopWatch = vi.fn();
    vi.spyOn(backend, 'watchContainer').mockImplementation((_id, fn) => {
      listener = fn;
      return stopWatch;
    });
    const cardSpy = vi.spyOn(backend, 'card');

    const read = new Transcluded(workspace, alpha.id);
    await read.read();
    expect(read.state.status).toBe('shown');
    expect(cardSpy).toHaveBeenCalledTimes(1);

    vi.useFakeTimers();
    try {
      listener?.({ kind: 'resync' });
      await vi.advanceTimersByTimeAsync(500);
      expect(cardSpy).toHaveBeenCalledTimes(2);

      listener?.({ kind: 'containerDeleted', containerId: alpha.containerId });
      expect(read.state.status).toBe('unseen');
      expect(stopWatch).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
      read.stop();
    }
  });

  it('deduplicates concurrent acquireTranscluded leases to one body fetch and one watch', async () => {
    const { workspace, backend, world } = await openFirstBoard();
    const alpha = [...world.blocks.values()].find((b) => b.type === 'card' && b.title === 'Alpha');
    if (!alpha) throw new Error('no alpha');

    // Warm referenceTitles watch first so watchSpy isolates Transcluded's container subscription.
    await referenceTitles(workspace).seen(alpha.id);
    referenceTitles(workspace).of(alpha.id);
    await Promise.resolve();

    const cardSpy = vi.spyOn(backend, 'card');
    const watchSpy = vi.spyOn(backend, 'watchContainer');
    const leases = Array.from({ length: 5 }, () => acquireTranscluded(workspace, alpha.id));
    await Promise.all(leases.map((lease) => lease.ensure()));

    expect(cardSpy).toHaveBeenCalledTimes(1);
    expect(watchSpy).toHaveBeenCalledTimes(1);
    for (const lease of leases) {
      expect(lease.read.state.status).toBe('shown');
      lease.release();
    }
  });

  it('shows failed with Retry on transient resolve 500 and recovers when retried', async () => {
    const { workspace, backend, world } = await openFirstBoard();
    const alpha = [...world.blocks.values()].find((b) => b.type === 'card' && b.title === 'Alpha');
    if (!alpha) throw new Error('no alpha');

    const resolve = vi
      .spyOn(backend.references, 'resolve')
      .mockRejectedValueOnce(new BackendError(503));

    render(TransclusionBlock, {
      props: { workspace, target: { id: alpha.id }, verdict: 'shown', nested: emptyNested },
    });

    await vi.waitFor(() => {
      expect(screen.getByTestId('transclusion').getAttribute('data-transclusion-state')).toBe(
        'failed',
      );
    });
    const retry = screen.getByRole('button', { name: /retry|try again/i });
    resolve.mockRestore();
    await fireEvent.click(retry);
    await vi.waitFor(() => {
      expect(screen.getByTestId('transclusion').getAttribute('data-transclusion-state')).toBe(
        'shown',
      );
    });
  });

  it('skips body fetch on verdict=deep and drops live body immediately on evictContainer', async () => {
    const { workspace, backend, world } = await openFirstBoard();
    const alpha = [...world.blocks.values()].find((b) => b.type === 'card' && b.title === 'Alpha');
    if (!alpha) throw new Error('no alpha');

    const cardSpy = vi.spyOn(backend, 'card');
    const deep = render(TransclusionBlock, {
      props: { workspace, target: { id: alpha.id }, verdict: 'deep', nested: emptyNested },
    });
    await vi.waitFor(() => {
      expect(deep.getByTestId('transclusion').getAttribute('data-transclusion-state')).toBe(
        'shown',
      );
    });
    expect(cardSpy).not.toHaveBeenCalled();
    deep.unmount();

    const live = render(TransclusionBlock, {
      props: { workspace, target: { id: alpha.id }, verdict: 'shown', nested: emptyNested },
    });
    await vi.waitFor(() => {
      expect(live.getByTestId('transclusion').textContent).toContain('first body');
    });
    referenceTitles(workspace).evictContainer(alpha.containerId);
    await tick();
    expect(live.getByTestId('transclusion').getAttribute('data-transclusion-state')).toBe('unseen');
    expect(live.getByTestId('transclusion').textContent).not.toContain('first body');
  });
});

describe('TransclusionBlock mentions and cross-container files', () => {
  it('resolves @mentions and scopes image/file requests to the transcluded container', async () => {
    const { workspace, backend, world } = await openFirstBoard();
    const alpha = [...world.blocks.values()].find((b) => b.type === 'card' && b.title === 'Alpha');
    const me = world.users.get(backend.userId);
    if (!alpha || !me) throw new Error('missing seed');

    const imageFile = await backend.upload(
      alpha.containerId,
      new File([new Uint8Array([137, 80, 78, 71])], 'chart.png', { type: 'image/png' }),
    );
    const docFile = await backend.upload(
      alpha.containerId,
      new File(['hello'], 'spec.txt', { type: 'text/plain' }),
    );
    const now = await backend.card(alpha.containerId, alpha.id);
    const body: DocNode = {
      type: 'doc',
      content: [
        {
          type: 'paragraph',
          content: [
            { type: 'text', text: 'Owner ' },
            { type: 'mention', attrs: { userId: me.id } },
          ],
        },
        { type: 'image', attrs: { fileId: imageFile.fileId, alt: 'chart' } },
        { type: 'file', attrs: { fileId: docFile.fileId } },
      ],
    };
    await backend.writeCardBody(alpha.containerId, alpha.id, { body, readAt: now.updatedAt });

    // Outer container points elsewhere so global fileSource would 404 if accidentally used.
    const previous = setFileSource({
      url: (fileId) => `/outer-wrong/${fileId}`,
      details: () => Promise.resolve(null),
    });
    const urlSpy = vi
      .spyOn(backend, 'fileUrl')
      .mockImplementation((cid, fid) => `/containers/${cid}/files/${fid}`);

    try {
      const { container } = render(TransclusionBlock, {
        props: { workspace, target: { id: alpha.id }, verdict: 'shown', nested: emptyNested },
      });
      await vi.waitFor(() => {
        expect(container.textContent).toContain(me.name ?? me.username);
        expect(container.querySelector('[data-file-block]')?.getAttribute('data-state')).toBe(
          'shown',
        );
      });
      expect(container.textContent).not.toContain(me.id);
      const img = container.querySelector<HTMLImageElement>('img[data-file-id]');
      expect(img?.getAttribute('src')).toBe(
        `/containers/${alpha.containerId}/files/${imageFile.fileId}`,
      );
      expect(urlSpy).toHaveBeenCalledWith(alpha.containerId, imageFile.fileId);
      expect(urlSpy).toHaveBeenCalledWith(alpha.containerId, docFile.fileId);
    } finally {
      setFileSource(previous);
    }
  });

  it('caps expanded transclusions per root body in TransclusionHost and restores budget on unmount', async () => {
    const { workspace, backend, world } = await openFirstBoard();
    const alpha = [...world.blocks.values()].find((b) => b.type === 'card' && b.title === 'Alpha');
    const beta = [...world.blocks.values()].find((b) => b.type === 'card' && b.title === 'Beta');
    if (!alpha || !beta) throw new Error('missing cards');

    render(TransclusionHost, { props: { workspace } });
    const host = embeddedTransclusions(workspace).hostFor('root-page-id');
    if (!host) throw new Error('no host');
    const stops: (() => void)[] = [];
    for (let i = 0; i < 40; i += 1) {
      const el = document.createElement('div');
      document.body.append(el);
      stops.push(host.mount(el, { id: alpha.id }));
    }
    const cardSpy = vi.spyOn(backend, 'card');
    const overflow = document.createElement('div');
    document.body.append(overflow);
    const stopOverflow = host.mount(overflow, { id: beta.id });
    await vi.waitFor(() => {
      expect(overflow.querySelector('[data-testid="transclusion"]')).toBeTruthy();
      expect(
        overflow
          .querySelector('[data-testid="transclusion"]')
          ?.getAttribute('data-transclusion-state'),
      ).toBe('shown');
    });
    // 41st mounted transclusion downgraded to `deep`: header only, zero body fetch for beta!
    expect(cardSpy).not.toHaveBeenCalledWith(beta.containerId, beta.id);
    stopOverflow();
    for (const stop of stops) stop();
  });
});

describe('WikiWorkbench split-pane lifecycle and LocalGraphPanel clicks', () => {
  it('never resurrects a closed split page, uses tabs at 900px, and switches tab on beside navigation', async () => {
    stubMedia((query) => query.includes('max-width: 1023px'));
    const { workspace, backend } = await openFirstBoard();
    const wsId = workspace.info?.id ?? '';
    const container = await backend.wiki.createWiki(wsId, {
      title: 'Docs',
      visibility: 'private',
    });
    const [a, b, c] = await Promise.all([
      backend.wiki.createPage(container.id, { title: 'Page A' }),
      backend.wiki.createPage(container.id, { title: 'Page B' }),
      backend.wiki.createPage(container.id, { title: 'Page C' }),
    ]);
    const wiki = new WikiStore(workspace, container.id);
    await wiki.load();
    wiki.showPage(a.id);

    const router = {
      route: { kind: 'wiki', workspaceId: wsId, wikiId: container.id, pageId: a.id },
      openPage: (id: string) => {
        wiki.showPage(id);
      },
      href: () => '/x',
    } as unknown as Router;

    render(WikiWorkbench, {
      props: {
        workspace,
        wiki,
        router,
        children: createRawSnippet(() => ({ render: () => '<div data-testid="main">Main</div>' })),
      },
    });
    await tick();

    // Open B beside A at 900px: enters tabbed mode on the beside tab.
    expect(splitOpener(workspace).open?.(b.id)).toBe(true);
    await tick();
    expect(screen.getByTestId('wiki-workbench').getAttribute('data-split')).toBe('tabs');
    expect(screen.getByTestId('wiki-split-tab-beside').getAttribute('aria-selected')).toBe('true');
    expect(wiki.pagesInSight).toEqual([b.id]);
    await fireEvent.click(screen.getByTestId('wiki-split-tab-shown'));
    expect(wiki.pagesInSight).toEqual([a.id]);
    await fireEvent.click(screen.getByTestId('wiki-split-tab-beside'));

    // Navigating main pane to C while on beside tab switches back to shown tab.
    wiki.showPage(c.id);
    await tick();
    expect(wiki.pagesInSight).toEqual([c.id]);
    expect(screen.getByTestId('wiki-split-tab-shown').getAttribute('aria-selected')).toBe('true');

    // Navigating main pane to B closes split; later navigating back to A must NOT resurrect B.
    wiki.showPage(b.id);
    await tick();
    expect(screen.queryByTestId('wiki-split-pane')).toBeNull();
    expect(wiki.pagesInSight).toBeUndefined();
    wiki.showPage(a.id);
    await tick();
    expect(screen.queryByTestId('wiki-split-pane')).toBeNull();

    // Swap A | B -> B | A keeps split open with A beside B.
    expect(splitOpener(workspace).open?.(b.id)).toBe(true);
    await tick();
    await fireEvent.click(screen.getByTestId('wiki-split-swap'));
    await tick();
    expect(wiki.openPage?.pageId).toBe(b.id);
    expect(screen.getByTestId('wiki-split-title').textContent).toContain('Page A');
    wiki.close();
  });

  it('preserves browser default on Cmd/Ctrl+click in LocalGraphPanel when onOpen returns false', async () => {
    const { workspace, backend, world } = await openFirstBoard();
    const wsId = workspace.info?.id ?? '';
    const alpha = [...world.blocks.values()].find((b) => b.type === 'card' && b.title === 'Alpha');
    const beta = [...world.blocks.values()].find((b) => b.type === 'card' && b.title === 'Beta');
    if (!alpha || !beta) throw new Error('missing cards');
    const now = await backend.card(alpha.containerId, alpha.id);
    await backend.writeCardBody(alpha.containerId, alpha.id, {
      body: {
        type: 'doc',
        content: [{ type: 'paragraph', content: [{ type: 'reference', attrs: { id: beta.id } }] }],
      },
      readAt: now.updatedAt,
    });

    const onOpen = vi.fn((_node: GraphNode, beside: boolean) => !beside);
    render(LocalGraphPanel, {
      props: {
        workspace,
        workspaceId: wsId,
        focusId: alpha.id,
        hrefOf: (node: GraphNode) => `/item/${node.id}`,
        onOpen,
        fullHref: '/graph',
      },
    });
    const betaLink = await vi.waitFor(() => {
      const found = document.querySelector<HTMLAnchorElement>(
        `a[data-testid="local-graph-node"][data-node-id="${beta.id}"]`,
      );
      if (!found) throw new Error('waiting for beta node');
      return found;
    });
    const event = new MouseEvent('click', { bubbles: true, cancelable: true, metaKey: true });
    betaLink.dispatchEvent(event);
    expect(onOpen).toHaveBeenCalledWith(expect.objectContaining({ id: beta.id }), true);
    expect(event.defaultPrevented).toBe(false);
  });

  it('omits LocalGraphAside on personal-space wikis without sending a 404 graph request', async () => {
    stubMedia(() => false);
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe = vi.fn();
        unobserve = vi.fn();
        disconnect = vi.fn();
      },
    );
    try {
      const { workspace, backend } = await openFirstBoard();
      const spaces = await backend.workspaces();
      const own = spaces.find((s) => s.kind === 'personal');
      if (!own) throw new Error('no personal space');
      await workspace.enter(own.id);
      const wiki = await backend.wiki.createWiki(own.id, {
        title: 'Personal Notes',
        visibility: 'private',
      });
      const page = await backend.wiki.createPage(wiki.id, { title: 'Home' });
      const graphSpy = vi.spyOn(backend.graph, 'read');
      const router = {
        route: { kind: 'wiki', workspaceId: own.id, wikiId: wiki.id, pageId: page.id },
        openPage: () => undefined,
        go: () => undefined,
        href: () => '/x',
      } as unknown as Router;

      render(WikiPage, { props: { workspace, router } });
      await vi.waitFor(() => {
        expect(screen.getByTestId('page-view')).toBeTruthy();
      });
      expect(screen.queryByTestId('local-graph')).toBeNull();
      expect(screen.queryByTestId('page-aside-below')).toBeNull();
      expect(graphSpy).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
