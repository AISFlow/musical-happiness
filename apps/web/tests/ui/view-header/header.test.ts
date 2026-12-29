/**
 * The header of a view over the real stores and the in-memory backend: what
 * a press changes in the view, that one undo takes one change back, and what
 * a reader without the right to edit gets.
 *
 * A simulated page has no layout and no style sheet: the pane counts as wide
 * (the whole row) and the page as expanded (popovers and dropdowns). The
 * folded row and the sheets are tested in the browser (e2e/view-header.spec.ts),
 * the filter and the sort in `header-filter.test.ts`.
 */
import { cleanup, fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { csvFileName } from '$lib/features/view-header/view-csv.ts';
import { BackendError, READ_ONLY_PERMISSIONS } from '$lib/state/backend.ts';

import { OWNER, SMALL, STATUS } from '../../state/support.ts';

import {
  TWO_VIEWS,
  mount,
  one,
  header,
  toolButton,
  hasTool,
  openMenu,
  all,
  menuLines,
  lineTools,
  lineTool,
  lineTexts,
  viewLinks,
  menuLine,
  choose,
  settled,
  press,
  pick,
  openViews,
  announced,
} from './header.support.ts';

afterEach(() => {
  cleanup();
});

describe('the whole row', () => {
  it('has one button that names the view, the views as links behind it, and every tool', async () => {
    const { idOf } = await mount('List');
    expect(header()).toHaveAttribute('data-layout', 'row');
    // No tabs: the views are behind the one button, which names the one shown.
    expect(within(header()).queryAllByRole('link')).toHaveLength(0);
    const button = toolButton('views');
    expect(button).toHaveTextContent('List');
    // Shown whole (a simulated page cuts nothing): no tooltip of the same words.
    await fireEvent.pointerEnter(button);
    expect(button).not.toHaveAttribute('title');
    // Cut (its widths set, as a simulated page lays nothing out): whole in its tooltip.
    const name = one(button, '.truncate');
    Object.defineProperty(name, 'scrollWidth', { value: 300, configurable: true });
    Object.defineProperty(name, 'clientWidth', { value: 120, configurable: true });
    await fireEvent.pointerEnter(button);
    expect(button).toHaveAttribute('title', 'List');
    await fireEvent.pointerLeave(button);
    expect(button).not.toHaveAttribute('title');
    await openViews();
    const [first, second, ...others] = viewLinks();
    expect(others).toHaveLength(0);
    expect(second).toHaveAttribute('aria-current', 'page');
    expect(first).not.toHaveAttribute('aria-current');
    expect(first).toHaveAttribute('href', `/view/${idOf('Board')}`);
    // Under them the kinds to add, then what is done to the view shown.
    expect(lineTexts()).toEqual([
      'Board',
      'List',
      ...['board', 'table', 'gallery', 'calendar', 'Gantt', 'canvas', 'map'].map(
        (kind) => `Add ${kind} view`,
      ),
      'Rename view',
      'Duplicate view',
      'Delete view',
    ]);
    for (const tool of ['properties', 'group', 'filter', 'sort', 'search']) {
      expect(toolButton(tool)).toBeVisible();
    }
    // Every tool of a table has its own button in the whole row: "…" has nothing to hold.
    expect(hasTool('more')).toBe(false);
    // A tool is an icon: its name is what a screen reader hears, and its tooltip, with
    // what it has on as a count: here the one property the cards show. Grouping has no
    // count: it says what it is now.
    expect(toolButton('properties')).toHaveTextContent('1');
    for (const [tool, named] of [
      ['properties', 'Properties (1)'],
      ['group', 'Group by: None'],
    ] as const) {
      expect(toolButton(tool)).toHaveAccessibleName(named);
      expect(toolButton(tool)).not.toHaveAttribute('title');
      await fireEvent.pointerEnter(toolButton(tool));
      await waitFor(() => {
        const tip = document.querySelector('[data-slot="tooltip-content"]');
        expect(tip).toHaveAttribute('data-side', 'bottom');
        expect(tip).toHaveTextContent(named);
      });
      await fireEvent.pointerLeave(toolButton(tool));
    }
    expect(toolButton('filter')).toHaveTextContent('');
    expect(toolButton('filter')).toHaveAccessibleName('Filter');
  });

  it('opens a view by its line, and leaves a click that asks for a new tab to the browser', async () => {
    const { onOpenView, idOf } = await mount('List');
    await openViews();
    expect(await fireEvent.click(await menuLine('Board'), { ctrlKey: true })).toBe(true);
    expect(onOpenView).not.toHaveBeenCalled();
    await openViews();
    // The line of the view shown changes nothing.
    await fireEvent.click(await menuLine('List'));
    expect(onOpenView).not.toHaveBeenCalled();
    await openViews();
    expect(await fireEvent.click(await menuLine('Board'))).toBe(false);
    expect(onOpenView).toHaveBeenCalledWith(idOf('Board'));
  });

  it('says the view shown as it changes, in a quiet status, and not a new name', async () => {
    const { board, show, idOf } = await mount('List');
    const said = screen.getByTestId('view-shown');
    const check = (button: string, status: string): void => {
      expect(toolButton('views')).toHaveTextContent(button);
      expect(said.textContent.trim()).toBe(`Now showing: ${status}`);
    };
    const shown = idOf('Board');
    const rename = async (title: string): Promise<void> => {
      await board.changeView(shown, (current) => ({ ...current, title }), 'renameView');
      await settled();
    };
    expect(said).toHaveAttribute('role', 'status');
    check('List', 'List');
    await show('Board');
    check('Board', 'Board');

    // Renamed (here or by someone else) it is the same view: the button says so, the status not.
    await rename('Boarding');
    check('Boarding', 'Board');
    await show('List');
    check('List', 'List');

    // Another view of the same name: the same words, said again as a new line.
    await rename('List');
    const line = said.firstElementChild;
    await show(shown);
    check('List', 'List');
    expect(said.firstElementChild).not.toBe(line);
  });

  it('"New" asks for a card', async () => {
    const { onAddCard } = await mount('List');
    await fireEvent.click(within(header()).getByRole('button', { name: 'New' }));
    expect(onAddCard).toHaveBeenCalledTimes(1);
  });

  const search = (): HTMLElement => one(header(), '[data-testid="view-search"]');
  const searchField = (): HTMLElement =>
    within(header()).getByRole('searchbox', { name: 'Search cards' });

  it('opens the search field in place of its button, and gives the text to the page as it is typed', async () => {
    await mount('List');
    expect(search()).toHaveClass('hidden');
    await fireEvent.click(toolButton('search'));
    await tick();
    expect(search()).not.toHaveClass('hidden');
    expect(hasTool('search')).toBe(false);
    const field = searchField();
    expect(field).toHaveFocus();
    // The button of the views stays as it was.
    expect(toolButton('views')).toHaveTextContent('List');
    await fireEvent.input(field, { target: { value: 'alp' } });
    expect(screen.getByTestId('search-text')).toHaveTextContent('alp');
    // With text it stays open when the focus leaves.
    await fireEvent.blur(field);
    expect(search()).not.toHaveClass('hidden');
    await fireEvent.keyDown(field, { key: 'Escape' });
    expect(screen.getByTestId('search-text')).toHaveTextContent('');
    expect(search()).toHaveClass('hidden');
    expect(toolButton('search')).toHaveFocus();
    // Clicking the focused search button again immediately reopens and focuses the field.
    await fireEvent.click(toolButton('search'));
    expect(search()).not.toHaveClass('hidden');
    expect(searchField()).toHaveFocus();
  });

  it('gives an empty search field back to its button when the focus leaves it', async () => {
    await mount('List');
    vi.spyOn(document, 'hasFocus').mockReturnValue(true);
    await fireEvent.click(toolButton('search'));
    await tick();
    await fireEvent.blur(searchField());
    await tick();
    expect(search()).toHaveClass('hidden');
    expect(toolButton('search')).toBeVisible();
    vi.restoreAllMocks();
  });

  it.each([
    ['gallery', { group: false, sort: true, filter: true }],
    ['calendar', { group: false, sort: false, filter: true }],
  ] as const)('has for a %s only the tools it takes', async (viewType, tools) => {
    const fields = { ...SMALL.views[0]?.fields, viewType };
    await mount('Shown', { ...SMALL, views: [{ id: 'v', title: 'Shown', fields }] });
    for (const [tool, there] of Object.entries(tools)) expect(hasTool(tool)).toBe(there);
  });
});

describe('a reader who may only look', () => {
  /** The list of the views switches, and offers nothing else: nor are the views moved. */
  async function onlySwitches(): Promise<void> {
    await openViews();
    expect(lineTexts()).toEqual(['Board', 'List']);
    expect(viewLinks()).toHaveLength(2);
    expect(all('[data-line-tool], [aria-keyshortcuts]')).toHaveLength(0);
  }

  it('gets the views and the search, and no tool that changes the view', async () => {
    // The seed makes the reader a viewer of the board with this key.
    await mount('List', { ...TWO_VIEWS, key: 'study-notes' });
    expect(toolButton('search')).toBeVisible();
    await onlySwitches();
    for (const name of ['properties', 'group', 'filter', 'sort', 'more', 'rename']) {
      expect(hasTool(name)).toBe(false);
    }
    expect(screen.queryByTestId('new-card')).toBeNull();
  });

  it('as a commenter, gets the views and nothing that moves them', async () => {
    const { board, workspace } = await mount('List');
    const me = workspace.me?.id;
    board.members = board.members.map((member) =>
      member.userId === me ? { ...member, role: 'commenter', effectiveRole: 'commenter' } : member,
    );
    board.permissions = { ...READ_ONLY_PERMISSIONS, canComment: true };
    expect(board.role).toBe('commenter');
    await onlySwitches();
  });
});

describe('views', () => {
  it.each([
    ['Add gallery view', 'Gallery view', 'gallery', ['__title']],
    ['Duplicate view', 'List copy', 'table', [STATUS]],
  ])('%s makes a view of its kind, under a name that says so, and shows it', async (...row) => {
    const [line, title, viewType, shownProperties] = row;
    const { board, onOpenView, idOf } = await mount('List');
    await openViews();
    await choose(line);
    await waitFor(() => {
      expect(onOpenView).toHaveBeenCalledTimes(1);
    });
    expect(board.view(idOf(title))?.fields).toMatchObject({ viewType, shownProperties });
    expect(onOpenView).toHaveBeenCalledWith(idOf(title));
  });

  it('moves a view down and up with Alt and the arrows, the list open and the focus on its line', async () => {
    const { workspace, idOf, order } = await mount('List');
    await openViews();
    const boardId = idOf('Board');
    const line = (): HTMLElement =>
      one(document, `[data-line="${boardId}"] [data-action="${boardId}"]`);
    const move = (key: string): Promise<boolean> =>
      fireEvent.keyDown(line(), { key, altKey: true });
    const [apart, back] = [
      ['List', 'Board'],
      ['Board', 'List'],
    ];
    // The keys are the line's, and named there: those that do something, at the top down alone.
    expect(line().getAttribute('aria-keyshortcuts')).toBe('Alt+ArrowDown');

    line().focus();
    await move('ArrowDown');
    await tick();
    expect(lineTexts().slice(0, 2)).toEqual(apart);
    // Still open, the focus on Board's line where it went, and its place said.
    expect(document.activeElement).toBe(line());
    expect(screen.getByText('Board is now 2 of 2')).toBeInTheDocument();
    expect(line().getAttribute('aria-keyshortcuts')).toBe('Alt+ArrowUp');
    await settled();
    expect(order()).toEqual(apart);
    // Past the end, nothing.
    await move('ArrowDown');
    await settled();
    expect(order()).toEqual(apart);

    await move('ArrowUp');
    await tick();
    expect(lineTexts().slice(0, 2)).toEqual(back);
    expect(document.activeElement).toBe(line());
    await settled();
    await workspace.undoLast();
    await tick();
    expect(lineTexts().slice(0, 2)).toEqual(apart);
  });

  it('says where a view moved and refused is, back where it is stored, said once', async () => {
    const { workspace, backend, idOf } = await mount('List');
    vi.spyOn(backend, 'moveView').mockRejectedValue(new BackendError(403, { detail: 'no' }));
    await openViews();
    await fireEvent.click(lineTool(idOf('Board'), 'move-down'));
    await tick();
    expect(screen.getByText('Board is now 2 of 2')).toBeInTheDocument();
    await settled();
    expect(lineTexts().slice(0, 2)).toEqual(['Board', 'List']);
    expect(screen.getByText('Board is now 1 of 2')).toBeInTheDocument();
    expect(workspace.problems).toHaveLength(1);
  });

  it('does not treat a rapid second move of the same view as a refusal of the first', async () => {
    const [first] = TWO_VIEWS.views;
    if (!first) throw new Error('missing view');
    const views = [...TWO_VIEWS.views, { ...first, id: 'third', title: 'Third' }];
    const { workspace, backend, idOf } = await mount('List', { ...TWO_VIEWS, views });
    let release = (): void => undefined;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    const send = backend.moveView.bind(backend);
    vi.spyOn(backend, 'moveView').mockImplementationOnce(async (...move) => {
      await gate;
      return send(...move);
    });
    await openViews();
    const said = announced();
    for (const place of ['Board is now 2 of 3', 'Board is now 3 of 3']) {
      await fireEvent.click(lineTool(idOf('Board'), 'move-down'));
      await tick();
      expect(screen.getByText(place)).toBeInTheDocument();
    }
    release();
    await settled();
    expect(lineTexts().slice(0, 3)).toEqual(['List', 'Third', 'Board']);
    expect(said).toEqual(['Board is now 2 of 3', 'Board is now 3 of 3']);
    expect(workspace.problems).toEqual([]);
  });

  it('announces a move once when the server updates companion views atomically', async () => {
    const { workspace, idOf } = await mount('List');
    await openViews();
    const said = announced();
    await press(lineTool(idOf('Board'), 'move-down'));
    expect(lineTexts().slice(0, 2)).toEqual(['List', 'Board']);
    expect(said).toEqual(['Board is now 2 of 2']);
    expect(workspace.problems).toEqual([]);
  });

  it('has buttons at the end of each line for a pointer, closed at the ends, which keep the list open', async () => {
    const { idOf } = await mount('List');
    await openViews();
    const [boardId, listId] = [idOf('Board'), idOf('List')];
    expect(lineTools(boardId).map((tool) => tool.title)).toEqual([
      'Move Board up (Alt+↑)',
      'Move Board down (Alt+↓)',
    ]);
    // Items of the menu, named, for a screen reader read by touch; not Bits UI's, which its
    // arrows go to: those go from line to line.
    for (const tool of lineTools(boardId)) {
      expect(tool.getAttribute('role')).toBe('menuitem');
      expect(tool.getAttribute('aria-label')).toMatch(/^Move Board (up|down)$/);
      expect(tool.hasAttribute('data-dropdown-menu-item')).toBe(false);
      expect(tool.tabIndex).toBe(-1);
    }
    // A line is said as one of the lines the arrows go to, the buttons not counted.
    const lines = menuLines();
    for (const [index, line] of lines.entries()) {
      expect(line).toHaveAttribute('aria-posinset', String(index + 1));
      expect(line).toHaveAttribute('aria-setsize', String(lines.length));
    }
    const disabled = (viewId: string): boolean[] => lineTools(viewId).map((tool) => tool.disabled);
    expect(disabled(boardId)).toEqual([true, false]);
    expect(disabled(listId)).toEqual([false, true]);

    await fireEvent.click(lineTool(boardId, 'move-down'));
    await tick();
    expect(lineTexts().slice(0, 2)).toEqual(['List', 'Board']);
    expect(document.activeElement?.getAttribute('data-action')).toBe(boardId);
    expect(screen.getByText('Board is now 2 of 2')).toBeInTheDocument();
    expect(disabled(boardId)).toEqual([false, true]);
  });

  it('adds a view at the end of a list somebody put in order', async () => {
    const { idOf, order } = await mount('List');
    await openViews();
    await press(lineTool(idOf('List'), 'move-up'));
    expect(order()).toEqual(['List', 'Board']);
    await choose('Add calendar view');
    await waitFor(() => {
      expect(order()).toEqual(['List', 'Board', 'Calendar view']);
    });
  });

  /** Opens the field of the view's name and types into it. */
  async function rename(typed: string): Promise<HTMLElement> {
    await openViews();
    await choose('Rename view');
    const name = await screen.findByLabelText('View name');
    await fireEvent.input(name, { target: { value: typed } });
    return name;
  }

  it('renames a view with Enter, and not at all after Escape', async () => {
    const { view } = await mount('List');
    await openViews();
    await choose('Rename view');
    const name = await screen.findByLabelText('View name');
    expect(name).toHaveValue('List');
    await fireEvent.input(name, { target: { value: '  Everything ' } });
    await fireEvent.keyDown(name, { key: 'Enter' });
    const closed = async (): Promise<void> => {
      await settled();
      await waitFor(() => {
        expect(screen.queryByLabelText('View name')).toBeNull();
      });
      expect(view().title).toBe('Everything');
    };
    await closed();
    await fireEvent.keyDown(await rename('Not this'), { key: 'Escape' });
    await closed();
  });

  it('renames the view it was opened for, also when another is shown before it closes', async () => {
    const { order, show } = await mount('List');
    const name = await rename('Mine');
    // The address goes back to another view (the browser's back) while the field is open.
    await show('Board');
    await fireEvent.keyDown(name, { key: 'Enter' });
    await settled();
    expect(order().sort()).toEqual(['Board', 'Mine']);
  });

  it('does not rename while an input method is still composing the name', async () => {
    const { view } = await mount('List');
    await fireEvent.keyDown(await rename('목록'), { key: 'Enter', isComposing: true });
    await settled();
    expect(view().title).toBe('List');
    expect(screen.getByLabelText('View name')).toBeInTheDocument();
  });

  it.each([
    ['only after asking, and undo brings it back', undefined],
    ['it asked about, also when another is shown before the answer', 'Board'],
  ])('deletes the view %s', async (_, other) => {
    const { workspace, order, show } = await mount('List');
    await openViews();
    await choose('Delete view');
    const dialog = await screen.findByTestId('confirm-dialog');
    // The address goes back to another view (the browser's back) while the question is open.
    if (other !== undefined) await show(other);
    expect(dialog).toHaveTextContent('Delete “List”?');
    expect(order()).toHaveLength(2);
    await press(within(dialog).getByRole('button', { name: 'Delete' }));
    expect(order()).toEqual(['Board']);
    await workspace.undoLast();
    expect(order().sort()).toEqual(['Board', 'List']);
  });

  it('cannot delete the last view of a board', async () => {
    await mount('Board', SMALL);
    await openViews();
    expect(await menuLine('Delete view')).toHaveAttribute('data-disabled');
    expect(await menuLine('Duplicate view')).not.toHaveAttribute('data-disabled');
  });
});

describe('grouping', () => {
  it('by another property refills the columns in one change that one undo takes back', async () => {
    const { board, view, fields, workspace } = await mount('Board');
    const before = {
      visibleGroups: ['todo', 'done', ''],
      hiddenGroups: ['doing'],
      collapsedGroups: ['done'],
    };
    await board.setViewFields(view().id, before);
    workspace.undo.clear();
    expect(toolButton('group')).toHaveAccessibleName('Group by: Status');

    await openMenu(toolButton('group'));
    // A board is always grouped by something.
    await menuLine('Status');
    expect(lineTexts()).toEqual(['Status', 'Owner']);
    await choose('Owner');
    await settled();
    expect(fields()).toMatchObject({
      groupBy: OWNER,
      visibleGroups: [''],
      hiddenGroups: [],
      collapsedGroups: [],
    });
    expect(toolButton('group')).toHaveAccessibleName('Group by: Owner');

    await workspace.undoLast();
    expect(fields()).toMatchObject({ groupBy: STATUS, ...before });
    expect(workspace.canUndo).toBe(false);
  });

  it('of a table can be taken off', async () => {
    const { fields } = await mount('List');
    expect(toolButton('group')).toHaveAccessibleName('Group by: None');
    await pick(toolButton('group'), 'Status');
    expect(fields().groupBy).toBe(STATUS);
    expect(fields().visibleGroups).toEqual(['', 'todo', 'doing', 'done']);
    await pick(toolButton('group'), 'Ungroup');
    expect(fields().groupBy).toBe('');
    expect(fields().visibleGroups).toEqual([]);
  });

  it('by the property it already is changes nothing', async () => {
    const { workspace } = await mount('Board');
    await pick(toolButton('group'), 'Status');
    expect(workspace.canUndo).toBe(false);
  });
});

describe('the properties a view shows', () => {
  it('are switched one at a time, each a change of its own', async () => {
    const { fields, workspace } = await mount('List');
    await fireEvent.click(toolButton('properties'));
    const panel = await screen.findByTestId('properties-panel');
    const names = all('[role="switch"]', panel).map((each) => each.getAttribute('aria-label'));
    // A table: its properties, no switch for the title and none for the marks.
    expect(names).toEqual(['Status', 'Owner', 'Note']);
    expect(within(panel).getByLabelText('Status')).toBeChecked();
    expect(within(panel).getByLabelText('Note')).not.toBeChecked();

    await fireEvent.click(within(panel).getByLabelText('Note'));
    await press(within(panel).getByLabelText('Status'));
    expect(fields().shownProperties).toEqual(['note']);
    expect(toolButton('properties')).toHaveAccessibleName('Properties (1)');
    await workspace.undoLast();
    expect(fields().shownProperties).toEqual([STATUS, 'note']);
    expect(toolButton('properties')).toHaveAccessibleName('Properties (2)');
    await workspace.undoLast();
    expect(fields().shownProperties).toEqual([STATUS]);
  });
});

describe('the file of a view', () => {
  it('is named by the board and the view, without what a system refuses or what turns the name', () => {
    expect(csvFileName('Plan', 'Week 1')).toBe('Plan - Week 1.csv');
    expect(csvFileName('a/b: c?', 'd')).toBe('a_b_ c_ - d.csv');
    // U+202E would show the name backwards; U+200B is not seen.
    expect(csvFileName('Report\u202eplh', 'x\u200by')).toBe('Reportplh - xy.csv');
  });
});
