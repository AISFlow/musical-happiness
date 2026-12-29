/**
 * The stores: what a screen reads is sorted here, a change shows at once and
 * is taken back when it is refused, undo takes it back on purpose, and what
 * other people do arrives by itself. Sharing, templates, archives and the
 * sidebar's own steps are in `stores-sidebar.test.ts`.
 */
import { describe, expect, it, vi } from 'vitest';

import { type BoardView, type Card } from '$lib/logic/wire.ts';
import { BackendError, refusedMember } from '$lib/state/backend.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import { duplicateView } from '$lib/state/view-moves.ts';
import { droppedCardOrder, placeAmongAll } from '$lib/state/card-order.ts';
import { sidebarOf } from '$lib/state/order.ts';
import { reread } from '$lib/state/write.ts';

import { openFirstBoard, settle, setup, STATUS, boardOpened } from './support.ts';
import {
  withTemplates,
  filedIn,
  boardsIn,
  boardsShown,
  firstShown,
  idsOf,
  titlesOf,
  listenersOf,
} from './stores.support.ts';

const refused = (): BackendError => new BackendError(403, { detail: 'no' });

function cardCalled(board: BoardStore, title: string): Card {
  const card = board.realCards.find((one) => one.title === title);
  if (!card) throw new Error(`no card ${title}`);
  return card;
}

function firstView(board: BoardStore): BoardView {
  const [view] = board.orderedViews;
  if (!view) throw new Error('no view');
  return view;
}

/** The titles in each column of the first view, as it is now. */
function columnsOf(board: BoardStore): string[][] {
  const view = firstView(board);
  const { visible } = board.groupsOf(view, board.cardsOf(view), () => 'none');
  return visible.map((group) => titlesOf(group.cards));
}

