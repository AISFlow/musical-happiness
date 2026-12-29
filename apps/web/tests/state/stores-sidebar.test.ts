/**
 * The stores of the boards beside one another: one the reader is no member of,
 * sharing, templates, the archive, a search, and the sidebar across the steps
 * of undo. What one board does is in `stores.test.ts`.
 */
import { describe, expect, it, vi } from 'vitest';

import { manualComparator } from '$lib/logic/sort.ts';
import { cardPlace, type Card } from '$lib/logic/wire.ts';
import { BackendError } from '$lib/state/backend.ts';

import { openFirstBoard, settle, setup, boardOpened } from './support.ts';
import {
  withTemplates,
  filedIn,
  boardsShown,
  firstShown,
  idsOf,
  titlesOf,
  openToAll,
  listenersOf,
} from './stores.support.ts';

describe('an open board the reader is no member of', () => {
  it('opens as its members have it, and the first write joins it before it goes', async () => {
    const made = setup();
    const first = await openToAll(made);
    first.leave();

    const board = await boardOpened(made.workspace, first.id);
    expect(board).toMatchObject({ status: 'ready', missing: false });
    expect(board).toMatchObject({ joinable: true, joinsOnWrite: true, canEdit: true });
    expect(board.board?.title).toBe(first.stored.title);
    expect(board.realCards.length).toBeGreaterThan(0);
    expect(made.workspace.problems).toHaveLength(0);

    // Two writes at once join it once, and both go.
    const [one, two] = await Promise.all([
      board.createCard({ title: 'Mine' }),
      board.createCard({ title: 'Mine too' }),
    ]);
    expect([one?.title, two?.title]).toEqual(['Mine', 'Mine too']);
    expect(made.workspace.problems).toHaveLength(0);
    expect(board).toMatchObject({ status: 'ready', joinable: false, canEdit: true });
    const joined = first.members().filter((member) => member.userId === first.readerId);
    expect(joined.map((member) => member.role)).toEqual(['editor']);
  });

  it('whose least role only views is read only, and joined by its banner', async () => {
    const made = setup();
    const first = await openToAll(made, { minimumRole: 'viewer' });
    first.leave();
    const board = await boardOpened(made.workspace, first.id);
    expect([board.joinable, board.joinsOnWrite, board.canEdit]).toEqual([true, false, false]);
    expect(await board.join()).toBe(true);
    expect([board.joinable, board.role]).toEqual([false, 'viewer']);
  });

  it('becomes joinable again when the reader is taken off it while it is open', async () => {
    const made = setup();
    const listeners = listenersOf(made.backend);
    const first = await openToAll(made);
    const board = await boardOpened(made.workspace, first.id);
    expect(board.status).toBe('ready');
    expect(board.joinable).toBe(false);

    first.leave();
    for (const listener of [...listeners]) {
      listener({ kind: 'members', containerId: first.id, members: first.members() });
    }
    await vi.waitFor(() => {
      expect(board.joinable).toBe(true);
      // Its next write joins it again.
      expect(board.joinsOnWrite).toBe(true);
    });
    expect(board.missing).toBe(false);
  });

  it('is gone when joining finds it no longer open, and is not read once left', async () => {
    const made = setup();
    const first = await openToAll(made);
    first.leave();
    const board = await boardOpened(made.workspace, first.id);
    expect(board.joinable).toBe(true);
    made.backend.failNext('joinContainer', new BackendError(404));
    expect(await board.join()).toBe(false);
    expect(board).toMatchObject({ missing: true, joining: false });

    const again = await boardOpened(made.workspace, first.id);
    const load = vi.spyOn(again, 'load');
    made.backend.latency = 5;
    const joining = again.join();
    again.close();
    expect(await joining).toBe(false);
    expect(load).not.toHaveBeenCalled();
  });

  it('is not offered to join when the board refused is a private one', async () => {
    const made = setup();
    await made.workspace.load();
    made.backend.failNext('views', new BackendError(403));
    const board = await boardOpened(made.workspace, firstShown(made.workspace)?.id ?? '');
    expect(board.joinable).toBe(false);
    expect(board.status).toBe('failed');
    expect(made.workspace.problems.at(-1)).toMatchObject({ action: 'load' });
  });
});

