/**
 * Leaving a board or a wiki one is a member of: offered in the sidebar's menu of one
 * somebody else made in a shared workspace, asked first, and done by the server; a
 * refusal (the last admin) is said in the dialog, which stays open.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import LeaveContainerDialog from '$lib/features/shell/LeaveContainerDialog.svelte';
import Sidebar from '$lib/features/shell/Sidebar.svelte';
import { containerActions, type SidebarMenus } from '$lib/features/shell/sidebar-actions.ts';
import type { ContainerPlace } from '$lib/logic/urls.ts';
import type { Container } from '$lib/logic/wire.ts';
import { noteMembership, readerOf } from '$lib/state/memberships.svelte.ts';
import { openToJoinOf } from '$lib/state/order.ts';
import { BackendError } from '$lib/state/problems.ts';
import { firstKanban } from '$lib/state/workspace-entry.ts';

import { boardOpened, setup } from '../../state/support.ts';

afterEach(cleanup);

/** A board of the shared workspace another person made, with the reader an editor of it. */
async function sharedBoard() {
  const made = setup();
  const shared = (await made.backend.workspaces()).find((one) => one.kind !== 'personal');
  if (!shared) throw new Error('no shared workspace');
  await made.workspace.load(shared.id);
  const { board } = await made.other.createBoard(
    shared.id,
    { title: 'Their plans' },
    firstKanban([], 'Board'),
  );
  await made.other.addMember(board.id, made.backend.userId, 'editor');
  return { ...made, board, workspaceId: shared.id };
}

function menusOf(workspace: SidebarMenus['workspace'], onLeave = vi.fn()): SidebarMenus {
  return {
    workspace,
    guest: false,
    containerId: undefined,
    canDeleteOpenContainer: false,
    onNewCategory: vi.fn(),
    onRenameCategory: vi.fn(),
    onDeleteCategory: vi.fn(),
    onDeleteContainer: vi.fn(),
    onTemplateFromBoard: vi.fn(),
    onDuplicateContainer: vi.fn(),
    onLeaveContainer: onLeave,
  };
}

describe('the sidebar menu of a board', () => {
  it('offers to leave one somebody else made, and not one the reader made', async () => {
    const { workspace, backend, board, workspaceId } = await sharedBoard();
    const home = workspace.categories[0];
    if (!home) throw new Error('no category');
    const onLeave = vi.fn();
    const theirs = containerActions(menusOf(workspace, onLeave), board, home);
    const leave = theirs.find((action) => action.id === 'leave');
    expect(leave?.label).toBe('Leave board');
    leave?.run?.();
    expect(onLeave).toHaveBeenCalledExactlyOnceWith(board);

    const { board: mine } = await backend.createBoard(
      workspaceId,
      { title: 'Mine' },
      firstKanban([], 'Board'),
    );
    const own = containerActions(menusOf(workspace), mine, home);
    expect(own.some((action) => action.id === 'leave')).toBe(false);
  });

  it('does not offer Leave when membership is known to be inherited-only', async () => {
    const { workspace, backend, board } = await sharedBoard();
    const home = workspace.categories[0];
    if (!home) throw new Error('no category');
    noteMembership(workspace, board.id, [
      {
        containerId: board.id,
        userId: backend.userId,
        role: 'editor',
        inheritedRole: 'editor',
        synthetic: true,
      },
    ]);
    const actions = containerActions(menusOf(workspace), board, home);
    expect(actions.some((action) => action.id === 'leave')).toBe(false);
  });
});

describe('leaving an open board in MemoryBackend', () => {
  it('unfiles the board from categories, clears cached membership, and returns it to open-to-join', async () => {
    const made = setup();
    const shared = (await made.backend.workspaces()).find((one) => one.kind !== 'personal');
    if (!shared) throw new Error('no shared workspace');
    await made.workspace.load(shared.id);
    const { board } = await made.other.createBoard(
      shared.id,
      { title: 'Open Commons', visibility: 'open' },
      firstKanban([], 'Board'),
    );
    await made.backend.joinContainer(board.id);
    const joinedMembers = await made.backend.members(board.id);
    noteMembership(made.workspace, board.id, joinedMembers);
    await made.workspace.load(shared.id);

    expect(
      made.workspace.sidebar.some((entry) => entry.containers.some((c) => c.id === board.id)),
    ).toBe(true);

    await made.workspace.leaveContainer(board.id);

    // Unfiled from user's categories in MemoryBackend and evicted from cached membership.
    expect(made.workspace.categories.some((cat) => cat.containerIds.includes(board.id))).toBe(
      false,
    );
    expect(readerOf(made.workspace).memberOf.has(board.id)).toBe(false);
    expect(
      made.workspace.sidebar.some((entry) => entry.containers.some((c) => c.id === board.id)),
    ).toBe(false);
    const waiting = openToJoinOf(
      made.workspace.categories,
      made.workspace.containers,
      made.workspace.locale,
      readerOf(made.workspace),
    );
    expect(waiting.some((c) => c.id === board.id)).toBe(true);
  });
});