describe('the workspace', () => {
  it('reads the reader, the people, the boards and the sidebar', async () => {
    const { workspace } = await withTemplates();
    expect(workspace.status).toBe('ready');
    expect(workspace.me?.username).toBe('hana');
    expect(workspace.userName(workspace.me?.id ?? '')).toBe('김하나 (@hana)');
    expect(workspace.containers).toHaveLength(8);
    expect(workspace.sidebar.map((entry) => entry.category.name)).toEqual([
      'Projects',
      'Operations',
      'Personal',
      'Boards',
    ]);
    expect(titlesOf(workspace.sidebar[0]?.containers ?? [])).toEqual([
      'Project schedule',
      'Issue tracker',
      'Meeting notes',
    ]);
  });

  it('orders the sidebar itself, whatever order the lists arrived in', () => {
    const category = (id: string, sortOrder: number, boardIds: string[], system = false) => ({
      id,
      name: id,
      userId: 'u',
      workspaceId: 't',
      type: system ? ('system' as const) : ('custom' as const),
      sortOrder,
      containerIds: boardIds,
      hiddenContainerIds: [],
      createdAt: 0,
      updatedAt: 0,
    });
    const board = (id: string, title: string) =>
      ({ id, title, createdAt: 0 }) as Parameters<typeof sidebarOf>[1][number];
    const boards = [
      board('b3', 'Zebra'),
      board('b1', 'One'),
      board('b4', 'apple'),
      board('b2', 'Two'),
    ];
    const forwards = sidebarOf(
      [category('second', 10, ['b2', 'gone'], true), category('first', 0, ['b1'])],
      boards,
      'en',
    );
    const backwards = sidebarOf(
      [category('first', 0, ['b1']), category('second', 10, ['b2', 'gone'], true)],
      [...boards].reverse(),
      'en',
    );
    const shape = (sidebar: typeof forwards) =>
      sidebar.map((entry) => [entry.category.id, entry.containers.map((each) => each.id)]);
    expect(shape(forwards)).toEqual([
      ['first', ['b1']],
      // Boards no category names go to the default one, by title; a board that is gone is skipped.
      ['second', ['b2', 'b4', 'b3']],
    ]);
    expect(shape(backwards)).toEqual(shape(forwards));
  });

  it('applies a setting at once and takes it back when the server refuses it', async () => {
    const { workspace, backend } = setup();
    await workspace.load();
    const changing = workspace.changeSettings({ theme: 'dark' });
    expect(workspace.settings.theme).toBe('dark');
    await changing;
    expect(workspace.settings.theme).toBe('dark');

    backend.failNext(
      'patchSettings',
      new BackendError(400, { errors: [refusedMember('timeZone')] }),
    );
    const failing = workspace.changeSettings({ timeZone: 'Asia/Seoul' });
    expect(workspace.settings.timeZone).toBe('Asia/Seoul');
    await failing;
    expect(workspace.settings.timeZone).toBe('auto');
    expect(workspace.problems.at(-1)).toMatchObject({
      action: 'save',
      error: { errors: [{ pointer: '/timeZone' }] },
    });
  });

  it('is signed out, with nothing to tell, when the backend says the session is over', async () => {
    const { workspace, backend } = setup();
    backend.failNext('me', new BackendError(401, { detail: 'no session' }));
    await workspace.load();
    expect(workspace.status).toBe('signedOut');
    expect(workspace.problems).toEqual([]);

    await workspace.load();
    expect(workspace.status).toBe('ready');
    backend.failNext('patchSettings', new BackendError(401, { detail: 'session over' }));
    await workspace.changeSettings({ theme: 'dark' });
    expect(workspace.status).toBe('signedOut');
    expect(workspace.problems).toEqual([]);
  });

  it('stops listening when the session is over, and listens again once read afresh', async () => {
    const { workspace, backend } = setup();
    const stopped = vi.fn();
    const listen = backend.watchSelf.bind(backend);
    const watchSelf = vi.spyOn(backend, 'watchSelf').mockImplementation((listener) => {
      const stop = listen(listener);
      return () => {
        stopped();
        stop();
      };
    });
    await workspace.load();
    const board = await boardOpened(workspace, firstShown(workspace)?.id ?? '');
    expect(board.status).toBe('ready');
    const stopBoard = vi.spyOn(board, 'close');

    workspace.report('save', new BackendError(401, { detail: 'session over' }));
    expect(workspace.status).toBe('signedOut');
    expect(stopped).toHaveBeenCalledOnce();
    expect(stopBoard).toHaveBeenCalled();
    expect(workspace.board).toBeUndefined();

    await workspace.load();
    expect(workspace.status).toBe('ready');
    expect(watchSelf).toHaveBeenCalledTimes(2);
  });

  it('reads the names of people the list of the workspace did not bring, once', async () => {
    const { workspace } = setup();
    await workspace.load();
    const everyone = idsOf(workspace.users);
    workspace.users = workspace.users.slice(0, 1);
    await workspace.learnUsers([...everyone, ...everyone]);
    expect(idsOf(workspace.users).sort()).toEqual([...everyone].sort());
  });

  it('learns the names it finds and leaves the others unknown', async () => {
    const { workspace } = setup();
    await workspace.load();
    const [known] = idsOf(workspace.users);
    if (!known) throw new Error('unexpected seed');
    workspace.users = [];
    await workspace.learnUsers([known, 'nobody-of-this-workspace']);
    expect(idsOf(workspace.users)).toEqual([known]);
    expect(workspace.userName('nobody-of-this-workspace')).toBeUndefined();
  });

  it('files a board under another category and keeps the order the reader gave', async () => {
    const { workspace } = await withTemplates();
    const { first: moved } = filedIn(workspace, 0);
    await workspace.moveContainer(moved.id, workspace.sidebar[1]?.category.id ?? '', 1);
    expect(workspace.sidebar[1]?.containers.map((board) => board.title)[1]).toBe(
      'Project schedule',
    );
    expect(workspace.sidebar[0]?.containers).toHaveLength(2);
  });

  it('hides a board from the sidebar, and undo shows it again in its place', async () => {
    const { workspace, backend } = await withTemplates();
    const { category, second: hidden } = filedIn(workspace, 0);
    const before = boardsIn(workspace, 0);
    await workspace.hideContainer(hidden.id);
    expect(boardsIn(workspace, 0)).toEqual(before?.filter((id) => id !== hidden.id));
    const stored = await backend.categories(workspace.info?.id ?? '');
    expect(stored.find((one) => one.id === category.id)?.hiddenContainerIds).toEqual([hidden.id]);
    await workspace.undoLast();
    expect(boardsIn(workspace, 0)).toEqual(before);
  });

  it('lists the hidden boards, and shows one in the sidebar again', async () => {
    const { workspace } = await withTemplates();
    const { first: hidden } = filedIn(workspace, 0);
    expect(workspace.hiddenContainers).toEqual([]);
    await workspace.hideContainer(hidden.id);
    expect(idsOf(workspace.hiddenContainers)).toEqual([hidden.id]);
    await workspace.unhideContainer(hidden.id);
    expect(workspace.hiddenContainers).toEqual([]);
    expect(workspace.sidebar[0]?.containers[0]?.id).toBe(hidden.id);
  });

  it('keeps a board hidden when its category is deleted', async () => {
    const { workspace } = await withTemplates();
    const { category, first: hidden } = filedIn(workspace, 0);
    await workspace.hideContainer(hidden.id);
    await workspace.deleteCategory(category.id);
    const shown = boardsShown(workspace);
    expect(shown).not.toContain(hidden.id);
    expect(idsOf(workspace.hiddenContainers)).toEqual([hidden.id]);
    await settle();
    expect(boardsShown(workspace)).toEqual(shown);
  });

  it('shows a new category first at once', async () => {
    const { workspace } = await withTemplates();
    await workspace.createCategory('Zebra');
    expect(workspace.sidebar[0]?.category.name).toBe('Zebra');
  });

  it('reads the sidebar again when a write of it is refused', async () => {
    const { workspace, backend } = await withTemplates();
    const reading = vi.spyOn(backend, 'categories');
    backend.failNext('patchCategory', refused());
    await workspace.renameCategory(workspace.sidebar[0]?.category.id ?? '', 'Renamed');
    await settle();
    expect(workspace.sidebar[0]?.category.name).toBe('Projects');
    expect(reading).toHaveBeenCalled();
  });

  it('shows a hidden board again when hiding it is refused', async () => {
    const { workspace, backend } = await withTemplates();
    const shown = boardsIn(workspace, 0) ?? [];
    backend.failNext('setContainerHidden', refused());
    await workspace.hideContainer(shown[0] ?? '');
    expect(boardsIn(workspace, 0)).toEqual(shown);
    expect(workspace.problems).toHaveLength(1);
  });
});