describe('sharing a board', () => {
  it('adds a member, changes their role and takes them off, as the backend keeps it', async () => {
    const { board, workspace, backend } = await openFirstBoard();
    const outsider = [...(await backend.users(workspace.info?.id ?? ''))].find(
      (user) => !board.members.some((member) => member.userId === user.id),
    );
    if (!outsider) throw new Error('unexpected seed');
    expect(board.canShare).toBe(true);
    await board.addMember(outsider.id, 'commenter');
    expect(board.members.find((member) => member.userId === outsider.id)?.role).toBe('commenter');
    await board.setMemberRole(outsider.id, 'viewer');
    const stored = await backend.members(board.boardId);
    expect(stored.find((member) => member.userId === outsider.id)?.role).toBe('viewer');
    await board.removeMember(outsider.id);
    expect((await backend.members(board.boardId)).map((member) => member.userId)).not.toContain(
      outsider.id,
    );
    expect(board.members.map((member) => member.userId)).not.toContain(outsider.id);
  });

  it('puts the last admin back when the backend refuses to demote them, and reads the members again', async () => {
    const { board, workspace } = await openFirstBoard();
    await board.setMemberRole(workspace.me?.id ?? '', 'editor');
    expect(board.role).toBe('admin');
    expect(workspace.problems).toHaveLength(1);
    expect(workspace.problems[0]?.error).toMatchObject({
      reason: 'last_admin',
      type: '/problems/last-admin',
    });
  });

  it('opens the board to the workspace with a minimum role', async () => {
    const { board, backend } = await openFirstBoard();
    await board.setOpen(true);
    await board.setMinimumRole('commenter');
    expect(await backend.container(board.boardId)).toMatchObject({
      visibility: 'open',
      minimumRole: 'commenter',
    });
  });

  it('finds people of the workspace by name and learns them', async () => {
    const { workspace } = await withTemplates();
    const someone = workspace.users.find((user) => user.id !== workspace.me?.id);
    if (!someone) throw new Error('unexpected seed');
    const found = await workspace.searchUsers(someone.username.slice(1, 4).toUpperCase());
    expect(idsOf(found)).toContain(someone.id);
    // The workspace's list without a search stays what it was.
    expect(workspace.workspaceUsers).toEqual(workspace.users);
  });
});

describe('templates', () => {
  it('makes a template from a board, offers it, and makes a board from it', async () => {
    const { workspace, backend } = await withTemplates();
    const { first: source } = filedIn(workspace, 0);
    const template = await workspace.createTemplateFromBoard(source.id);
    expect(template).toMatchObject({ isTemplate: true, title: 'New board template' });
    // No board of the sidebar.
    expect(idsOf(workspace.containers)).not.toContain(template?.id);
    expect((await workspace.templates()).map((one) => one.id)).toContain(template?.id);

    const made = await workspace.duplicateContainer(template?.id ?? '');
    expect(made).toMatchObject({ isTemplate: false, title: 'New board template' });
    expect(idsOf(workspace.containers)).toContain(made?.id);
    const sourceCards = await backend.cards(source.id);
    const madeCards = await backend.cards(made?.id ?? '');
    expect(titlesOf(madeCards).sort()).toEqual(titlesOf(sourceCards).sort());
    expect(madeCards.some((card) => sourceCards.some((other) => other.id === card.id))).toBe(false);
    const sourceViews = await backend.views(source.id);
    expect(await backend.views(made?.id ?? '')).toHaveLength(sourceViews.length);
    // The copies keep the places of their cards, as the server copies them.
    const inOrder = (cards: readonly Card[]): string[] =>
      [...cards].sort(manualComparator).map((card) => `${card.title} ${cardPlace(card) ?? ''}`);
    expect(inOrder(madeCards)).toEqual(inOrder(sourceCards));
  });
});

