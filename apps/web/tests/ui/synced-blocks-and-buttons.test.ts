/**
 * Component and store tests for Wave 29M:
 * - Synced Blocks (`SyncedBlocksStore`, `SyncedBlockView.svelte`,
 *   `MemorySyncedBlocks`): live cross-instance refresh, usages read from the
 *   bodies that embed one, location switcher privacy filtering, saves that
 *   never write over another's edit, a stale cache read again when shown,
 *   empty bodies, 1-click detach, uniform unseen placeholder, Diary refusal,
 *   and non-nesting enforcement.
 * - 1-Click Declarative `/버튼` (`ActionButtonBlock.svelte`, `ActionButtonConfigPopover.svelte`,
 *   `executeActionButton`): sequential `insert_blocks` + `create_card` + `open_target`,
 *   double-submit lock, `ProblemDetails` error alert, and configuration editing.
 */
import type { Editor } from '@tiptap/core';
import { Selection } from '@tiptap/pm/state';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ActionButtonBlock from '../../src/app/embedded/ActionButtonBlock.svelte';
import SyncedBlockView from '../../src/app/embedded/SyncedBlockView.svelte';
import type { Router } from '../../src/app/router.svelte.ts';
import type {
  ActionButtonConfig,
  ActionButtonNodeContext,
} from '$lib/editor/action-button-read.ts';
import { emptyDoc, type DocNode } from '$lib/editor/schema.ts';
import { BackendError } from '$lib/state/backend.ts';
import type { World } from '$lib/state/memory/world.ts';
import { syncedBlocksStore } from '$lib/state/synced-blocks.svelte.ts';

import { openFirstBoard } from '../state/support.ts';

