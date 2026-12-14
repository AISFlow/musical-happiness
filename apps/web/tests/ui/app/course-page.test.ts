/**
 * Regression tests for `CoursePage.svelte`:
 * 1. When opened on a deleted unit's URL (`[data-testid="not-found"]`) and the
 *    unit is restored while live container notifications are missed, a
 *    `{ kind: 'resync' }` event re-evaluates `course.units` and replaces the
 *    failed `UnitStore` so the unit body renders.
 * 2. Deleting the currently open root unit via its row `ActionMenu` and
 *    `ConfirmDialog`, redirecting to the next unit when HTTP DELETE settles,
 *    and restoring it via `TrashDialog` with a live WS `units` notification
 *    keeps `PageTree` reactive alongside `CourseProgressBar` (guards against
 *    the `svelte@5.61.0` regression where `PageTree`'s `{#each rows}` wedged
 *    permanently after the redirect).
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import CoursePage from '../../../src/app/CoursePage.svelte';
import { Router } from '../../../src/app/router.svelte.ts';
import { containerBarToolsOf } from '$lib/features/shell/container-bar-tools.svelte.ts';
import type { ChangeListener } from '$lib/state/backend.ts';

import { settle, setup, text } from '../../state/support.ts';

afterEach(() => {
  cleanup();
  localStorage.clear();
});

function unitTreeShape(): string[] {
  const tree = screen.getByTestId('unit-tree');
  return [...tree.querySelectorAll('[role="treeitem"]')].map(
    (item) =>
      `${'  '.repeat(Number(item.getAttribute('aria-level')) - 1)}${item.getAttribute('aria-label') ?? ''}`,
  );
}

describe('CoursePage resync recovery', () => {
  it('clears not-found and renders the restored unit body after a missed live event and resync', async () => {
    const made = setup();
    await made.workspace.load();
    const workspaceId = made.world.workspace.id;

    const course = await made.backend.course.createCourse(workspaceId, {
      title: 'Distributed Systems',
      visibility: 'open',
    });
    await made.backend.course.createUnit(course.id, { kind: 'unit', title: 'Logical Clocks' });
    const deleted = await made.backend.course.createUnit(course.id, {
      kind: 'unit',
      title: 'Consensus',
    });
    await made.backend.course.patchUnit(course.id, deleted.id, {
      body: text('Paxos and Raft'),
      readAt: deleted.updatedAt,
    });
    await made.backend.course.deleteUnit(course.id, deleted.id);

    const realWatch = made.backend.watchContainer.bind(made.backend);
    let courseListener: ChangeListener | undefined;
    let dropLive = false;
    vi.spyOn(made.backend, 'watchContainer').mockImplementation((containerId, listener) => {
      if (containerId === course.id) {
        courseListener = listener;
        return realWatch(containerId, (change) => {
          if (!dropLive) listener(change);
        });
      }
      return realWatch(containerId, listener);
    });

    history.replaceState(null, '', `/w/${workspaceId}/courses/${course.id}/${deleted.id}`);
    const router = new Router('');
    const view = render(CoursePage, { workspace: made.workspace, router });

    await waitFor(() => {
      expect(screen.getByTestId('not-found')).toBeInTheDocument();
    });
    expect(screen.queryByTestId('unit-body')).toBeNull();

    // Restore directly on the backend while live container notifications are missed.
    dropLive = true;
    await made.backend.course.restoreUnit(course.id, deleted.id);
    await settle();
    expect(screen.getByTestId('not-found')).toBeInTheDocument();

    // Reconnect resync refreshes `course.units`, re-running `showUnit(target)`.
    dropLive = false;
    if (!courseListener) throw new Error('expected course container listener');
    courseListener({ kind: 'resync' });

    await waitFor(() => {
      expect(screen.queryByTestId('not-found')).toBeNull();
      expect(screen.getByTestId('unit-body')).toHaveTextContent('Paxos and Raft');
    });

    view.unmount();
  });
});

interface HeldChangeQueue {
  hold: boolean;
  readonly queued: Parameters<ChangeListener>[0][];
  flush(): void;
}

function holdCourseChanges(
  backend: ReturnType<typeof setup>['backend'],
  courseId: string,
): HeldChangeQueue {
  const realWatch = backend.watchContainer.bind(backend);
  let listener: ChangeListener | undefined;
  const queue: HeldChangeQueue = {
    hold: false,
    queued: [],
    flush() {
      queue.hold = false;
      while (queue.queued.length > 0) {
        const next = queue.queued.shift();
        if (next) listener?.(next);
      }
    },
  };
  vi.spyOn(backend, 'watchContainer').mockImplementation((containerId, cb) => {
    if (containerId !== courseId) return realWatch(containerId, cb);
    listener = cb;
    return realWatch(containerId, (change) => {
      if (queue.hold) queue.queued.push(change);
      else cb(change);
    });
  });
  return queue;
}

async function seedCourseWithThreeUnits(made: ReturnType<typeof setup>, workspaceId: string) {
  const course = await made.backend.course.createCourse(workspaceId, {
    title: 'Personal Study',
    visibility: 'private',
  });
  const part1 = await made.backend.course.createUnit(course.id, {
    kind: 'chapter',
    title: 'Part 1',
  });
  await made.backend.course.createUnit(course.id, {
    kind: 'unit',
    title: 'Unit A',
    parentId: part1.id,
  });
  const unitB = await made.backend.course.createUnit(course.id, {
    kind: 'unit',
    title: 'Unit B',
    parentId: part1.id,
  });
  await made.backend.course.moveUnit(course.id, unitB.id, { parentId: part1.id, after: '' });
  const unitC = await made.backend.course.createUnit(course.id, { kind: 'unit', title: 'Unit C' });
  return { course, unitB, unitC };
}

describe('CoursePage delete and restore reactivity', () => {
  it('keeps PageTree reactive after deleting the open unit via ActionMenu and restoring from Trash', async () => {
    const made = setup();
    await made.workspace.load();
    const workspaceId = made.world.workspace.id;
    const { course, unitB, unitC } = await seedCourseWithThreeUnits(made, workspaceId);
    const changes = holdCourseChanges(made.backend, course.id);

    const realDelete = made.backend.course.deleteUnit.bind(made.backend.course);
    let releaseDelete: (() => void) | undefined;
    vi.spyOn(made.backend.course, 'deleteUnit').mockImplementation(async (cId, uId) => {
      changes.hold = true;
      await realDelete(cId, uId);
      await new Promise<void>((resolve) => {
        releaseDelete = resolve;
      });
    });

    const realRestore = made.backend.course.restoreUnit.bind(made.backend.course);
    let releaseRestore: (() => void) | undefined;
    vi.spyOn(made.backend.course, 'restoreUnit').mockImplementation(async (cId, uId) => {
      changes.hold = true;
      const restored = await realRestore(cId, uId);
      await new Promise<void>((resolve) => {
        releaseRestore = resolve;
      });
      return restored;
    });

    history.replaceState(null, '', `/w/${workspaceId}/courses/${course.id}/${unitC.id}`);
    const router = new Router('');
    const view = render(CoursePage, { workspace: made.workspace, router });

    await waitFor(() => {
      expect(unitTreeShape()).toEqual(['Part 1', 'Unit C']);
    });
    await fireEvent.click(screen.getByRole('button', { name: 'Part 1' }));
    await waitFor(() => {
      expect(unitTreeShape()).toEqual(['Part 1', '  Unit B', '  Unit A', 'Unit C']);
    });

    // Delete Unit C via its row ActionMenu and ConfirmDialog.
    await fireEvent.click(screen.getByRole('button', { name: 'Menu of the unit Unit C' }));
    const deleteAction = await waitFor(() => {
      const el = document.querySelector<HTMLElement>('[data-action="delete"]');
      if (!el) throw new Error('expected delete action in menu');
      return el;
    });
    await fireEvent.click(deleteAction);

    const confirmButton = await waitFor(() => {
      const buttons = screen.getByTestId('confirm-dialog').querySelectorAll<HTMLElement>('button');
      const target = [...buttons].find((button) => button.textContent.trim() === 'Delete');
      if (!target) throw new Error('expected Delete confirmation button');
      return target;
    });
    await fireEvent.click(confirmButton);
    await waitFor(() => {
      expect(unitTreeShape()).toEqual(['Part 1', '  Unit B', '  Unit A']);
    });
    expect(screen.getByTestId('course-progress-text')).toHaveTextContent('0% (0/2 units)');

    // HTTP 204 DELETE resolves before WS blocksDeleted arrives, redirecting to Unit B.
    releaseDelete?.();
    await settle();
    await waitFor(() => {
      expect(router.route.kind === 'course' && router.route.unitId).toBe(unitB.id);
    });
    changes.flush();
    await settle();

    // Restore Unit C from TrashDialog with live WS event arriving ahead of POST /restore resolving.
    containerBarToolsOf(made.workspace, course.id)?.trash?.onOpen();
    const restoreButton = await waitFor(() =>
      screen.getByRole('button', { name: 'Restore Unit C' }),
    );
    await fireEvent.click(restoreButton);
    await waitFor(() => {
      expect(changes.queued.length).toBeGreaterThan(0);
    });
    changes.flush();
    releaseRestore?.();
    await settle();

    await waitFor(() => {
      expect(screen.getByTestId('trash-empty')).toBeInTheDocument();
    });
    expect(screen.getByTestId('course-progress-text')).toHaveTextContent('0% (0/3 units)');
    expect(unitTreeShape()).toEqual(['Part 1', '  Unit B', '  Unit A', 'Unit C']);

    view.unmount();
  });
});