describe('archives', () => {
  it('exports a board with its progress, and its import makes another board like it', async () => {
    const { workspace, backend } = await withTemplates();
    const { first: source } = filedIn(workspace, 0);
    const archive = await workspace.exportContainer(source.id);
    expect(archive?.name).toMatch(/^archive-\d{4}-\d{2}-\d{2}\.fvoci$/);
    expect(workspace.transfers.list).toMatchObject([{ kind: 'export', finished: true }]);
    const before = workspace.containers.length;
    const imported = await workspace.importArchive(
      new File([archive?.bytes ?? ''], archive?.name ?? 'a'),
    );
    expect(imported).toMatchObject({
      format: 'fvoci',
      membersLeftOut: 0,
      imported: { boards: 1, wikis: 0 },
    });
    expect(imported?.containerIds).toHaveLength(1);
    await settle();
    expect(workspace.containers).toHaveLength(before + 1);
    const copy = workspace.containers.find(
      (board) => board.title === source.title && board.id !== source.id,
    );
    const cards = await backend.cards(source.id);
    expect(await backend.cards(copy?.id ?? '')).toHaveLength(cards.length);
  });

  it('names the container of a block in its lines `containerId`, matching the contract', async () => {
    const { workspace } = await withTemplates();
    const { first: source } = filedIn(workspace, 0);
    const archive = await workspace.exportContainer(source.id);
    const lines = (await (archive?.bytes ?? new Blob()).text())
      .split('\n')
      .filter((line) => line !== '')
      .map((line) => JSON.parse(line) as { type?: string; data?: Record<string, unknown> });
    const blocks = lines.filter((line) => line.type === 'block');
    expect(blocks.length).toBeGreaterThan(0);
    for (const { data } of blocks) {
      expect(data).toMatchObject({ containerId: source.id });
      expect(data).not.toHaveProperty('boardId');
    }
  });

  it('moves one thing once at a time, and gives up a transfer that is dismissed, telling nothing', async () => {
    const { workspace, backend } = await withTemplates();
    const { first: board } = filedIn(workspace, 0);
    backend.latency = 20;
    const first = workspace.exportWorkspace();
    const again = workspace.exportWorkspace();
    expect(workspace.transfers.list).toHaveLength(1);
    expect(await again).toBeUndefined();
    workspace.transfers.dismiss(workspace.transfers.list[0]?.id ?? 0);
    expect(await first).toBeUndefined();
    expect(workspace.transfers.list).toEqual([]);
    expect(workspace.problems).toEqual([]);
    backend.latency = 0;
    expect(await workspace.exportContainer(board.id)).toBeDefined();
  });

  it('tells a file that is no archive, and makes nothing', async () => {
    const { workspace } = await withTemplates();
    const before = workspace.containers.length;
    expect(await workspace.importArchive(new File(['hello'], 'notes.txt'))).toBeUndefined();
    expect(workspace.problems).toMatchObject([{ action: 'import', error: { status: 400 } }]);
    expect(workspace.transfers.list).toEqual([]);
    await settle();
    expect(workspace.containers).toHaveLength(before);
  });
});

describe('searching boards', () => {
  it('finds the boards with every word in the title, whatever the order and case, hidden ones too', async () => {
    const { workspace } = await withTemplates();
    const target = workspace.containers.find((board) => board.title.includes(' '));
    if (!target) throw new Error('unexpected seed');
    const words = target.title.toUpperCase().split(' ').reverse().join(' ');
    await workspace.hideContainer(target.id);
    const found = await workspace.searchBoards(words);
    expect(idsOf(found)).toContain(target.id);
    expect(found.every((board) => !board.isTemplate)).toBe(true);
    expect(await workspace.searchBoards('   ')).toEqual([]);
  });
});

describe('the sidebar across the steps', () => {
  it('hides a board brought back from the trash in the category it came back to, and it stays hidden', async () => {
    const { workspace, backend } = await withTemplates();
    const { category, first: gone } = filedIn(workspace, 0);
    await workspace.deleteContainer(gone.id);
    await workspace.undoLast();
    await settle();
    await workspace.hideContainer(gone.id);
    await settle();
    expect(boardsShown(workspace)).not.toContain(gone.id);
    const stored = await backend.categories(workspace.info?.id ?? '');
    const home = stored.find((one) => one.id === category.id);
    expect(home?.containerIds).toContain(gone.id);
    expect(home?.hiddenContainerIds).toContain(gone.id);
  });

  it('does not show a reading of the sidebar over a write under way, and reads again after it', async () => {
    const { workspace, backend } = await withTemplates();
    const { first: moved } = filedIn(workspace, 0);
    const research = workspace.sidebar[1];
    if (!research) throw new Error('unexpected seed');
    backend.latency = 30;
    const moving = workspace.moveContainer(moved.id, research.category.id, 0);
    // A message has the sidebar read while the move is on its way.
    backend.world.tellUsers([workspace.me?.id ?? ''], { kind: 'resync' });
    await new Promise((resolve) => setTimeout(resolve, 70));
    expect(workspace.sidebar[1]?.containers[0]?.id).toBe(moved.id);
    await moving;
    backend.latency = 0;
    await vi.waitFor(() => {
      expect(workspace.sidebar[1]?.containers[0]?.id).toBe(moved.id);
    });
  });

  it('files a new board under the default category, in memory as on the server', async () => {
    const { workspace, backend } = await withTemplates();
    const made = await workspace.createBoard({ title: 'Fresh' });
    const stored = await backend.categories(workspace.info?.id ?? '');
    expect(stored.find((category) => category.type === 'system')?.containerIds).toContain(made?.id);
  });
});