describe('leaving a board', () => {
  function show(made: Awaited<ReturnType<typeof sharedBoard>>, onLeft = vi.fn()) {
    render(LeaveContainerDialog, {
      props: { open: true, workspace: made.workspace, container: made.board, onLeft },
    });
    return onLeft;
  }

  it('says what follows, and ends the membership once confirmed', async () => {
    const made = await sharedBoard();
    const onLeft = show(made);
    expect(screen.getByText('Leave Their plans?')).toBeTruthy();
    await fireEvent.click(screen.getByTestId('leave-container-confirm'));
    await waitFor(() => {
      expect(onLeft).toHaveBeenCalledExactlyOnceWith(made.board);
    });
    const members = await made.other.members(made.board.id);
    expect(members.some((one) => one.userId === made.backend.userId)).toBe(false);
  });

  it('keeps the dialog open and says why when the last admin may not leave', async () => {
    const made = await sharedBoard();
    made.backend.failNext(
      'leaveContainer',
      new BackendError(409, { detail: 'last admin', reason: 'last_admin' }),
    );
    const onLeft = show(made);
    await fireEvent.click(screen.getByTestId('leave-container-confirm'));
    expect((await screen.findByTestId('leave-container-problem')).textContent.trim()).toBe(
      "You are this board's last admin, so you cannot leave it. Make another member an admin first.",
    );
    expect(screen.getByTestId('leave-container-dialog')).toBeTruthy();
    expect(onLeft).not.toHaveBeenCalled();
  });
});

describe('a container that is not a board or a wiki', () => {
  it('is not offered to be left', async () => {
    const { workspace, board } = await sharedBoard();
    const home = workspace.categories[0];
    if (!home) throw new Error('no category');
    const course: Container = { ...board, kind: 'course' };
    const actions = containerActions(menusOf(workspace), course, home);
    expect(actions.some((action) => action.id === 'leave')).toBe(false);
  });
});

describe('leaving the only remaining container in Sidebar', () => {
  it('navigates to the workspace home route instead of staying stranded on the left container', async () => {
    const { workspace, backend, board, workspaceId } = await sharedBoard();
    // Remove every other container so `board` is the sole container in the sidebar.
    for (const existing of [...workspace.containers]) {
      if (existing.id !== board.id) await backend.deleteContainer(existing.id);
    }
    await workspace.load(workspaceId);
    expect(workspace.sidebar.flatMap((entry) => entry.containers).map((c) => c.id)).toEqual([
      board.id,
    ]);

    const onOpenContainer = vi.fn();
    const onSwitchWorkspace = vi.fn();
    render(Sidebar, {
      props: {
        workspace,
        containerId: board.id,
        containerHref: (place: ContainerPlace) => `/w/${place.workspaceId}/boards/${place.id}`,
        beside: true,
        onOpenContainer,
        onClose: vi.fn(),
        onAddBoard: vi.fn(),
        onOpenSettings: vi.fn(),
        onSwitchWorkspace,
      },
    });

    const row = document.querySelector(`[data-board="${board.id}"]`);
    const menuTrigger = row?.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]');
    if (!menuTrigger) throw new Error('no container menu trigger');
    await fireEvent.click(menuTrigger);
    await fireEvent.click(await screen.findByRole('menuitem', { name: 'Leave board' }));
    await fireEvent.click(await screen.findByTestId('leave-container-confirm'));

    await waitFor(() => {
      expect(onSwitchWorkspace).toHaveBeenCalledExactlyOnceWith(workspaceId);
    });
    expect(onOpenContainer).not.toHaveBeenCalled();
  });

  it('keeps the deleted sole container URL instead of navigating away so Undo can restore it', async () => {
    const { workspace, backend, workspaceId } = await sharedBoard();
    const { board: mine } = await backend.createBoard(
      workspaceId,
      { title: 'Sole Own Board' },
      firstKanban([], 'Board'),
    );
    for (const existing of [...workspace.containers]) {
      if (existing.id !== mine.id) await backend.deleteContainer(existing.id);
    }
    await workspace.load(workspaceId);
    await boardOpened(workspace, mine.id);
    expect(workspace.sidebar.flatMap((entry) => entry.containers).map((c) => c.id)).toEqual([
      mine.id,
    ]);

    const onOpenContainer = vi.fn();
    const onSwitchWorkspace = vi.fn();
    render(Sidebar, {
      props: {
        workspace,
        containerId: mine.id,
        containerHref: (place: ContainerPlace) => `/w/${place.workspaceId}/boards/${place.id}`,
        beside: true,
        onOpenContainer,
        onClose: vi.fn(),
        onAddBoard: vi.fn(),
        onOpenSettings: vi.fn(),
        onSwitchWorkspace,
      },
    });

    const row = document.querySelector(`[data-board="${mine.id}"]`);
    const menuTrigger = row?.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]');
    if (!menuTrigger) throw new Error('no container menu trigger');
    await fireEvent.click(menuTrigger);
    await fireEvent.click(await screen.findByRole('menuitem', { name: 'Delete board' }));
    const confirm = await screen.findByRole('alertdialog');
    await fireEvent.click(within(confirm).getByRole('button', { name: 'Delete' }));

    await waitFor(() => {
      expect(workspace.containers.some((one) => one.id === mine.id)).toBe(false);
    });
    expect(onOpenContainer).not.toHaveBeenCalled();
    expect(onSwitchWorkspace).not.toHaveBeenCalled();
  });
});
