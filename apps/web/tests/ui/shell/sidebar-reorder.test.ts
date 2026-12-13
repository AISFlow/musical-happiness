/**
 * The boards of a category put in another order from the sidebar, with the keyboard as a
 * drag does it with a pointer: the category's whole new order is sent at once, and a
 * refused one is taken back.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { routePath } from '../../../src/app/router.svelte.ts';
import Sidebar from '$lib/features/shell/Sidebar.svelte';
import type { ContainerPlace } from '$lib/logic/urls.ts';
import { BackendError } from '$lib/state/problems.ts';

import { loadTemplates, setup } from '../../state/support.ts';

const scrollIntoView = Object.getOwnPropertyDescriptor(Element.prototype, 'scrollIntoView');

beforeEach(() => {
  Element.prototype.scrollIntoView = () => undefined;
});

afterEach(() => {
  cleanup();
  if (scrollIntoView) Object.defineProperty(Element.prototype, 'scrollIntoView', scrollIntoView);
  else Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
});

async function mounted() {
  const made = setup(await loadTemplates());
  await made.workspace.load();
  const entry = made.workspace.sidebar.find((one) => one.containers.length >= 2);
  if (!entry) throw new Error('no category with two boards');
  render(Sidebar, {
    props: {
      workspace: made.workspace,
      containerId: undefined,
      containerHref: (container: ContainerPlace) =>
        routePath({ workspaceId: container.workspaceId, boardId: container.id }, ''),
      beside: true,
      onOpenContainer: vi.fn(),
      onOpenSettings: vi.fn(),
      onAddBoard: vi.fn(),
      onClose: vi.fn(),
    },
  });
  return { ...made, categoryId: entry.category.id };
}

function shownOrder(workspace: ReturnType<typeof setup>['workspace'], categoryId: string) {
  return (
    workspace.sidebar
      .find((one) => one.category.id === categoryId)
      ?.containers.map((one) => one.id) ?? []
  );
}

/** Picks the first board of the category up with Space, carries it one down, drops it. */
async function carryFirstDown(categoryId: string): Promise<void> {
  const list = document.querySelector(`[data-drag-list="${categoryId}"]`);
  const first = list?.querySelector<HTMLElement>('[data-drag-item]');
  if (!first) throw new Error('no board to carry');
  first.focus();
  await fireEvent.keyDown(first, { key: ' ' });
  await fireEvent.keyDown(window, { key: 'ArrowDown' });
  await fireEvent.keyDown(window, { key: ' ' });
}

describe('the boards of a category, reordered from the sidebar', () => {
  it('sends the whole new order of the category and shows it', async () => {
    const { workspace, backend, categoryId } = await mounted();
    const before = shownOrder(workspace, categoryId);
    const filed = workspace.categories.find((one) => one.id === categoryId)?.containerIds ?? [];
    const reorder = vi.spyOn(backend, 'reorderCategoryContainers');
    const move = vi.spyOn(backend, 'moveContainerToCategory');

    await carryFirstDown(categoryId);

    const [a, b] = before;
    if (!a || !b) throw new Error('two boards expected');
    const expected = filed.filter((id) => id !== a);
    expected.splice(expected.indexOf(b) + 1, 0, a);
    expect(reorder).toHaveBeenCalledExactlyOnceWith(workspace.info?.id, categoryId, expected);
    expect(move).not.toHaveBeenCalled();
    await waitFor(() => {
      expect(shownOrder(workspace, categoryId).slice(0, 2)).toEqual([b, a]);
    });
    expect(screen.getAllByRole('link').length).toBeGreaterThan(1);
  });

  it('puts the boards back where they were when the order is refused', async () => {
    const { workspace, backend, categoryId } = await mounted();
    const before = shownOrder(workspace, categoryId);
    backend.failNext(
      'reorderCategoryContainers',
      new BackendError(400, { detail: 'the new order must list every board of the category' }),
    );

    await carryFirstDown(categoryId);

    await waitFor(() => {
      expect(workspace.problems.length).toBeGreaterThan(0);
    });
    expect(shownOrder(workspace, categoryId)).toEqual(before);
  });
});