describe('making and deleting boards', () => {
  it('makes a board with a first view, a kanban grouped by its first select property', async () => {
    const { workspace, backend } = setup();
    await workspace.load();
    const made = await workspace.createBoard({ title: 'Fresh' }, 'Board view');
    expect(titlesOf(workspace.containers)).toContain('Fresh');
    // A board nobody filed yet shows in the default category.
    expect(workspace.sidebar.at(-1)?.containers.map((board) => board.title)).toContain('Fresh');
    const views = await backend.views(made?.id ?? '');
    expect(views).toHaveLength(1);
    expect(views[0]).toMatchObject({ title: 'Board view', fields: { viewType: 'board' } });
    const status = made?.cardProperties.find((template) => template.type === 'select');
    expect(views[0]?.fields.groupBy).toBe(status?.id);
    expect(views[0]?.fields.visibleGroups.at(-1)).toBe('');
    const board = await boardOpened(workspace, made?.id ?? '');
    expect(board.role).toBe('admin');
  });

  it('deletes a board, and undo brings it back with its cards', async () => {
    const { workspace, backend } = setup();
    await workspace.load();
    const [first] = workspace.containers;
    await workspace.deleteContainer(first?.id ?? '');
    expect(workspace.containers).toHaveLength(0);
    await workspace.undoLast();
    expect(workspace.containers).toHaveLength(1);
    expect(await backend.cards(first?.id ?? '')).toHaveLength(3);
  });

  it('brings a deleted board back to its place in its category, and the open board with it', async () => {
    const { workspace } = await withTemplates();
    const { second: gone } = filedIn(workspace, 0);
    const place = boardsIn(workspace, 0);
    const open = await boardOpened(workspace, gone.id);
    await workspace.deleteContainer(gone.id);
    await settle();
    expect(open.missing).toBe(true);
    expect(workspace.categories.some((category) => category.containerIds.includes(gone.id))).toBe(
      false,
    );
    await workspace.undoLast();
    await settle();
    expect(boardsIn(workspace, 0)).toEqual(place);
    await vi.waitFor(() => {
      expect(open.status).toBe('ready');
    });
    expect(open.missing).toBe(false);
    expect(await workspace.openBoard(gone.id)).toBe(open);
  });

  it('names the property of a new board in the words it is given', async () => {
    const { workspace } = setup();
    await workspace.load();
    const made = await workspace.createBoard({ title: 'Neu' }, 'Board view', 'Zustand');
    expect(made?.cardProperties.map((template) => template.name)).toEqual(['Zustand']);
  });
});

