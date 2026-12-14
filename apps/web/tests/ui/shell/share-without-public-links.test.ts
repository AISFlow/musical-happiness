/**
 * Regression coverage for separating public-link sharing (`canShare`) from
 * member/role management (`canManageRoles`) and visibility (`canManageVisibility`).
 *
 * When a server or organization disables public links, container admins receive
 * `canShare: false` while keeping `canManageRoles: true` and `canManageVisibility: true`:
 * board Share/Members controls, `<ShareDialog>` member & visibility management, and
 * board Automations must remain available while public links/forms stay hidden.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import BoardPage from '../../../src/app/BoardPage.svelte';
import JournalPage from '../../../src/app/JournalPage.svelte';
import { Router } from '../../../src/app/router.svelte.ts';
import TopBar from '$lib/features/shell/TopBar.svelte';
import { containerBarToolsOf } from '$lib/features/shell/container-bar-tools.svelte.ts';
import type { ContainerPermissions } from '$lib/state/backend.ts';

import { openFirstBoard, setup } from '../../state/support.ts';

const ADMIN_NO_PUBLIC_LINKS: ContainerPermissions = {
  canEdit: true,
  canComment: true,
  canManageProperties: true,
  canManageVisibility: true,
  canManageRoles: true,
  canDelete: true,
  canShare: false,
  canManageOthersComments: true,
};

const WORKSPACE_ADMIN_ONLY: ContainerPermissions = {
  canEdit: true,
  canComment: true,
  canManageProperties: true,
  canManageVisibility: false,
  canManageRoles: true,
  canDelete: true,
  canShare: false,
  canManageOthersComments: false,
};

const EDITOR_ONLY: ContainerPermissions = {
  canEdit: true,
  canComment: true,
  canManageProperties: true,
  canManageVisibility: false,
  canManageRoles: false,
  canDelete: false,
  canShare: false,
  canManageOthersComments: false,
};

beforeEach(() => {
  history.replaceState(null, '', '/');
  document.body.style.pointerEvents = '';
});

afterEach(async () => {
  vi.unstubAllGlobals();
  cleanup();
  await new Promise((resolve) => setTimeout(resolve, 30));
});

function stubResizeObserver(): void {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe = vi.fn();
      unobserve = vi.fn();
      disconnect = vi.fn();
    },
  );
}

describe('board TopBar and ShareDialog when public links are disabled', () => {
  it('keeps the Share button, member management, and visibility controls while hiding public links', async () => {
    const { workspace, backend, board } = await openFirstBoard();
    board.permissions = { ...ADMIN_NO_PUBLIC_LINKS };
    const publicLinkSpy = vi.spyOn(backend, 'publicLink');

    render(TopBar, {
      props: {
        workspace,
        containerId: board.boardId,
        sharedHref: (id: string, token: string) => `/shared/${id}?r=${token}`,
        menuButton: false,
        onOpenSidebar: () => undefined,
      },
    });

    const shareButton = screen.getByTestId('share-board');
    expect(shareButton).toBeInTheDocument();
    await fireEvent.click(shareButton);

    const dialog = await screen.findByTestId('share-dialog');
    expect(dialog).toBeInTheDocument();
    // Member management and visibility stay editable.
    expect(screen.getByTestId('share-members')).toBeInTheDocument();
    expect(screen.getByTestId('share-search')).toBeInTheDocument();
    expect(screen.getByTestId('share-open')).toBeInTheDocument();
    // Public links and forms stay hidden and unrequested.
    expect(screen.queryByTestId('share-public-section')).toBeNull();
    expect(publicLinkSpy).not.toHaveBeenCalled();
  });

  it('allows member management without visibility toggles when canManageRoles is true and canManageVisibility is false', async () => {
    const { workspace, backend, board } = await openFirstBoard();
    board.permissions = { ...WORKSPACE_ADMIN_ONLY };
    const publicLinkSpy = vi.spyOn(backend, 'publicLink');

    render(TopBar, {
      props: {
        workspace,
        containerId: board.boardId,
        sharedHref: (id: string, token: string) => `/shared/${id}?r=${token}`,
        menuButton: false,
        onOpenSidebar: () => undefined,
      },
    });

    await fireEvent.click(screen.getByTestId('share-board'));
    await screen.findByTestId('share-dialog');
    expect(screen.getByTestId('share-members')).toBeInTheDocument();
    expect(screen.getByTestId('share-search')).toBeInTheDocument();
    expect(screen.queryByTestId('share-open')).toBeNull();
    expect(screen.queryByTestId('share-public-section')).toBeNull();
    expect(publicLinkSpy).not.toHaveBeenCalled();
  });
});

describe('BoardPage automations when public links are disabled', () => {
  async function openBoardMoreMenu(permissions: ContainerPermissions): Promise<() => void> {
    stubResizeObserver();
    const { workspace, backend, world, board } = await openFirstBoard();
    const first = board.orderedViews[0];
    if (!first) throw new Error('expected a view');

    Object.assign(backend, {
      boardAutomations: () =>
        Promise.resolve({
          list: () => Promise.resolve([]),
        }),
    });
    board.permissions = { ...permissions };

    history.replaceState(null, '', `/w/${world.workspace.id}/boards/${board.boardId}/${first.id}`);
    const router = new Router('');
    const stop = router.listen();

    render(BoardPage, { workspace, router });
    await screen.findByTestId('board-page');
    board.permissions = { ...permissions };

    const trigger = screen.getByTestId('view-header').querySelector('[data-tool="more"]');
    if (!(trigger instanceof HTMLElement)) throw new Error('no "…" in the header');
    await fireEvent.pointerDown(trigger, { button: 0, ctrlKey: false, pointerType: 'mouse' });
    await fireEvent.click(trigger, { detail: 1 });
    await waitFor(() => {
      expect(document.querySelector('[role="menu"]')).not.toBeNull();
    });
    return stop;
  }

  it('offers board Automations when canManageRoles is true even with canShare false', async () => {
    const stop = await openBoardMoreMenu(ADMIN_NO_PUBLIC_LINKS);
    try {
      expect(document.querySelector('[data-action="automations"]')).not.toBeNull();
    } finally {
      stop();
    }
  });

  it('omits board Automations when canManageRoles is false', async () => {
    const stop = await openBoardMoreMenu(EDITOR_ONLY);
    try {
      expect(document.querySelector('[data-action="automations"]')).toBeNull();
    } finally {
      stop();
    }
  });
});

describe('JournalPage ShareDialog when public links are disabled', () => {
  it('keeps member and visibility management editable while hiding public links', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected journals api');
    const journal = await api.createJournal(world.workspace.id, { title: 'Team Journal' });
    const publicLinkSpy = vi.spyOn(workspace.backend, 'publicLink');
    const realContainer = workspace.backend.container.bind(workspace.backend);
    vi.spyOn(workspace.backend, 'container').mockImplementation(async (id) => ({
      ...(await realContainer(id)),
      permissions: ADMIN_NO_PUBLIC_LINKS,
    }));
    vi.spyOn(workspace.backend, 'myPermissions').mockResolvedValue(ADMIN_NO_PUBLIC_LINKS);

    history.replaceState(null, '', `/w/${world.workspace.id}/journals/${journal.id}`);
    const router = new Router('');
    const stop = router.listen();

    try {
      render(JournalPage, { workspace, router });
      await screen.findByTestId('journal-page');
      const tools = containerBarToolsOf(workspace, journal.id);
      expect(tools?.share?.label).toBe('Share');
      tools?.share?.onOpen();
      await screen.findByTestId('share-dialog');
      expect(screen.getByTestId('share-search')).toBeInTheDocument();
      expect(screen.getByTestId('share-open')).toBeInTheDocument();
      expect(screen.queryByTestId('share-public-section')).toBeNull();
      expect(publicLinkSpy).not.toHaveBeenCalled();
    } finally {
      stop();
    }
  });
});
