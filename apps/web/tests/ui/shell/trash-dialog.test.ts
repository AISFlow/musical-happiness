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

  /** The tab of the files, over a trash of these. */
  async function filesShown(...names: string[]) {
    const workspace = await makeWorkspace(30);
    workspace.backend.deletedDavNodes = () => Promise.resolve(names.map(davFile));
    const restoreDeletedDavNode = vi.fn(() => Promise.resolve());
    workspace.backend.restoreDeletedDavNode = restoreDeletedDavNode;
    render(TrashDialog, {
      props: {
        open: true,
        trash: makeTrash(),
        davTrash: new DavTrash(workspace, 'workspace'),
        workspace,
        title: 'Trash',
        description: 'Desc',
        untitled: '(Untitled)',
        testId: 'board-trash',
      },
    });
    await fireEvent.click(screen.getByTestId('trash-tab-files'));
    await screen.findByTestId('trash-dav-items');
    return restoreDeletedDavNode;
  }
  const button = (name: string) => screen.getByRole('button', { name });
  async function press(name: string): Promise<void> {
    button(name).focus();
    await fireEvent.click(button(name));
  }

  it('is on the row in the place of a file brought back, and on "Close" after the last', async () => {
    await filesShown('a', 'b', 'c');
    await press('Restore b.pdf');
    await waitFor(() => {
      expect(button('Restore c.pdf')).toHaveFocus();
    });
    await press('Restore c.pdf');
    await waitFor(() => {
      expect(button('Restore a.pdf')).toHaveFocus();
    });
    await press('Restore a.pdf');
    await waitFor(() => {
      expect(document.activeElement?.closest('[data-slot="dialog-footer"]')).not.toBeNull();
    });
    expect(document.activeElement).toHaveTextContent('Close');
  });

  it('stays where the reader went while a file is brought back', async () => {
    const restores = await filesShown('a', 'b', 'c');
    let answer = (): void => undefined;
    restores.mockReturnValue(
      new Promise((resolve) => {
        answer = resolve;
      }),
    );
    await press('Restore b.pdf');
    button('Delete permanently: a.pdf').focus();
    answer();
    await waitFor(() => {
      expect(screen.queryByText('b.pdf')).not.toBeInTheDocument();
    });
    // A whole turn later, by when a focus that was to be placed has been.
    await new Promise((resolve) => setTimeout(resolve));
    expect(button('Delete permanently: a.pdf')).toHaveFocus();
  });

  it('is on its own button again where a file could not be brought back', async () => {
    const restores = await filesShown('a', 'b');
    restores.mockRejectedValue(new BackendError(409, { reason: 'name_conflict' }));
    await press('Restore b.pdf');
    // Chromium takes it from a button that is turned off; jsdom leaves it there.
    button('Restore b.pdf').blur();
    await waitFor(() => {
      expect(button('Restore b.pdf')).toHaveFocus();
    });
  });

  it('is on "Cancel" once a deletion for good is asked about, and back on the bin after it', async () => {
    await filesShown('a', 'b');
    await press('Delete permanently: b.pdf');
    expect(button('Cancel')).toHaveFocus();
    await press('Cancel');
    expect(button('Delete permanently: b.pdf')).toHaveFocus();
  });
});