describe('a board', () => {
  it('reads its parts and says what the reader may do', async () => {
    const { board } = await openFirstBoard();
    expect(board.status).toBe('ready');
    expect(board.board?.title).toBe('Small');
    expect(titlesOf(board.orderedViews)).toEqual(['Board']);
    expect(board.realCards).toHaveLength(3);
    expect(board.role).toBe('admin');
    expect(board.canEdit).toBe(true);
  });

  it('marks a board that is not there as missing, not as a failure to tell about', async () => {
    const { workspace } = setup();
    await workspace.load();
    expect((await boardOpened(workspace, 'nope')).missing).toBe(true);
    expect(workspace.problems).toHaveLength(0);
  });

  it('knows a board the reader may only look at', async () => {
    const { workspace } = await withTemplates();
    const readOnly = workspace.containers.find((one) => one.title === 'Study notes');
    const board = await boardOpened(workspace, readOnly?.id ?? '');
    expect(board.role).toBe('viewer');
    expect(board.canEdit).toBe(false);
    expect(board.canComment).toBe(false);
  });

  it("shows the cards of a view in the view's order, however the list arrived", async () => {
    const { board } = await openFirstBoard();
    const view = firstView(board);
    expect(titlesOf(board.cardsOf(view))).toEqual(['Alpha', 'Beta', 'Gamma']);
    expect(titlesOf(board.cardsOf(view, 'gam'))).toEqual(['Gamma']);
    const groups = board.groupsOf(view, board.cardsOf(view), (name) => `No ${name}`);
    expect(groups.visible.map((group) => [group.option.label, group.cards.length])).toEqual([
      ['To do', 2],
      ['Doing', 1],
      ['Done', 0],
      ['No Status', 0],
    ]);
  });
});

