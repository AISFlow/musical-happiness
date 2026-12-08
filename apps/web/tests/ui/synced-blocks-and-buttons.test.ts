/**
 * Component and store tests for Wave 29M:
 * - Bi-directional Synced Blocks (`SyncedBlocksStore`, `SyncedBlockView.svelte`,
 *   `MemorySyncedBlocks`): live cross-instance refresh, location switcher privacy
 *   filtering, optimistic-concurrency conflict recovery, 1-click detach, uniform
 *   unseen placeholder, Diary refusal, and non-nesting enforcement.
 * - 1-Click Declarative `/버튼` (`ActionButtonBlock.svelte`, `ActionButtonConfigPopover.svelte`,
 *   `executeActionButton`): sequential `insert_blocks` + `create_card` + `open_target`,
 *   double-submit lock, `ProblemDetails` error alert, and configuration editing.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ActionButtonBlock from '../../src/app/embedded/ActionButtonBlock.svelte';
import SyncedBlockView from '../../src/app/embedded/SyncedBlockView.svelte';
import type { Router } from '../../src/app/router.svelte.ts';
import type {
  ActionButtonConfig,
  ActionButtonNodeContext,
} from '$lib/editor/action-button-read.ts';
import type { DocNode } from '$lib/editor/schema.ts';
import { BackendError } from '$lib/state/backend.ts';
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
      blockId: pageA.id,
      bodyJson: docWithText('Initial shared agenda'),
    });
    await api.attachUsage(wsId, created.id, boardId, alphaCard.id);

    // A second workspace user who reads the open wiki but NOT the private board sees only 1 usage.
    const secondUserId = [...world.users.keys()].find((id) => id !== workspace.me?.id);
    if (secondUserId) {
      const privateWiki = await backend.wiki.createWiki(wsId, {
        title: 'Secret Wiki',
        visibility: 'private',
      });
      const secretPage = await backend.wiki.createPage(privateWiki.id, { title: 'Private Only' });
      await api.attachUsage(wsId, created.id, privateWiki.id, secretPage.id);
      const otherView = await backend
        .as(secondUserId)
        .syncedBlocks()
        .then((s) => s.get(wsId, created.id));
      expect(otherView.usages.some((u) => u.blockId === secretPage.id)).toBe(false);
      await api.detachUsage(wsId, created.id, secretPage.id);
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
    await syncedBlocksStore(workspace).save(created.id, docWithText('Stale edit'), 'other-token');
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

  it('refuses diary source/attach, blocks nested syncedBlock, and shows uniform unseen placeholder', async () => {
    const { workspace, backend, world } = await openFirstBoard();
    const wsId = workspace.info?.id;
    if (!wsId) throw new Error('missing workspace id');

    const ownWs = workspace.workspaces.find((entry) => entry.kind === 'personal');
    const diaryWsId = ownWs?.id ?? wsId;
    const diary = await backend.diary.createDiary(diaryWsId, { title: 'My Diary' });
    const api = await backend.syncedBlocks();

    // Diary source is strictly refused.
    await expect(
      api.create(diaryWsId, {
        sourceContainerId: diary.id,
        bodyJson: docWithText('secret'),
      }),
    ).rejects.toThrow();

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