afterEach(() => {
  cleanup();
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

const docWithText = (text: string): DocNode => ({
  type: 'doc',
  content: [{ type: 'paragraph', content: [{ type: 'text', text }] }],
});

/** A body that embeds the synced block `id`. */
const embedding = (id: string): DocNode => ({
  type: 'doc',
  content: [{ type: 'syncedBlock', attrs: { id } }],
});

/** Types `value` at the end of the editor of the synced block on the page. */
async function typeInSyncedBlock(value: string): Promise<void> {
  const editor = await vi.waitFor(() => {
    const root = screen
      .getByTestId('synced-block-body')
      .querySelector<HTMLElement & { editor?: Editor }>('.ProseMirror');
    if (!root?.editor) throw new Error('no editor yet');
    return root.editor;
  }, 10_000);
  const end = Selection.atEnd(editor.state.doc);
  editor.view.dispatch(editor.state.tr.setSelection(end).insertText(value, end.from));
}

/** Gives a block of the memory world `body`, as a save of it would. */
function writeBody(world: World, blockId: string, body: DocNode): void {
  const block = world.blocks.get(blockId);
  if (!block) throw new Error(`no block ${blockId}`);
  block.body = body;
}

function fakeRouter(): { router: Router; go: ReturnType<typeof vi.fn> } {
  const go = vi.fn();
  const router = {
    basePath: '',
    route: { kind: 'home' },
    go,
    href: () => '/',
  } as unknown as Router;
  return { router, go };
}

describe('Synced Blocks store, isolation, and live UI', () => {
  it('syncs live updates, navigates readable usages, detaches cleanly, and recovers conflicts', async () => {
    const { workspace, backend, world, board } = await openFirstBoard();
    const boardId = board.boardId;
    const wsId = workspace.info?.id;
    if (!wsId) throw new Error('missing workspace id');

    const wiki = await backend.wiki.createWiki(wsId, { title: 'Team Wiki', visibility: 'open' });
    const pageA = await backend.wiki.createPage(wiki.id, { title: 'Meeting Notes' });
    const alphaCard = [...world.blocks.values()].find(
      (block) => block.containerId === boardId && block.type === 'card',
    );
    if (!alphaCard) throw new Error('missing seeded card');

    const api = await backend.syncedBlocks();
    const created = await api.create(wsId, {
      sourceContainerId: wiki.id,
      bodyJson: docWithText('Initial shared agenda'),
    });
    writeBody(world, pageA.id, embedding(created.id));
    writeBody(world, alphaCard.id, embedding(created.id));

    // A second workspace user who reads the open wiki but NOT the private board sees only 1 usage.
    const secondUserId = [...world.users.keys()].find((id) => id !== workspace.me?.id);
    expect(secondUserId, 'the seed has a second member').toBeDefined();
    if (secondUserId) {
      const privateWiki = await backend.wiki.createWiki(wsId, {
        title: 'Secret Wiki',
        visibility: 'private',
      });
      const secretPage = await backend.wiki.createPage(privateWiki.id, { title: 'Private Only' });
      writeBody(world, secretPage.id, embedding(created.id));
      const otherView = await backend
        .as(secondUserId)
        .syncedBlocks()
        .then((s) => s.get(wsId, created.id));
      expect(otherView.usages.some((u) => u.blockId === secretPage.id)).toBe(false);
      writeBody(world, secretPage.id, docWithText('No longer'));
    }

    const { router, go } = fakeRouter();
    const detach = vi.fn();

    render(SyncedBlockView, {
      props: {
        workspace,
        router,
        syncedBlockId: created.id,
        hostBlockId: pageA.id,
        detachContext: { editable: true, detach },
      },
    });

    await vi.waitFor(() => {
      expect(screen.getByTestId('synced-block-usages-toggle').textContent).toContain('2');
    });

    // Open location switcher popover and navigate to the card usage.
    await fireEvent.click(screen.getByTestId('synced-block-usages-toggle'));
    const usageItems = screen.getAllByTestId('synced-block-usage-item');
    expect(usageItems).toHaveLength(2);
    const cardUsage = usageItems.find(
      (item) => item.getAttribute('data-usage-block-id') === alphaCard.id,
    );
    if (!cardUsage) throw new Error('missing card usage');
    await fireEvent.click(cardUsage);
    expect(go).toHaveBeenCalledWith({
      workspaceId: wsId,
      boardId,
      cardId: alphaCard.id,
    });

    // Simulate a live update from another tab/user -> store receives syncedBlockChanged & refreshes!
    await api.update(wsId, created.id, {
      expectedVersion: created.version,
      bodyJson: docWithText('Updated live from Tab B'),
    });

    await vi.waitFor(() => {
      expect(syncedBlocksStore(workspace).entry(created.id).view?.version).toBe(2);
      expect(screen.getByTestId('synced-block-body').textContent).toContain(
        'Updated live from Tab B',
      );
    });

    // Trigger optimistic concurrency conflict (expectedVersion mismatch) -> alert + 1-click reload.
    await api.update(wsId, created.id, {
      expectedVersion: 2,
      bodyJson: docWithText('Version 3 remote edit'),
    });
    // Force stale version into a direct save to verify conflict UI path cleanly.
    const spyUpdate = vi
      .spyOn(api, 'update')
      .mockRejectedValueOnce(
        new BackendError(409, { detail: 'conflict', reason: 'version_conflict' }),
      );
    await syncedBlocksStore(workspace).save(created.id, docWithText('Stale edit'), 'other-token', {
      version: 3,
    });
    expect(spyUpdate).toHaveBeenCalledTimes(1);

    await vi.waitFor(() => {
      expect(screen.getByTestId('synced-block-conflict')).toBeDefined();
    });
    await fireEvent.click(screen.getByTestId('synced-block-reload'));
    await vi.waitFor(() => {
      expect(screen.queryByTestId('synced-block-conflict')).toBeNull();
      expect(screen.getByTestId('synced-block-body').textContent).toContain(
        'Version 3 remote edit',
      );
    });

    // 1-click detach replaces synced node with local body.
    await fireEvent.click(screen.getByTestId('synced-block-detach'));
    await vi.waitFor(() => {
      expect(detach).toHaveBeenCalledTimes(1);
    });
    expect(detach.mock.calls[0]?.[0]).toEqual(docWithText('Version 3 remote edit'));
  });

  it('refuses a diary source as nothing, blocks nested syncedBlock, and shows uniform unseen placeholder', async () => {
    const { workspace, backend, world } = await openFirstBoard();
    const wsId = workspace.info?.id;
    if (!wsId) throw new Error('missing workspace id');

    const ownWs = workspace.workspaces.find((entry) => entry.kind === 'personal');
    const diaryWsId = ownWs?.id ?? wsId;
    const diary = await backend.diary.createDiary(diaryWsId, { title: 'My Diary' });
    const api = await backend.syncedBlocks();

    // A diary source is refused as the server refuses it: 404, as for nothing.
    await expect(
      api.create(diaryWsId, {
        sourceContainerId: diary.id,
        bodyJson: docWithText('secret'),
      }),
    ).rejects.toMatchObject({ status: 404 });

    // Nested syncedBlock inside bodyJson is strictly refused (`400 nested_synced_block`).
    const wiki = await backend.wiki.createWiki(wsId, { title: 'Docs', visibility: 'private' });
    const nestedId = world.newId();
    await expect(
      api.create(wsId, {
        sourceContainerId: wiki.id,
        bodyJson: {
          type: 'doc',
          content: [{ type: 'syncedBlock', attrs: { id: nestedId } }],
        },
      }),
    ).rejects.toMatchObject({ status: 400, reason: 'nested_synced_block' });

    // Unknown / unauthorized synced block renders uniform unseen placeholder with zero leak.
    const { router } = fakeRouter();
    render(SyncedBlockView, {
      props: {
        workspace,
        router,
        syncedBlockId: world.newId(),
        hostBlockId: world.newId(),
        detachContext: { editable: false },
      },
    });
    await vi.waitFor(() => {
      expect(screen.getByTestId('synced-block').getAttribute('data-synced-block-state')).toBe(
        'unseen',
      );
    });
  });
});

describe('Synced Blocks saves, cache and bodies', () => {
  async function shownBlock(): Promise<{
    workspace: Awaited<ReturnType<typeof openFirstBoard>>['workspace'];
    world: World;
    wsId: string;
    id: string;
    api: Awaited<ReturnType<Awaited<ReturnType<typeof openFirstBoard>>['backend']['syncedBlocks']>>;
    store: ReturnType<typeof syncedBlocksStore>;
  }> {
    const { workspace, backend, world } = await openFirstBoard();
    const wsId = workspace.info?.id;
    if (!wsId) throw new Error('missing workspace id');
    const wiki = await backend.wiki.createWiki(wsId, { title: 'Shared', visibility: 'open' });
    const api = await backend.syncedBlocks();
    const created = await api.create(wsId, {
      sourceContainerId: wiki.id,
      bodyJson: docWithText('v1'),
    });
    const store = syncedBlocksStore(workspace);
    return { workspace, world, wsId, id: created.id, api, store };
  }

  it('sends a second save after the first, from the version the first lands on', async () => {
    const { id, store } = await shownBlock();
    const release = store.acquire(id);
    await vi.waitFor(() => {
      expect(store.entry(id).view?.version).toBe(1);
    });
    const base = { version: 1 };
    const [first, second] = await Promise.all([
      store.save(id, docWithText('typed'), 'editor', base),
      // What an editor that goes away flushes while the first is in flight.
      store.save(id, docWithText('typed more'), 'editor', base),
    ]);
    expect([first?.version, second?.version]).toEqual([2, 3]);
    expect(store.entry(id).conflict).toBe(false);
    expect(store.entry(id).view?.bodyJson).toEqual(docWithText('typed more'));
    release();
  });

  it('meets a write from elsewhere as a conflict instead of writing over it', async () => {
    const { wsId, id, api, store } = await shownBlock();
    const release = store.acquire(id);
    await vi.waitFor(() => {
      expect(store.entry(id).view?.version).toBe(1);
    });
    // What this editor typed was made on version 1; another place saves version 2,
    // which reaches this store before the typing is saved.
    const base = { version: 1 };
    await api.update(wsId, id, { expectedVersion: 1, bodyJson: docWithText('from B') });
    await vi.waitFor(() => {
      expect(store.entry(id).view?.version).toBe(2);
    });
    const saved = await store.save(id, docWithText('from A'), 'editor', base);
    expect(saved).toBeUndefined();
    expect(store.entry(id).conflict).toBe(true);
    const latest = await api.get(wsId, id);
    expect(latest.bodyJson).toEqual(docWithText('from B'));
    release();
  });

  it('starts a block shown again with no conflict of the editor that went away', async () => {
    const { wsId, id, api, store } = await shownBlock();
    const release = store.acquire(id);
    await vi.waitFor(() => {
      expect(store.entry(id).view?.version).toBe(1);
    });
    await api.update(wsId, id, { expectedVersion: 1, bodyJson: docWithText('from B') });
    await store.save(id, docWithText('from A'), 'editor', { version: 1 });
    expect(store.entry(id).conflict).toBe(true);
    release();
    const again = store.acquire(id);
    await vi.waitFor(() => {
      expect(store.entry(id).conflict).toBe(false);
      expect(store.entry(id).view?.version).toBe(2);
    });
    again();
  });

  async function shownInView(detach?: (body: DocNode) => void): Promise<{
    workspace: Awaited<ReturnType<typeof shownBlock>>['workspace'];
    world: World;
    store: Awaited<ReturnType<typeof shownBlock>>['store'];
    wsId: string;
    id: string;
    api: Awaited<ReturnType<typeof shownBlock>>['api'];
  }> {
    const { workspace, world, wsId, id, api, store } = await shownBlock();
    render(SyncedBlockView, {
      props: {
        workspace,
        router: fakeRouter().router,
        syncedBlockId: id,
        hostBlockId: world.newId(),
        detachContext: { editable: true, ...(detach ? { detach } : {}) },
      },
    });
    return { workspace, world, store, wsId, id, api };
  }

  it('detaches what it shows after another place saved, not what it saved before', async () => {
    const detach = vi.fn();
    const { store, wsId, id, api } = await shownInView(detach);
    await typeInSyncedBlock(' typed here');
    await vi.waitFor(() => {
      expect(store.entry(id).view?.version).toBe(2);
    });
    await api.update(wsId, id, { expectedVersion: 2, bodyJson: docWithText('from B') });
    await vi.waitFor(() => {
      expect(screen.getByTestId('synced-block-body').textContent).toContain('from B');
    });
    await fireEvent.click(screen.getByTestId('synced-block-detach'));
    await vi.waitFor(() => {
      expect(detach).toHaveBeenCalledTimes(1);
    });
    expect(detach).toHaveBeenCalledWith(docWithText('from B'));
  });

  it('deletes the synced block everywhere once asked, and takes it out of this body', async () => {
    const detach = vi.fn();
    const { wsId, id, api } = await shownInView(detach);
    await fireEvent.click(await screen.findByTestId('synced-block-delete'));
    const dialog = await screen.findByTestId('confirm-dialog');
    await fireEvent.click(within(dialog).getByRole('button', { name: 'Delete' }));
    await vi.waitFor(() => {
      expect(detach).toHaveBeenCalledWith(emptyDoc());
    });
    await expect(api.get(wsId, id)).rejects.toMatchObject({ status: 404 });
  });

  it('opens its list as a disclosure, says how many places, and gives the focus back on Escape', async () => {
    const { world, id } = await shownInView();
    const card = [...world.blocks.values()].find((block) => block.type === 'card');
    if (!card) throw new Error('missing seeded card');
    writeBody(world, card.id, embedding(id));
    const toggle = await screen.findByTestId('synced-block-usages-toggle');
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    await fireEvent.click(toggle);
    await vi.waitFor(() => {
      expect(toggle.textContent).toContain('Synced in 1 place');
    });
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    const menu = screen.getByTestId('synced-block-usages-menu');
    expect(toggle.getAttribute('aria-controls')).toBe(menu.id);
    within(menu).getByTestId('synced-block-usage-item').focus();
    await fireEvent.keyDown(within(menu).getByTestId('synced-block-usage-item'), {
      key: 'Escape',
    });
    expect(screen.queryByTestId('synced-block-usages-menu')).toBeNull();
    expect(document.activeElement).toBe(toggle);
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
  });

  it('detaches what was typed while its save is still on its way', async () => {
    const detach = vi.fn();
    const { store, id, api } = await shownInView(detach);
    let land: (() => void) | undefined;
    const update = api.update.bind(api);
    vi.spyOn(api, 'update').mockImplementationOnce(async (...args) => {
      await new Promise<void>((resolve) => {
        land = resolve;
      });
      return update(...args);
    });
    await typeInSyncedBlock(' typed here');
    await vi.waitFor(() => {
      expect(store.entry(id).saving).toBe(true);
    });
    await fireEvent.click(screen.getByTestId('synced-block-detach'));
    await vi.waitFor(() => {
      expect(detach).toHaveBeenCalledTimes(1);
    });
    expect(detach).toHaveBeenCalledWith(docWithText('v1 typed here'));
    land?.();
  });

  it('reads which blocks embed it again when its list is opened', async () => {
    const { world, id } = await shownInView();
    await vi.waitFor(() => {
      expect(screen.getByTestId('synced-block-usages-toggle').textContent).toContain('0');
    });
    // The page that embeds it is saved after the synced block was made, as `/동기화 블록` does.
    const card = [...world.blocks.values()].find((block) => block.type === 'card');
    if (!card) throw new Error('missing seeded card');
    writeBody(world, card.id, embedding(id));
    await fireEvent.click(screen.getByTestId('synced-block-usages-toggle'));
    await vi.waitFor(() => {
      expect(screen.getAllByTestId('synced-block-usage-item')).toHaveLength(1);
    });
    expect(screen.getByTestId('synced-block-usages-toggle').textContent).toContain('1 place');
  });

  it('keeps what is typed when another place saves meanwhile, and shows the conflict', async () => {
    const { wsId, id, api } = await shownInView();
    await typeInSyncedBlock(' typed here');
    // Another place saves within the editor's debounce.
    await api.update(wsId, id, { expectedVersion: 1, bodyJson: docWithText('from B') });
    await vi.waitFor(() => {
      expect(screen.getByTestId('synced-block-conflict')).toBeDefined();
    });
    expect(screen.getByTestId('synced-block-body').textContent).toContain('v1 typed here');
    expect((await api.get(wsId, id)).bodyJson).toEqual(docWithText('from B'));

    await fireEvent.click(screen.getByTestId('synced-block-reload'));
    await vi.waitFor(() => {
      expect(screen.queryByTestId('synced-block-conflict')).toBeNull();
      expect(screen.getByTestId('synced-block-body').textContent).toContain('from B');
    });
  });

  it('keeps what is typed when its save failed and another place saves', async () => {
    const { store, wsId, id, api } = await shownInView();
    const failed = vi
      .spyOn(api, 'update')
      .mockRejectedValueOnce(new BackendError(503, { detail: 'busy' }));
    await typeInSyncedBlock(' typed here');
    await vi.waitFor(() => {
      expect(failed).toHaveBeenCalledTimes(1);
    });
    await api.update(wsId, id, { expectedVersion: 1, bodyJson: docWithText('from B') });
    await vi.waitFor(() => {
      expect(store.entry(id).view?.version).toBe(2);
    });
    expect(screen.getByTestId('synced-block-body').textContent).toContain('v1 typed here');
  });

  it('keeps a large save the server did not read, and stores it when saved again', async () => {
    const { workspace, store, id, api } = await shownInView();
    const refused = vi
      .spyOn(api, 'update')
      .mockRejectedValueOnce(new BackendError(429, { reason: 'large_bodies_busy' }));
    await typeInSyncedBlock(' typed here');
    await vi.waitFor(() => {
      expect(refused).toHaveBeenCalledTimes(1);
    });
    await vi.waitFor(() => {
      expect([workspace.keptSaves.keys.size, workspace.keptSaves.asks]).toEqual([1, true]);
    });

    await workspace.keptSaves.saveAgain();
    await vi.waitFor(() => {
      expect(store.entry(id).view?.version).toBe(2);
    });
    expect(JSON.stringify(store.entry(id).view?.bodyJson)).toContain('v1 typed here');
    expect(workspace.keptSaves.keys.size).toBe(0);
  });

  it('keeps a large save the server did not read only while it is shown', async () => {
    const { workspace, api } = await shownInView();
    const refused = vi
      .spyOn(api, 'update')
      .mockRejectedValueOnce(new BackendError(429, { reason: 'large_bodies_busy' }));
    await typeInSyncedBlock(' typed here');
    await vi.waitFor(() => {
      expect(workspace.keptSaves.keys.size).toBe(1);
    });
    expect(refused).toHaveBeenCalledTimes(1);
    cleanup();
    expect(workspace.keptSaves.keys.size).toBe(0);
  });

  it('does not keep a large save still on its way once its view is closed, the block shown elsewhere', async () => {
    const { workspace, api, store, id } = await shownInView();
    // Another view of the same block stays open.
    const elsewhere = store.acquire(id);
    let refuse = (): void => undefined;
    const sent = vi.spyOn(api, 'update').mockImplementationOnce(
      () =>
        new Promise((_, refused) => {
          refuse = () => {
            refused(new BackendError(429, { reason: 'large_bodies_busy' }));
          };
        }),
    );
    await typeInSyncedBlock(' typed here');
    await vi.waitFor(() => {
      expect(sent).toHaveBeenCalledTimes(1);
    });
    cleanup();
    refuse();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(workspace.keptSaves.keys.size).toBe(0);
    elsewhere();
  });

  it('reads a cached block again when it is shown again after nobody showed it', async () => {
    const { wsId, id, api, store } = await shownBlock();
    const release = store.acquire(id);
    await vi.waitFor(() => {
      expect(store.entry(id).view?.version).toBe(1);
    });
    release();
    await api.update(wsId, id, { expectedVersion: 1, bodyJson: docWithText('while away') });
    const again = store.acquire(id);
    await vi.waitFor(() => {
      expect(store.entry(id).view?.version).toBe(2);
    });
    again();
  });

  it('makes and empties a synced block with an empty document, and lists what embeds it', async () => {
    const { world, wsId, id, api } = await shownBlock();
    const view = await api.get(wsId, id);
    const empty = await api.create(wsId, {
      sourceContainerId: view.sourceContainerId,
      bodyJson: emptyDoc(),
    });
    expect(empty.bodyJson).toBeNull();
    const cleared = await api.update(wsId, id, { expectedVersion: 1, bodyJson: emptyDoc() });
    expect(cleared.bodyJson).toBeNull();
    const kept = await api.update(wsId, id, { expectedVersion: 2, title: 'Named' });
    expect(kept.bodyJson).toBeNull();
    expect(kept.title).toBe('Named');

    const page = [...world.blocks.values()].find((block) => block.type === 'card');
    if (!page) throw new Error('missing seeded card');
    writeBody(world, page.id, embedding(id));
    expect((await api.get(wsId, id)).usages.map((usage) => usage.blockId)).toEqual([page.id]);
    writeBody(world, page.id, docWithText('moved on'));
    expect((await api.get(wsId, id)).usages).toEqual([]);
  });
});

describe('1-click declarative /button action block', () => {
  it('runs insert_blocks + create_card sequentially with double-submit lock and status feedback', async () => {
    const { workspace, backend, board } = await openFirstBoard();
    const boardId = board.boardId;
    const { router } = fakeRouter();
    const inserted: { placement: string; nodes: readonly DocNode[] }[] = [];

    let releaseCard!: () => void;
    const gate = new Promise<void>((resolve) => {
      releaseCard = resolve;
    });
    const realCreateCard = backend.createCard.bind(backend);
    const createSpy = vi.spyOn(backend, 'createCard').mockImplementation(async (bId, draft) => {
      await gate;
      return realCreateCard(bId, draft);
    });

    const config: ActionButtonConfig = {
      label: '+ 오늘 회의록 및 작업 생성',
      icon: 'sparkles',
      actions: [
        {
          type: 'insert_blocks',
          placement: 'below',
          markdown: '## {{today}}\n\n작성자: {{caller}}',
        },
        { type: 'create_card', boardId, title: '[{{today}}] 후속 작업 - {{caller}}' },
      ],
    };
    const nodeContext: ActionButtonNodeContext = {
      editable: true,
      insertBlocks: (placement, nodes) => {
        inserted.push({ placement, nodes });
        return true;
      },
      updateConfig: vi.fn(),
      removeNode: vi.fn(),
    };

    render(ActionButtonBlock, {
      props: { workspace, router, config, nodeContext },
    });

    const runBtn = screen.getByTestId('action-button-run');
    // Double-click rapidly while in flight — double-submit lock must permit only one run!
    await fireEvent.click(runBtn);
    await fireEvent.click(runBtn);

    await vi.waitFor(() => {
      expect(inserted).toHaveLength(1);
    });
    expect(inserted[0]?.placement).toBe('below');
    expect(JSON.stringify(inserted[0]?.nodes)).toMatch(/\d{4}-\d{2}-\d{2}/);

    releaseCard();

    await vi.waitFor(() => {
      expect(screen.getByTestId('action-button-status')).toBeDefined();
    });
    expect(createSpy).toHaveBeenCalledTimes(1);
    const cards = await backend.cards(boardId);
    expect(cards.some((card) => card.title.includes('후속 작업'))).toBe(true);
  });

  it('says before a run where its steps act, and names no place the clicker cannot open', async () => {
    const { workspace, world, board } = await openFirstBoard();
    const shown = workspace.containers.find((container) => container.id === board.boardId);
    if (!shown) throw new Error('the board is listed');
    const config: ActionButtonConfig = {
      label: 'Add notes',
      actions: [
        { type: 'create_card', boardId: board.boardId, title: 'Notes' },
        { type: 'create_card', boardId: world.newId(), title: 'Elsewhere' },
        { type: 'open_target', targetKind: 'url', href: 'https://example.com/report' },
      ],
    };
    render(ActionButtonBlock, {
      props: { workspace, router: fakeRouter().router, config, nodeContext: { editable: false } },
    });
    const said = screen.getByTestId('action-button-destinations');
    expect(said.textContent).toContain(`Makes a card in ${shown.title}`);
    expect(said.textContent).toContain('Makes a card in a place you cannot open');
    expect(said.textContent).toContain('Opens example.com');
    expect(screen.getByTestId('action-button-run').getAttribute('aria-describedby')).toBe(said.id);
  });

  it('gives the focus back to the gear when its settings close', async () => {
    const { workspace, board } = await openFirstBoard();
    const config: ActionButtonConfig = {
      label: 'Go',
      actions: [{ type: 'create_card', boardId: board.boardId, title: 'Card' }],
    };
    render(ActionButtonBlock, {
      props: {
        workspace,
        router: fakeRouter().router,
        config,
        nodeContext: { editable: true, updateConfig: vi.fn(), removeNode: vi.fn() },
      },
    });
    const gear = screen.getByTestId('action-button-configure');
    await fireEvent.click(gear);
    expect(gear.getAttribute('aria-expanded')).toBe('true');
    await fireEvent.keyDown(screen.getByTestId('action-button-label-input'), { key: 'Escape' });
    await vi.waitFor(() => {
      expect(document.activeElement).toBe(gear);
    });
    expect(gear.getAttribute('aria-expanded')).toBe('false');
  });

  it('surfaces ProblemDetails error cleanly and allows editing button config via popover', async () => {
    const { workspace, world } = await openFirstBoard();
    const { router } = fakeRouter();
    const updateConfig = vi.fn<NonNullable<ActionButtonNodeContext['updateConfig']>>();

    const config: ActionButtonConfig = {
      label: 'Create in missing board',
      icon: 'plus',
      actions: [{ type: 'create_card', boardId: world.newId(), title: 'Should fail' }],
    };

    render(ActionButtonBlock, {
      props: {
        workspace,
        router,
        config,
        nodeContext: { editable: true, updateConfig, removeNode: vi.fn() },
      },
    });

    await fireEvent.click(screen.getByTestId('action-button-run'));
    await vi.waitFor(() => {
      expect(screen.getByTestId('action-button-error')).toBeDefined();
    });

    // Open config popover, update label, and save.
    await fireEvent.click(screen.getByTestId('action-button-configure'));
    const labelInput = screen.getByTestId('action-button-label-input');
    await fireEvent.input(labelInput, { target: { value: 'Renamed Action' } });
    // Switch step 0 to insert_blocks so it validates cleanly.
    const stepType = screen.getByTestId('action-button-step-type');
    await fireEvent.change(stepType, { target: { value: 'insert_blocks' } });
    await fireEvent.click(screen.getByTestId('action-button-save'));

    expect(updateConfig).toHaveBeenCalledTimes(1);
    expect(updateConfig.mock.calls[0]?.[0]?.label).toBe('Renamed Action');
  });
});