describe('changing a card', () => {
  it('shows the change before the backend has answered, then keeps the answer', async () => {
    const { board, backend } = await openFirstBoard();
    const alpha = cardCalled(board, 'Alpha');
    backend.latency = 5;
    const changing = board.setCardProperty(alpha.id, STATUS, 'done');
    expect(board.card(alpha.id)?.fields.properties[STATUS]).toBe('done');
    await changing;
    expect(board.card(alpha.id)?.fields.properties[STATUS]).toBe('done');
    expect(board.card(alpha.id)?.updatedAt).toBeGreaterThan(alpha.updatedAt);
    expect((await backend.card(board.boardId, alpha.id)).fields.properties[STATUS]).toBe('done');
  });

  it('takes the change back and tells the reader when the backend refuses it', async () => {
    const { board, backend, workspace } = await openFirstBoard();
    const alpha = cardCalled(board, 'Alpha');
    backend.failNext('patchCard', refused());
    const changing = board.setCardTitle(alpha.id, 'Renamed');
    expect(board.card(alpha.id)?.title).toBe('Renamed');
    await changing;
    expect(board.card(alpha.id)?.title).toBe('Alpha');
    expect(workspace.problems.at(-1)).toMatchObject({ action: 'save', error: { status: 403 } });
    expect(workspace.canUndo).toBe(false);
  });

  it('keeps the later of two quick changes on screen while the first is answered', async () => {
    const { board, backend } = await openFirstBoard();
    const alpha = cardCalled(board, 'Alpha');
    backend.latency = 5;
    const first = board.setCardTitle(alpha.id, 'One');
    const second = board.setCardProperty(alpha.id, STATUS, 'doing');
    const seen: string[] = [];
    const look = (): void => {
      const card = board.card(alpha.id);
      seen.push(`${card?.title}/${JSON.stringify(card?.fields.properties[STATUS])}`);
    };
    look();
    await first;
    look();
    await second;
    look();
    expect(seen).toEqual(['One/"doing"', 'One/"doing"', 'One/"doing"']);
  });

  it('sends nothing for a change that changes nothing', async () => {
    const { board, backend, workspace } = await openFirstBoard();
    const alpha = cardCalled(board, 'Alpha');
    backend.failNext('patchCard', refused());
    await board.setCardTitle(alpha.id, 'Alpha');
    expect(workspace.problems).toHaveLength(0);
  });

  it('undoes and redoes', async () => {
    const { board, backend, workspace } = await openFirstBoard();
    const alpha = cardCalled(board, 'Alpha');
    await board.setCardTitle(alpha.id, 'Renamed');
    expect(workspace.canUndo).toBe(true);
    await workspace.undoLast();
    expect(board.card(alpha.id)?.title).toBe('Alpha');
    expect((await backend.card(board.boardId, alpha.id)).title).toBe('Alpha');
    expect(workspace.canRedo).toBe(true);
    await workspace.redoLast();
    expect((await backend.card(board.boardId, alpha.id)).title).toBe('Renamed');
  });

  it('creates a card, and undo deletes exactly that one', async () => {
    const { board, workspace } = await openFirstBoard();
    const made = await board.createCard({ title: 'New', properties: { [STATUS]: 'done' } });
    expect(titlesOf(board.realCards)).toContain('New');
    await workspace.undoLast();
    expect(board.card(made?.id)).toBeUndefined();
    await workspace.redoLast();
    expect(board.realCards.filter((card) => card.title === 'New')).toHaveLength(1);
  });

  it('deletes cards, and one undo brings all of them back with their comments', async () => {
    const { board, backend, workspace } = await openFirstBoard();
    const ids = board.realCards.filter((card) => card.title !== 'Gamma').map((card) => card.id);
    const alpha = cardCalled(board, 'Alpha');
    await board.deleteCards(ids);
    expect(titlesOf(board.realCards)).toEqual(['Gamma']);
    await workspace.undoLast();
    expect(board.realCards).toHaveLength(3);
    expect(await backend.comments(board.boardId, alpha.id)).toHaveLength(2);
  });
});

