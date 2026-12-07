import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import CreateFsrsCardDialog from '$lib/features/fsrs/CreateFsrsCardDialog.svelte';
import FsrsReviewSession from '$lib/features/fsrs/FsrsReviewSession.svelte';
import { FsrsStore } from '$lib/state/fsrs.svelte.ts';
import type { FsrsCardList } from '$lib/state/fsrs-types.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(() => {
  cleanup();
});

describe('FsrsReviewSession keyboard ergonomics, interval previews, and source jump', () => {
  it('supports Space reveal, 1-4 rating shortcuts, input-focus guard, and clean unavailable source notice', async () => {
    const { world, readerId } = seedWorld([]);
    const backend = new MemoryBackend(world, readerId);
    const workspace = new Workspace({ backend, locale: () => 'en-US' });
    const wsList = await backend.workspaces();
    const wsId = wsList[0]?.id ?? '';
    const store = new FsrsStore(workspace);

    const wiki = await backend.wiki.createWiki(wsId, {
      title: 'Calculus Wiki',
      visibility: 'private',
    });
    const page = await backend.wiki.createPage(wiki.id, { title: 'Euler Formula' });

    const created = await store.create(wsId, {
      cardKind: 'cloze',
      front: 'Identity: {{c1::$e^{i\\pi}+1=0$::formula}}',
      back: 'Derived from $e^{ix} = \\cos x + i\\sin x$',
      source: {
        kind: 'wiki',
        containerId: wiki.id,
        targetId: page.id,
        sectionAnchor: 'Proof',
        quote: 'Set $x = \\pi$',
      },
    });
    expect(created).toBeDefined();
    await store.load(wsId, { dueOnly: true });

    const jumped = vi.fn();
    const closed = vi.fn();
    render(FsrsReviewSession, {
      props: {
        store,
        workspaceId: wsId,
        locale: 'en-US',
        initialQueue: store.cards,
        onJumpSource: jumped,
        onClose: closed,
      },
    });

    // Blank is masked before reveal; pressing 3 before reveal does nothing.
    expect(screen.getByTestId('fsrs-cloze-blank')).toHaveTextContent('[formula]');
    await fireEvent.keyDown(window, { key: '3' });
    expect(screen.getByTestId('fsrs-reveal-button')).toBeVisible();

    // Typing Space inside an input element must NOT reveal the card.
    const strayInput = document.createElement('input');
    document.body.append(strayInput);
    strayInput.focus();
    await fireEvent.keyDown(strayInput, { key: ' ', code: 'Space' });
    expect(screen.getByTestId('fsrs-reveal-button')).toBeVisible();
    strayInput.remove();

    // Pressing Space while focused on a button/source chip must NOT hijack it to reveal the card.
    const sourceChip = screen.getByTestId('fsrs-source-jump-chip');
    sourceChip.focus();
    await fireEvent.keyDown(sourceChip, { key: ' ', code: 'Space' });
    expect(screen.getByTestId('fsrs-reveal-button')).toBeVisible();

    // 1-click source jump works while target exists.
    await fireEvent.click(screen.getByTestId('fsrs-source-jump-chip'));
    await waitFor(() => {
      expect(jumped).toHaveBeenCalledTimes(1);
    });
    expect(jumped.mock.calls[0]?.[0]).toMatchObject({
      available: true,
      sourceKind: 'wiki',
      containerId: wiki.id,
      targetId: page.id,
      sectionAnchor: 'Proof',
    });

    // Deleting the linked wiki page causes clean unavailable notice without leaking content.
    await backend.wiki.deletePage(wiki.id, page.id);
    await fireEvent.click(screen.getByTestId('fsrs-source-jump-chip'));
    expect(await screen.findByTestId('fsrs-source-unavailable')).toBeVisible();

    // Pressing Space reveals answer & all 4 backend-computed interval preview buttons.
    await fireEvent.keyDown(window, { key: ' ', code: 'Space' });
    expect(await screen.findByTestId('fsrs-cloze-revealed')).toBeVisible();
    expect(screen.getByTestId('fsrs-interval-again')).toHaveTextContent('10m');
    expect(screen.getByTestId('fsrs-interval-hard')).toHaveTextContent('12h');
    expect(screen.getByTestId('fsrs-interval-good')).toHaveTextContent('2d');
    expect(screen.getByTestId('fsrs-interval-easy')).toHaveTextContent('6d');

    // Pressing '3' submits Good rating and completes the 1-card session.
    await fireEvent.keyDown(window, { key: '3' });
    expect(await screen.findByTestId('fsrs-review-complete')).toBeVisible();
  });

  it('drops stale in-flight load() responses when a mutation starts concurrently', async () => {
    const { world, readerId } = seedWorld([]);
    const backend = new MemoryBackend(world, readerId);
    const workspace = new Workspace({ backend, locale: () => 'en-US' });
    const wsId = (await backend.workspaces())[0]?.id ?? '';
    const fsrsApi = await backend.fsrs();

    let resolveSlowLoad: ((list: FsrsCardList) => void) | undefined;
    const origList = fsrsApi.listCards.bind(fsrsApi);
    let callCount = 0;
    vi.spyOn(fsrsApi, 'listCards').mockImplementation((id, query, signal) => {
      callCount += 1;
      if (callCount === 1) {
        return new Promise<FsrsCardList>((resolve) => {
          resolveSlowLoad = resolve;
        });
      }
      return origList(id, query, signal);
    });

    const store = new FsrsStore(workspace);
    const pendingLoad = store.load(wsId);
    await waitFor(() => {
      expect(resolveSlowLoad).toBeDefined();
    });

    const created = await store.create(wsId, {
      cardKind: 'qa',
      front: 'Fresh card',
      back: 'Fresh answer',
    });
    expect(created).toBeDefined();
    expect(store.cards.map((c) => c.id)).toEqual([created?.id]);

    // Older in-flight load resolves with empty cards: must be dropped while reload settles.
    resolveSlowLoad?.({ cards: [], dueCount: 0, totalCount: 0, canUseFsrs: true });
    await pendingLoad;
    await waitFor(() => {
      expect(store.status).toBe('ready');
    });
    expect(store.cards.map((c) => c.id)).toEqual([created?.id]);
    expect(store.totalCount).toBe(1);
  });

  it('reloads all server cards when a mutation supersedes an in-flight initial load', async () => {
    const { world, readerId } = seedWorld([]);
    const backend = new MemoryBackend(world, readerId);
    const workspace = new Workspace({ backend, locale: () => 'en-US' });
    const wsId = (await backend.workspaces())[0]?.id ?? '';
    const fsrsApi = await backend.fsrs();

    // Seed 3 cards on the server while local store starts empty.
    for (let i = 1; i <= 3; i += 1) {
      await fsrsApi.createCard(wsId, {
        cardKind: 'qa',
        front: `Existing Q${String(i)}`,
        back: `Existing A${String(i)}`,
      });
    }

    let resolveSlowLoad: ((list: FsrsCardList) => void) | undefined;
    const origList = fsrsApi.listCards.bind(fsrsApi);
    let callCount = 0;
    vi.spyOn(fsrsApi, 'listCards').mockImplementation((id, query, signal) => {
      callCount += 1;
      if (callCount === 1) {
        return new Promise<FsrsCardList>((resolve) => {
          resolveSlowLoad = resolve;
        });
      }
      return origList(id, query, signal);
    });

    const store = new FsrsStore(workspace);
    const pendingLoad = store.load(wsId);
    await waitFor(() => {
      expect(resolveSlowLoad).toBeDefined();
    });

    const created = await store.create(wsId, {
      cardKind: 'qa',
      front: 'Card 4',
      back: 'Answer 4',
    });
    expect(created).toBeDefined();

    // Stale first load resolves after supersede, while finally-triggered reload brings all 4 cards.
    resolveSlowLoad?.({ cards: [], dueCount: 0, totalCount: 0, canUseFsrs: true });
    await pendingLoad;
    await waitFor(() => {
      expect(store.status).toBe('ready');
      expect(store.cards).toHaveLength(4);
    });
    expect(store.totalCount).toBe(4);
    expect(callCount).toBe(2);
  });

  it('recovers status cleanly when a mutation rejects during an in-flight load', async () => {
    const { world, readerId } = seedWorld([]);
    const backend = new MemoryBackend(world, readerId);
    const workspace = new Workspace({ backend, locale: () => 'en-US' });
    const wsId = (await backend.workspaces())[0]?.id ?? '';
    const fsrsApi = await backend.fsrs();
    await fsrsApi.createCard(wsId, { cardKind: 'qa', front: 'Seed Q', back: 'Seed A' });

    let resolveSlowLoad: ((list: FsrsCardList) => void) | undefined;
    const origList = fsrsApi.listCards.bind(fsrsApi);
    let callCount = 0;
    vi.spyOn(fsrsApi, 'listCards').mockImplementation((id, query, signal) => {
      callCount += 1;
      if (callCount === 1) {
        return new Promise<FsrsCardList>((resolve) => {
          resolveSlowLoad = resolve;
        });
      }
      return origList(id, query, signal);
    });
    vi.spyOn(fsrsApi, 'createCard').mockRejectedValueOnce(new Error('network down'));

    const store = new FsrsStore(workspace);
    const pendingLoad = store.load(wsId);
    await waitFor(() => {
      expect(resolveSlowLoad).toBeDefined();
    });

    const failed = await store.create(wsId, { cardKind: 'qa', front: 'Boom', back: 'Fail' });
    expect(failed).toBeUndefined();

    resolveSlowLoad?.({ cards: [], dueCount: 0, totalCount: 0, canUseFsrs: true });
    await pendingLoad;
    await waitFor(() => {
      expect(store.status).toBe('ready');
    });
    expect(store.cards).toHaveLength(1);
    expect(store.cards[0]?.front).toBe('Seed Q');
  });

  it('does not re-fetch target items in FsrsSourcePicker when typing quote/section/page', async () => {
    const { world, readerId } = seedWorld([]);
    const backend = new MemoryBackend(world, readerId);
    const workspace = new Workspace({ backend, locale: () => 'en-US' });
    const wsId = (await backend.workspaces())[0]?.id ?? '';
    const wiki = await backend.wiki.createWiki(wsId, { title: 'Physics', visibility: 'open' });
    const page = await backend.wiki.createPage(wiki.id, { title: 'Maxwell' });

    const pagesSpy = vi.spyOn(backend.wiki, 'pages');
    render(CreateFsrsCardDialog, {
      props: {
        open: true,
        workspace,
        workspaceId: wsId,
        initialSource: {
          kind: 'wiki',
          containerId: wiki.id,
          targetId: page.id,
          pageNumber: null,
          sectionAnchor: '',
          quote: '',
        },
      },
    });
    await waitFor(() => {
      expect(pagesSpy).toHaveBeenCalledTimes(1);
    });

    await fireEvent.input(screen.getByTestId('fsrs-source-section-input'), {
      target: { value: 'Gauss' },
    });
    await fireEvent.input(screen.getByTestId('fsrs-source-quote-input'), {
      target: { value: 'div E = rho' },
    });
    await Promise.resolve();
    expect(pagesSpy).toHaveBeenCalledTimes(1);
  });
});
