/**
 * Leaving a board or a wiki one is a member of: offered in the sidebar's menu of one
 * somebody else made in a shared workspace, asked first, and done by the server; a
 * refusal (the last admin) is said in the dialog, which stays open.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import LeaveContainerDialog from '$lib/features/shell/LeaveContainerDialog.svelte';
import { containerActions, type SidebarMenus } from '$lib/features/shell/sidebar-actions.ts';
import type { Container } from '$lib/logic/wire.ts';
import { BackendError } from '$lib/state/problems.ts';
import { firstKanban } from '$lib/state/workspace-entry.ts';

import { setup } from '../../state/support.ts';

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