describe('dropping cards', () => {
  /** Drops the card in "To do" at `index` of the cards `shown` there. */
  const dropInTodo = (board: BoardStore, title: string, index: number, shown?: string[]) =>
    board.dropCards({
      viewId: firstView(board).id,
      cardIds: [cardCalled(board, title).id],
      optionId: 'todo',
      index,
      ...(shown && { shown: shown.map((one) => cardCalled(board, one).id) }),
    });

  it('places dropped cards before the card at the place, or after the last of the column', () => {
    const shown = ['a', 'b', 'c', 'd', 'e'];
    expect(droppedCardOrder(shown, ['a', 'b'], ['e'], 0)).toEqual(['e', 'a', 'b', 'c', 'd']);
    expect(droppedCardOrder(shown, ['a', 'b'], ['e'], 1)).toEqual(['a', 'e', 'b', 'c', 'd']);
    expect(droppedCardOrder(shown, ['a', 'b'], ['e'], 2)).toEqual(['a', 'b', 'e', 'c', 'd']);
    expect(droppedCardOrder(shown, ['a', 'b'], ['e'], 99)).toEqual(['a', 'b', 'e', 'c', 'd']);
    expect(droppedCardOrder(shown, [], ['b', 'd'], 0)).toEqual(['a', 'c', 'e', 'b', 'd']);
    expect(droppedCardOrder(shown, ['a', 'c'], ['b'], 1)).toEqual(shown);
  });

  // Each letter is a card: those of the column, and those of it the page shows.
  it.each([
    ['the same where every card is shown, at the top', 'abc', 'abc', 0, 0],
    ['the same, in the middle', 'abc', 'abc', 1, 1],
    ['the same, before the last', 'abc', 'abc', 2, 2],
    ['the same, at the end', 'abc', 'abc', 3, 3],
    ['right after the shown card above, before the hidden b', 'abc', 'ac', 1, 1],
    ['after c, the third of the column', 'abc', 'ac', 2, 3],
    ['after b, the second, where a is hidden', 'abc', 'bc', 1, 2],
    ['before the first shown at the top: the hidden a stays first', 'abc', 'bc', 0, 1],
    // A card may be shown in a group (its value is one no option has) and not counted there.
    ['past a shown card the column does not have', 'ab', 'axb', 2, 1],
    ['at the top under such a card', 'ab', 'xab', 1, 0],
    ['at the end where such a card is all that is shown', 'x', 's', 0, 1],
    ['the end where none is shown: a folded or filtered-out group', 'ab', '', 0, 2],
    ['the only one of an empty column', '', '', 0, 0],
    ['the end for a place beyond the shown cards', 'ab', 'ab', 99, 2],
    ['after the last shown for any such place', 'xay', 'a', Number.POSITIVE_INFINITY, 2],
  ])('a place among the shown cards is, among all: %s', (_, column, shown, index, place) => {
    expect(placeAmongAll(Array.from(column), Array.from(shown), index)).toBe(place);
  });

  it('counts the cards the page hides when it is told which ones the page shows', async () => {
    const { board } = await openFirstBoard();
    // The page shows Beta only (a search hides Alpha, which stands before it):
    // Gamma dropped under Beta lands right after Beta, not after the first card.
    await dropInTodo(board, 'Gamma', 1, ['Beta']);
    expect(columnsOf(board)[0]).toEqual(['Alpha', 'Beta', 'Gamma']);
  });

  it('puts a card dropped above the only shown one right before it', async () => {
    const { board } = await openFirstBoard();
    await dropInTodo(board, 'Gamma', 0, ['Beta']);
    expect(columnsOf(board)[0]).toEqual(['Alpha', 'Gamma', 'Beta']);
  });

  it('moves a card to another column at a place, and one undo takes both changes back', async () => {
    const { board, workspace } = await openFirstBoard();
    await dropInTodo(board, 'Gamma', 1);
    expect(columnsOf(board)[0]).toEqual(['Alpha', 'Gamma', 'Beta']);
    await workspace.undoLast();
    expect(columnsOf(board)).toEqual([['Alpha', 'Beta'], ['Gamma'], [], []]);
  });

  it('clears the value of a card dropped in the column of cards without one', async () => {
    const { board } = await openFirstBoard();
    const view = firstView(board);
    const beta = cardCalled(board, 'Beta');
    await board.dropCards({ viewId: view.id, cardIds: [beta.id], optionId: '' });
    expect(board.card(beta.id)?.fields.properties).not.toHaveProperty(STATUS);
  });
});

