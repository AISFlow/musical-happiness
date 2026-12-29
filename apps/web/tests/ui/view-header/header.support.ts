/** The header of a view over a small board, its tools, and the menus behind them. */
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { onTestFinished, vi } from 'vitest';

import type { FilterGroup } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';
import type { MemoryBackend } from '$lib/state/memory/backend.ts';
import type { SeedTemplate } from '$lib/state/memory/seed.ts';

import { openFirstBoard, setup, SMALL, STATUS } from '../../state/support.ts';

import Harness from './Harness.svelte';

export const EMPTY_FILTER: FilterGroup = { operation: 'and', filters: [] };

/** The small board with a second view, a table, and a text property. */
export const TWO_VIEWS: SeedTemplate = {
  ...SMALL,
  board: {
    ...SMALL.board,
    cardProperties: [
      ...SMALL.board.cardProperties,
      { id: 'note', name: 'Note', type: 'text', options: [] },
    ],
  },
  views: [
    ...SMALL.views,
    {
      id: 'list',
      title: 'List',
      fields: {
        viewType: 'table',
        groupBy: '',
        shownProperties: [STATUS],
        visibleGroups: [],
        hiddenGroups: [],
        sort: [],
        filter: EMPTY_FILTER,
      },
    },
  ],
};

export interface Mounted {
  board: BoardStore;
  workspace: Workspace;
  backend: MemoryBackend;
  onOpenView: ReturnType<typeof vi.fn<(viewId: string) => void>>;
  onAddCard: ReturnType<typeof vi.fn<() => void>>;
  /** The view the header is shown for, as the store has it now. */
  view: () => NonNullable<ReturnType<BoardStore['view']>>;
  /** The fields of that view. */
  fields: () => NonNullable<ReturnType<BoardStore['view']>>['fields'];
  /** The identifier of a view, by its title. */
  idOf: (title: string) => string;
  /** The titles of the board's views, in their order. */
  order: () => string[];
  /** Shows another view (by its title or identifier), as the board page does when the address changes. */
  show: (title: string) => Promise<void>;
  unmount: () => void;
}

export async function mount(title: string, template: SeedTemplate = TWO_VIEWS): Promise<Mounted> {
  const { board, workspace, backend } = await openFirstBoard(setup([template]));
  const find = (wanted: string): string | undefined =>
    board.views.find((view) => view.id === wanted || view.title === wanted)?.id;
  const viewId = find(title);
  if (viewId === undefined) throw new Error(`no view called ${title}`);
  const onOpenView = vi.fn<(viewId: string) => void>();
  const onAddCard = vi.fn<() => void>();
  const { unmount, rerender } = render(Harness, {
    props: { board, viewId, onOpenView, onAddCard },
  });
  const view = (): ReturnType<Mounted['view']> => {
    const found = board.view(viewId);
    if (!found) throw new Error('the view is gone');
    return found;
  };
  return {
    board,
    workspace,
    backend,
    onOpenView,
    onAddCard,
    view,
    fields: () => view().fields,
    idOf: (wanted) => find(wanted) ?? '',
    order: () => board.orderedViews.map((each) => each.title),
    show: (other) => rerender({ board, viewId: find(other) ?? '', onOpenView, onAddCard }),
    unmount,
  };
}

/** The one element there has to be. */
export function one(root: ParentNode | undefined, selector: string): HTMLElement {
  const found = root?.querySelector<HTMLElement>(selector);
  if (!found) throw new Error(`no ${selector}`);
  return found;
}

export const header = (): HTMLElement => screen.getByTestId('view-header');
export const toolButton = (name: string): HTMLElement => one(header(), `[data-tool="${name}"]`);
export const hasTool = (name: string): boolean =>
  header().querySelector(`[data-tool="${name}"]`) !== null;

/** Opens a dropdown the way a mouse does: its click counts one (Bits UI takes one of 0 for a key's). */
export async function openMenu(trigger: HTMLElement): Promise<void> {
  await fireEvent.pointerDown(trigger, { button: 0, ctrlKey: false, pointerType: 'mouse' });
  await fireEvent.click(trigger, { detail: 1 });
  await tick();
}

/*
 * What opens next to a button (a popover, a dropdown) is placed by measuring
 * the button. A simulated page measures nothing, the placing code concludes
 * that the button is out of sight and hides what it opened, and a query by
 * role and name then finds no name. So what is inside a popover or a menu is
 * found by its label or its text here; that it has its role and name for a
 * screen reader is checked in the browser.
 */

export const all = <T extends HTMLElement>(selector: string, root: ParentNode = document): T[] => [
  ...root.querySelectorAll<T>(selector),
];
/** The lines of the menu that is open, not the tools at their ends. */
export const menuLines = (): HTMLElement[] => all('[role="menuitem"]:not([data-line-tool])');
/** The tools at the end of the line of a view, by their names. */
export const lineTools = (viewId: string): HTMLButtonElement[] =>
  all(`[data-line="${viewId}"] [data-line-tool]`);
/** The tool `id` (`move-up`, `move-down`) at the end of the line of a view. */
export const lineTool = (viewId: string, id: string): HTMLElement =>
  one(document, `[data-line="${viewId}"] [data-line-tool][data-action="${id}"]`);
export const lineTexts = (): string[] => menuLines().map((line) => line.textContent.trim());
/** The lines of the open list of views that are views: links to them. */
export const viewLinks = (): HTMLAnchorElement[] => all('a[role="menuitem"]');

export async function menuLine(name: string): Promise<HTMLElement> {
  return waitFor(() => {
    const line = menuLines().find((each) => each.textContent.trim() === name);
    if (!line) throw new Error(`no line "${name}" among ${lineTexts().join(', ')}`);
    return line;
  });
}

export async function choose(name: string): Promise<void> {
  await fireEvent.click(await menuLine(name));
  await tick();
}

/** Lets a write reach the backend and its answer come back. */
export async function settled(): Promise<void> {
  for (let turn = 0; turn < 6; turn += 1) await new Promise((resolve) => setTimeout(resolve, 0));
}

/** Presses something and lets what it writes be answered. */
export async function press(element: HTMLElement): Promise<void> {
  await fireEvent.click(element);
  await settled();
}

/** Opens a menu, chooses a line of it, and lets what it writes be answered. */
export async function pick(trigger: HTMLElement, name: string): Promise<void> {
  await openMenu(trigger);
  await choose(name);
  await settled();
}

export const openViews = (): Promise<void> => openMenu(toolButton('views'));

/** What the list of views says of the moves, each word once it is said, until the test ends. */
export function announced(): string[] {
  const said: string[] = [];
  const region = one(document, 'span[aria-live="polite"]');
  const observer = new MutationObserver(() => {
    const text = region.textContent.trim();
    if (text) said.push(text);
  });
  observer.observe(region, { childList: true, characterData: true, subtree: true });
  onTestFinished(() => {
    observer.disconnect();
  });
  return said;
}
