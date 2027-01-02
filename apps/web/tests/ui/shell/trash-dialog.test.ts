/**
 * `TrashDialog`: verifies active org retention rendering for both finite days and
 * indefinite (`null`) retention (ENTERPRISE).
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import SidebarDialogs from '$lib/features/shell/SidebarDialogs.svelte';
import TrashDialog from '$lib/features/shell/TrashDialog.svelte';
import { BackendError, type DeletedDavItem } from '$lib/state/backend.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { loadTemplates, seedWorld } from '$lib/state/memory/seed.ts';
import { DavTrash, davTrash, type Trash } from '$lib/state/trash.svelte.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(cleanup);

async function makeWorkspace(retentionDays: number | null) {
  const { world, readerId } = seedWorld(await loadTemplates());
  const backend = new MemoryBackend(world, readerId);
  const workspace = new Workspace({ backend, locale: () => 'en' });
  await workspace.load();
  if (workspace.info) {
    workspace.info = { ...workspace.info, trashRetentionDays: retentionDays };
  }
  return workspace;
}

function makeTrash(extra: Record<string, unknown> = {}): Trash {
  return {
    items: [
      {
        id: 'item-1',
        title: 'Archived Board',
        deletedAt: Date.now() - 2 * 24 * 60 * 60 * 1000,
        deletedBy: '',
      },
    ],
    status: 'ready',
    hasMore: false,
    restoring: [],
    purging: [],
    emptying: false,
    canPurge: false,
    canEmpty: false,
    open: () => Promise.resolve(),
    more: () => Promise.resolve(),
    retry: () => Promise.resolve(),
    restore: () => Promise.resolve(true),
    purge: () => Promise.resolve(true),
    emptyAll: () => Promise.resolve(undefined),
    ...extra,
  } as unknown as Trash;
}

function makeDavTrash(extra: Record<string, unknown> = {}): DavTrash {
  return {
    items: [],
    status: 'ready',
    hasMore: false,
    restoring: [],
    purging: [],
    restoreProblem: undefined,
    scope: 'workspace',
    clearsOnEmpty: true,
    clear: vi.fn(),
    read: vi.fn(() => Promise.resolve()),
    ...extra,
  } as unknown as DavTrash;
}

const davFile = (name: string): DeletedDavItem => ({
  id: `dav-${name}`,
  name: `${name}.pdf`,
  kind: 'resource',
  size: 100,
  below: 0,
  deletedAt: Date.now() - 1000,
  deletedBy: '',
  parentDeleted: false,
});

describe('TrashDialog retention display', () => {
  it('renders finite days left from active org retention', async () => {
    const workspace = await makeWorkspace(14);
    expect(workspace.trashRetentionDays).toBe(14);
    render(TrashDialog, {
      props: {
        open: true,
        trash: makeTrash(),
        workspace,
        title: 'Trash',
        description: 'Items in the trash are permanently deleted after 14 days.',
        untitled: '(Untitled)',
        testId: 'board-trash',
      },
    });
    expect(screen.getByTestId('trash-days-left')).toHaveTextContent('12 days left');
  });

  it('says what a restore leaves off, however long the trash keeps', async () => {
    for (const retentionDays of [14, null]) {
      const workspace = await makeWorkspace(retentionDays);
      render(SidebarDialogs, {
        props: {
          workspace,
          access: undefined,
          peopleOpen: false,
          trash: makeTrash(),
          trashOpen: true,
          naming: { mode: 'create' },
          namingOpen: false,
          onSubmitName: vi.fn(),
          asked: undefined,
          askOpen: false,
          onConfirmDelete: vi.fn(),
          copyingContainer: undefined,
          copyOpen: false,
          onCopiedToWorkspace: vi.fn(),
        },
      });
      const said = await screen.findByText(/public site, share link and intake form turned off/);
      expect(said).toBeVisible();
      cleanup();
    }
  });

  it('renders indefinite retention cleanly when org retention is null', async () => {
    const workspace = await makeWorkspace(null);
    expect(workspace.trashRetentionDays).toBeNull();
    render(TrashDialog, {
      props: {
        open: true,
        trash: makeTrash(),
        workspace,
        title: 'Trash',
        description: 'Items in the trash are kept indefinitely.',
        untitled: '(Untitled)',
        testId: 'board-trash',
      },
    });
    expect(screen.getByTestId('trash-days-left')).toHaveTextContent('Kept indefinitely');
  });
});

describe('the WebDAV trash: its scope, emptying it, and stale reads', () => {
  it('uses workspace scope for personal space and shared admins, personal scope for non-admins', async () => {
    const workspace = await makeWorkspace(30);
    if (!workspace.info) throw new Error('expected workspace info');

    workspace.info = { ...workspace.info, kind: 'personal', role: 'member' };
    const own = davTrash(workspace);
    expect(own.scope).toBe('workspace');
    expect(own.clearsOnEmpty).toBe(true);

    workspace.info = { ...workspace.info, kind: 'shared', role: 'admin' };
    const admin = davTrash(workspace);
    expect(admin.scope).toBe('workspace');
    expect(admin.clearsOnEmpty).toBe(true);

    workspace.info = { ...workspace.info, kind: 'shared', role: 'member' };
    const member = davTrash(workspace);
    expect(member.scope).toBe('personal');
    expect(member.clearsOnEmpty).toBe(false);
  });

  it("lists and restores an admin's own drive in the workspace scope, as the server does", async () => {
    const { world, readerId } = seedWorld(await loadTemplates());
    const backend = new MemoryBackend(world, readerId);
    const workspace = new Workspace({ backend, locale: () => 'en' });
    await workspace.load();
    const workspaceId = workspace.info?.id ?? '';
    const thesis = { ...davFile('thesis'), deletedBy: readerId };
    world.deletedDavNodes.set(`personal:${readerId}`, [thesis]);
    const listed = await backend.deletedDavNodes(workspaceId, 'workspace');
    expect(listed.map((item) => item.name)).toEqual(['thesis.pdf']);
    await backend.restoreDeletedDavNode(workspaceId, thesis.id, 'workspace');
    expect(await backend.deletedDavNodes(workspaceId, 'personal')).toEqual([]);
  });

  it('filters out concurrently purged or restored items when an earlier read resolves', async () => {
    const workspace = await makeWorkspace(30);
    let resolveRead: ((items: DeletedDavItem[]) => void) | undefined;
    workspace.backend.deletedDavNodes = vi.fn(
      () =>
        new Promise<DeletedDavItem[]>((resolve) => {
          resolveRead = resolve;
        }),
    );
    workspace.backend.purgeDeletedDavNode = vi.fn(() => Promise.resolve());

    const dav = new DavTrash(workspace, 'workspace');
    const pendingRead = dav.read();
    await dav.purge('dav-a');
    resolveRead?.([davFile('a'), davFile('b')]);
    await pendingRead;

    expect(dav.items.map((item) => item.id)).toEqual(['dav-b']);
  });

  it('only clears davTrash on Empty trash when backend clears its scope; reloads otherwise', async () => {
    const workspace = await makeWorkspace(30);
    const clearAdmin = vi.fn();
    const readAdmin = vi.fn(() => Promise.resolve());
    const adminDav = makeDavTrash({ clear: clearAdmin, read: readAdmin });

    const empty = vi.fn(() => Promise.resolve(true));
    const trash = makeTrash({ canEmpty: true, empty });

    render(TrashDialog, {
      props: {
        open: true,
        trash,
        davTrash: adminDav,
        workspace,
        title: 'Trash',
        description: 'Desc',
        untitled: '(Untitled)',
        testId: 'board-trash',
      },
    });
    await fireEvent.click(screen.getByTestId('trash-empty-button'));
    await fireEvent.click(screen.getByTestId('trash-empty-confirm-submit'));
    await waitFor(() => {
      expect(clearAdmin).toHaveBeenCalledOnce();
    });
    expect(readAdmin).not.toHaveBeenCalled();

    cleanup();
    const clearMember = vi.fn();
    const readMember = vi.fn(() => Promise.resolve());
    const memberDav = makeDavTrash({
      scope: 'personal',
      clearsOnEmpty: false,
      clear: clearMember,
      read: readMember,
    });
    render(TrashDialog, {
      props: {
        open: true,
        trash,
        davTrash: memberDav,
        workspace,
        title: 'Trash',
        description: 'Desc',
        untitled: '(Untitled)',
        testId: 'board-trash',
      },
    });
    await fireEvent.click(screen.getByTestId('trash-empty-button'));
    await fireEvent.click(screen.getByTestId('trash-empty-confirm-submit'));
    await waitFor(() => {
      expect(readMember).toHaveBeenCalledOnce();
    });
    expect(clearMember).not.toHaveBeenCalled();
  });
});

describe('TrashDialog opened again (substitute review on #287, Major)', () => {
  const props = (trash: Trash, dav: DavTrash, open: boolean) => ({
    open,
    trash,
    davTrash: dav,
    title: 'Trash',
    description: 'Desc',
    untitled: '(Untitled)',
    testId: 'board-trash',
  });

  it('starts on the first tab with nothing asked, however the last opening was closed', async () => {
    const workspace = await makeWorkspace(30);
    const opened = () =>
      props(makeTrash({ canEmpty: true }), makeDavTrash({ items: [], status: 'idle' }), true);
    const { rerender } = render(TrashDialog, { props: { ...opened(), workspace } });
    const leaveAsked = async (): Promise<void> => {
      await fireEvent.click(screen.getByTestId('trash-empty-button'));
      await fireEvent.click(screen.getByTestId('trash-tab-files'));
      expect(screen.getByTestId('trash-tab-files')).toHaveAttribute('aria-selected', 'true');
      expect(screen.getByTestId('trash-empty-confirm')).toBeInTheDocument();
    };
    const expectFresh = (): void => {
      expect(screen.getByTestId('trash-tab-items')).toHaveAttribute('aria-selected', 'true');
      expect(screen.queryByTestId('trash-empty-confirm')).not.toBeInTheDocument();
      expect(screen.getByTestId('trash-items')).toBeInTheDocument();
    };

    // Closed by its own "Close", which bits-ui does not report as a change of `open`.
    await leaveAsked();
    const footer = document.querySelector<HTMLElement>('[data-slot="dialog-footer"]');
    if (!footer) throw new Error('expected the footer of the dialog');
    await fireEvent.click(within(footer).getByRole('button', { name: 'Close' }));
    await rerender({ ...opened(), workspace });
    expectFresh();

    // Closed by the page that opened it (a wiki page left, the back button).
    await leaveAsked();
    await rerender({ ...opened(), open: false, workspace });
    await rerender({ ...opened(), workspace });
    expectFresh();
  });
});

describe('the focus in the trash, which goes with the button pressed', () => {
  // As in a browser, where what is shown has a size: the dialog then puts a focus that went
  // with its row on its first button ("Items"), before the trash can place it.
  beforeEach(() => {
    vi.spyOn(Element.prototype, 'getClientRects').mockReturnValue([
      new DOMRect(0, 0, 1, 1),
    ] as unknown as DOMRectList);
  });
  afterEach(() => vi.restoreAllMocks());

  /** What is asked of the files, each answered as the test lets it. */
  const asked = new Map<string, (refusal?: BackendError) => void>();
  const later = (_workspaceId: string, id: string) =>
    new Promise<void>((resolve, reject) => {
      asked.set(id, (refusal) => {
        if (refusal) reject(refusal);
        else resolve();
      });
    });
  /** Answers what is asked of a file, and waits a turn: a focus that is to be placed then has been. */
  async function answer(name: string, refusal?: BackendError): Promise<void> {
    asked.get(`dav-${name}`)?.(refusal);
    await new Promise((resolve) => setTimeout(resolve));
  }

  /** The tab of the files, over a trash of these. */
  async function filesShown(...names: string[]) {
    const workspace = await makeWorkspace(30);
    workspace.backend.deletedDavNodes = () => Promise.resolve(names.map(davFile));
    workspace.backend.restoreDeletedDavNode = later;
    workspace.backend.purgeDeletedDavNode = later;
    const opened = () => ({
      open: true,
      trash: makeTrash(),
      davTrash: new DavTrash(workspace, 'workspace'),
      workspace,
      title: 'Trash',
      description: 'Desc',
      untitled: '(Untitled)',
      testId: 'board-trash',
    });
    const props = opened();
    const { rerender, unmount } = render(TrashDialog, { props });
    const showFiles = async (): Promise<void> => {
      await fireEvent.click(screen.getByTestId('trash-tab-files'));
      await screen.findByTestId('trash-dav-items');
    };
    await showFiles();
    const close = () => rerender({ ...props, open: false });
    const openAgain = () => rerender(opened()).then(showFiles);
    return { unmount, close, openAgain };
  }
  const button = (name: string) => screen.getByRole('button', { name });
  async function press(name: string): Promise<void> {
    button(name).focus();
    await fireEvent.click(button(name));
  }
  const expectClose = (): void => {
    expect(document.activeElement?.closest('[data-slot="dialog-footer"]')).not.toBeNull();
    expect(document.activeElement).toHaveTextContent('Close');
  };

  it('is on the row in the place of a file brought back, and on "Close" after the last', async () => {
    await filesShown('a', 'b', 'c', 'd');
    for (const [name, next] of [
      ['c', 'd'],
      ['d', 'b'],
      ['b', 'a'],
    ] as const) {
      await press(`Restore ${name}.pdf`);
      await answer(name);
      expect(button(`Restore ${next}.pdf`)).toHaveFocus();
    }
    await press('Restore a.pdf');
    await answer('a');
    expectClose();
  });

  it('passes over no row for one above that asks about its deletion', async () => {
    await filesShown('a', 'b', 'c', 'd');
    await press('Delete permanently: a.pdf');
    await press('Restore b.pdf');
    await answer('b');
    expect(button('Restore c.pdf')).toHaveFocus();
  });

  it('is on the row in the place where one above has left meanwhile', async () => {
    await filesShown('a', 'b', 'c', 'd', 'e');
    await press('Delete permanently: a.pdf');
    await press('Confirm permanent delete');
    await press('Restore c.pdf');
    await answer('a');
    await answer('c');
    expect(button('Restore d.pdf')).toHaveFocus();
  });

  it('is on no button that is off, of two brought back at once with the later answered first', async () => {
    await filesShown('a', 'b', 'c');
    await press('Restore a.pdf');
    await press('Restore b.pdf');
    await answer('b');
    expect(button('Restore a.pdf')).toBeDisabled();
    expect(button('Restore c.pdf')).toHaveFocus();
    await answer('a');
    expect(button('Restore c.pdf')).toHaveFocus();

    cleanup();
    await filesShown('a', 'b');
    await press('Restore a.pdf');
    await press('Restore b.pdf');
    await answer('b');
    expectClose();
  });

  it('is not taken for the reader’s where the dialog moved it as another row left', async () => {
    await filesShown('a', 'b', 'c');
    await press('Restore a.pdf');
    await press('Delete permanently: b.pdf');
    await press('Confirm permanent delete');
    await answer('b');
    expect(screen.getByTestId('trash-tab-items')).toHaveFocus();
    await answer('a');
    expect(button('Restore c.pdf')).toHaveFocus();
  });

  it('stays where the reader went while a file is brought back', async () => {
    await filesShown('a', 'b', 'c');
    await press('Restore b.pdf');
    button('Delete permanently: a.pdf').focus();
    await answer('b');
    expect(screen.queryByText('b.pdf')).not.toBeInTheDocument();
    expect(button('Delete permanently: a.pdf')).toHaveFocus();
  });

  it('is on its own button again where a file could not be brought back', async () => {
    await filesShown('a', 'b');
    await press('Restore b.pdf');
    // Chromium takes it from a button that is turned off; jsdom leaves it there.
    button('Restore b.pdf').blur();
    await answer('b', new BackendError(409, { reason: 'name_conflict' }));
    expect(button('Restore b.pdf')).toHaveFocus();
  });

  it('is on no row of the other tab, gone to by a press that takes no focus (Safari)', async () => {
    await filesShown('a', 'b');
    await press('Restore a.pdf');
    await fireEvent.click(screen.getByTestId('trash-tab-items'));
    await answer('a');
    expect(button('Restore Archived Board')).not.toHaveFocus();
  });

  it('is left alone, and listened to no more, once the dialog is closed or gone', async () => {
    const heard = vi.spyOn(document, 'addEventListener');
    const unheard = vi.spyOn(document, 'removeEventListener');
    const { close, openAgain, unmount } = await filesShown('a', 'b');
    const outside = document.body.appendChild(document.createElement('button'));
    await press('Restore a.pdf');
    await fireEvent.keyDown(document, { key: 'Escape' });
    outside.focus();
    // Answered while the dialog is still on its way out.
    expect(screen.getByTestId('board-trash')).toHaveAttribute('data-state', 'closed');
    await answer('a');
    expect(outside).toHaveFocus();
    outside.remove();

    await close();
    await openAgain();
    await press('Restore a.pdf');
    await close();
    await openAgain();
    screen.getByTestId('trash-tab-files').focus();
    await answer('a');
    expect(screen.getByTestId('trash-tab-files')).toHaveFocus();

    await press('Restore b.pdf');
    unmount();
    const gone = unheard.mock.calls.map(([, listener]) => listener);
    const left = heard.mock.calls.filter(
      ([type, listener]) => type === 'focusin' && !gone.includes(listener),
    );
    expect(left).toEqual([]);
  });

  it('is on "Cancel" once a deletion for good is asked about, and back on the bin after it', async () => {
    await filesShown('a', 'b');
    await press('Delete permanently: b.pdf');
    expect(button('Cancel')).toHaveFocus();
    // Said with the focus: of which file it is asked.
    const question = screen.getByRole('group', { name: 'Delete permanently: b.pdf' });
    expect(question).toContainElement(button('Cancel'));
    await press('Cancel');
    expect(button('Delete permanently: b.pdf')).toHaveFocus();
  });
});