describe('changing views and the board', () => {
  it('changes a view at once, reverts a refused change, and undoes', async () => {
    const { board, backend, workspace } = await openFirstBoard();
    const view = firstView(board);
    await board.setViewFields(view.id, {
      hiddenGroups: ['done'],
      visibleGroups: ['todo', 'doing', ''],
    });
    expect(board.view(view.id)?.fields.hiddenGroups).toEqual(['done']);
    backend.failNext('patchView', refused());
    await board.changeView(view.id, (current) => ({ ...current, title: 'Renamed' }));
    expect(board.view(view.id)?.title).toBe('Board');
    await workspace.undoLast();
    expect(board.view(view.id)?.fields.hiddenGroups).toEqual([]);
  });

  it('creates, copies and deletes views', async () => {
    const { board, workspace } = await openFirstBoard();
    const view = firstView(board);
    await duplicateView(board, view.id, 'A copy');
    // Right after its view, not by its title.
    expect(titlesOf(board.orderedViews)).toEqual(['Board', 'A copy']);
    await board.deleteView(view.id);
    expect(titlesOf(board.orderedViews)).toEqual(['A copy']);
    await workspace.undoLast();
    expect(titlesOf(board.orderedViews)).toEqual(['Board', 'A copy']);
  });

  it('changes the definition of a property', async () => {
    const { board, backend, workspace } = await openFirstBoard();
    await board.changeBoard((current) => ({
      ...current,
      cardProperties: current.cardProperties.map((template) =>
        template.id === STATUS
          ? {
              ...template,
              options: [...template.options, { id: 'later', label: 'Later', color: 'gray' }],
            }
          : template,
      ),
    }));
    const stored = await backend.container(board.boardId);
    expect(stored.cardProperties[0]?.options.map((option) => option.id)).toContain('later');
    await workspace.undoLast();
    expect(board.board?.cardProperties[0]?.options).toHaveLength(3);
  });
});

describe('what other people do', () => {
  it('shows up on the board by itself', async () => {
    const { board, other } = await openFirstBoard();
    const beta = cardCalled(board, 'Beta');
    await other.patchCard(board.boardId, beta.id, { title: 'Beta, by someone else' });
    await other.createCard(board.boardId, { title: 'Theirs' });
    await settle();
    expect(board.card(beta.id)?.title).toBe('Beta, by someone else');
    expect(titlesOf(board.realCards)).toContain('Theirs');
    await other.batchDeleteCards(board.boardId, [beta.id]);
    await settle();
    expect(board.card(beta.id)).toBeUndefined();
  });

  it('shows a board renamed by someone else in the sidebar too', async () => {
    const { board, other, workspace } = await openFirstBoard();
    await other.patchContainer(board.boardId, { title: 'Renamed elsewhere' });
    await settle();
    expect(board.board?.title).toBe('Renamed elsewhere');
    expect(firstShown(workspace)?.title).toBe('Renamed elsewhere');
  });

  it('stops following a board that was closed', async () => {
    const { board, other, workspace } = await openFirstBoard();
    const beta = cardCalled(board, 'Beta');
    workspace.closeBoard();
    await other.patchCard(board.boardId, beta.id, { title: 'unseen' });
    await settle();
    expect(board.card(beta.id)?.title).toBe('Beta');
  });
});

describe('reading again after changes may have been missed', () => {
  it('takes what was missed into an open board, and keeps it on screen meanwhile', async () => {
    const made = setup();
    const listeners = listenersOf(made.backend);
    const { world, board } = await openFirstBoard(made);
    const [card, gone] = [cardCalled(board, 'Alpha'), cardCalled(board, 'Gamma')];

    // Changed and deleted behind the store's back: no message came.
    world.blocks.set(card.id, {
      ...world.blocks.get(card.id),
      title: 'Changed while away',
      updatedAt: card.updatedAt + 1000,
    } as never);
    world.blocks.delete(gone.id);
    for (const listener of listeners) listener({ kind: 'resync' });
    expect(board.status).toBe('ready');
    await settle();
    await vi.waitFor(() => {
      expect(board.card(card.id)?.title).toBe('Changed while away');
    });
    expect(board.card(gone.id)).toBeUndefined();
  });
});

describe('a list read again', () => {
  const item = (id: string, updatedAt: number) => ({ id, updatedAt });

  it('takes what was read, keeps what is newer on screen or held by a write, and what came meanwhile', () => {
    // 'e' was shown, then deleted while the list was read: the older reading still has it.
    const shown = [item('a', 5), item('b', 1), item('c', 1), item('d', 1), item('new', 1)];
    const before = ['a', 'b', 'c', 'd', 'e'];
    const read = [item('a', 3), item('b', 2), item('c', 2), item('e', 1)];
    const next = reread(shown, read, before, (one) => one.id !== 'c');
    expect(next).toEqual([item('a', 5), item('b', 2), item('c', 1), item('new', 1)]);
  });
});
