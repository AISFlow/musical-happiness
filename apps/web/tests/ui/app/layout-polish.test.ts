/**
 * Regression tests for `frontend-layout-polish`:
 * 1. `TopBar` + `container-bar-tools`: Wiki, Course, and Diary tool registration,
 *    clean teardown, and narrow `bar-menu` action folding.
 * 2. `TodayHubPage`: 3-tab switcher (`All`, `Today's learning`, `Today's reviews`),
 *    roving keyboard navigation, and zero duplicate inner `<h2>` heading.
 * 3. `UnitView` + `CourseUnitContent`: single-row `unit-meta-row` and inline
 *    `unit-notes-add` beside `CommentReactions` without empty `border-t`.
 * 4. `CardContent` + `CardAttachments` + `SubcardsSection`: folded empty sub-cards
 *    and attachments on one action row, drag-drop expansion, and empty `CardComments`
 *    without a redundant `"No comments yet."` paragraph.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { createRawSnippet, tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import CourseUnitContent from '../../../src/app/CourseUnitContent.svelte';
import { Router } from '../../../src/app/router.svelte.ts';
import TodayHubPage from '../../../src/app/TodayHubPage.svelte';
import CardContent from '$lib/features/card/CardContent.svelte';
import { UnitOpenings } from '$lib/features/course/unit-openings.svelte.ts';
import UnitView from '$lib/features/course/UnitView.svelte';
import {
  containerBarToolsOf,
  courseBarTools,
  diaryBarTools,
  narrowContainerActions,
  registerContainerBarTools,
  wikiBarTools,
} from '$lib/features/shell/container-bar-tools.svelte.ts';
import TopBar from '$lib/features/shell/TopBar.svelte';
import { CardStore, CourseStore, UnitStore } from '$lib/state/index.ts';

import { openFirstBoard, settle, setup } from '../../state/support.ts';

afterEach(() => {
  vi.unstubAllGlobals();
  cleanup();
});

describe('TopBar container tools registry and narrow folding', () => {
  it('registers, renders, folds narrow actions, and tears down Wiki, Course, and Diary tools', async () => {
    const made = setup();
    await made.workspace.load();
    const wsId = made.world.workspace.id;

    const course = await made.backend.course.createCourse(wsId, {
      title: 'Linear Algebra',
      visibility: 'open',
    });
    await made.workspace.load();

    const onShare = vi.fn();
    const onTrash = vi.fn();
    const onAddMeeting = vi.fn();
    const onAddExam = vi.fn();
    const onEdit = vi.fn();
    const onDelete = vi.fn();

    // Mount TopBar BEFORE any container registers tools on `workspace` to guard
    // reactive subscription when `TopBar` evaluates `containerBarToolsOf` first.
    const view = render(TopBar, {
      workspace: made.workspace,
      containerId: course.id,
      sharedHref: (cid: string, token: string) => `/shared/${cid}?r=${token}`,
      menuButton: false,
      onOpenSidebar: () => undefined,
    });
    expect(screen.queryByTestId('share-course')).toBeNull();

    const unregister = registerContainerBarTools(made.workspace, course.id, () =>
      courseBarTools({
        title: 'Linear Algebra',
        canEdit: true,
        canManage: true,
        onShare,
        onTrash,
        onNewMeeting: onAddMeeting,
        onNewExam: onAddExam,
        onEdit,
        onDelete,
      }),
    );
    await tick();

    await fireEvent.click(screen.getByTestId('share-course'));
    expect(onShare).toHaveBeenCalledTimes(1);
    await fireEvent.click(screen.getByTestId('open-unit-trash'));
    expect(onTrash).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId('course-menu')).toBeInTheDocument();

    const courseNarrowIds = narrowContainerActions(
      containerBarToolsOf(made.workspace, course.id),
    ).map((a) => a.id);
    expect(courseNarrowIds).toEqual([
      'share',
      'unit-trash',
      'add-meeting',
      'add-exam',
      'edit-course',
      'delete-course',
    ]);

    unregister();
    await tick();
    expect(containerBarToolsOf(made.workspace, course.id)).toBeUndefined();
    expect(screen.queryByTestId('share-course')).toBeNull();
    expect(screen.queryByTestId('open-unit-trash')).toBeNull();
    expect(screen.queryByTestId('course-menu')).toBeNull();

    const wikiNarrowIds = narrowContainerActions(
      wikiBarTools({
        title: 'Handbook',
        canEdit: true,
        canManage: true,
        onShare,
        onTrash,
        onEdit,
        onDelete,
      }),
    ).map((a) => a.id);
    expect(wikiNarrowIds).toEqual(['share', 'page-trash', 'edit-wiki', 'delete-wiki']);

    const diaryNarrowIds = narrowContainerActions(
      diaryBarTools({
        title: 'My Diary',
        onRename: vi.fn(),
        onTrash,
        onDelete,
      }),
    ).map((a) => a.id);
    expect(diaryNarrowIds).toEqual(['rename', 'trash', 'delete']);

    view.unmount();
  });
});

describe('TodayHubPage consolidated 3-tab switcher', () => {
  it('switches between All, Today’s learning, and Today’s reviews without duplicate h2', async () => {
    const made = setup();
    await made.workspace.load();
    history.replaceState(null, '', '/today');
    const router = new Router('');

    const view = render(TodayHubPage, { workspace: made.workspace, router });
    const pageEl = await screen.findByTestId('today-hub-page');
    expect(pageEl.querySelector('h2')).toBeNull();

    const tabAll = screen.getByTestId('today-tab-all');
    const tabLearning = screen.getByTestId('today-tab-learning');
    const tabReviews = screen.getByTestId('today-tab-reviews');
    expect(tabAll).toHaveAttribute('aria-selected', 'true');

    await fireEvent.keyDown(tabAll, { key: 'ArrowRight' });
    expect(tabLearning).toHaveAttribute('aria-selected', 'true');
    expect(await screen.findByTestId('learning-today-view')).toBeInTheDocument();

    await fireEvent.click(tabReviews);
    expect(tabReviews).toHaveAttribute('aria-selected', 'true');
    expect(await screen.findByTestId('today-reviews-screen')).toBeInTheDocument();

    await fireEvent.keyDown(tabReviews, { key: 'Home' });
    expect(tabAll).toHaveAttribute('aria-selected', 'true');

    view.unmount();
  });
});

describe('UnitView metadata row and CourseUnitContent inline notes action', () => {
  it('places unit progress & schedule controls in unit-meta-row and folds empty unit notes inline', async () => {
    const made = setup();
    await made.workspace.load();
    const course = await made.backend.course.createCourse(made.world.workspace.id, {
      title: 'Algorithms',
      visibility: 'private',
    });
    const created = await made.backend.course.createUnit(course.id, {
      kind: 'unit',
      title: 'Graph Traversal',
      amount: 30,
      amountUnit: 'minutes',
    });

    const courseStore = new CourseStore(made.workspace, course.id);
    await courseStore.load();
    const unitStore = new UnitStore(courseStore, created.id);
    await unitStore.load();
    await waitFor(() => {
      expect(unitStore.status).toBe('ready');
    });
    const unit = courseStore.units.find((u) => u.id === created.id);
    if (!unit) throw new Error('missing unit');
    const openings = new UnitOpenings();

    const view = render(UnitView, {
      course: courseStore,
      store: unitStore,
      unit,
      openings,
      body: createRawSnippet(() => ({ render: () => '<div></div>' })),
    });
    const metaRow = screen.getByTestId('unit-meta-row');
    expect(metaRow.querySelector('[data-testid="unit-progress-controls"]')).not.toBeNull();
    expect(metaRow.querySelector('[data-testid="unit-schedule-controls"]')).not.toBeNull();
    view.unmount();

    const contentView = render(CourseUnitContent, {
      workspace: made.workspace,
      store: courseStore,
      unit: unitStore,
      openings,
      outlined: () => undefined,
    });
    const footer = screen.getByTestId('unit-footer-actions');
    expect(footer.querySelector('[data-testid="unit-notes-add"]')).not.toBeNull();
    expect(screen.queryByTestId('unit-notes-panel')).toBeNull();

    await fireEvent.click(screen.getByTestId('unit-notes-add'));
    expect(await screen.findByTestId('unit-notes-panel')).toBeInTheDocument();

    contentView.unmount();
    unitStore.close();
    courseStore.close();
  });
});

describe('CardContent blank-card folding and empty CardComments cleanup', () => {
  it('folds empty sub-cards & attachments onto card-inline-actions, expands on drag/click, and omits empty comment filler', async () => {
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe = vi.fn();
        unobserve = vi.fn();
        disconnect = vi.fn();
      },
    );
    const made = setup();
    const { board } = await openFirstBoard(made);
    const created = await board.createCard({ title: '' });
    if (!created) throw new Error('failed to create blank card');

    const card = new CardStore(board, created.id, () => undefined);
    await card.load();
    await waitFor(() => {
      expect(card.status).toBe('ready');
    });

    const view = render(CardContent, {
      board,
      view: board.views[0],
      card,
      frame: 'dialog',
      cardHref: (id: string) => `/card/${id}`,
      onClose: () => undefined,
    });

    const inlineRow = screen.getByTestId('card-inline-actions');
    expect(inlineRow.querySelector('[data-testid="card-subcards-add"]')).not.toBeNull();
    expect(inlineRow.querySelector('[data-testid="card-attachments"]')).not.toBeNull();
    expect(screen.queryByTestId('card-subcards')).toBeNull();

    // Empty comments keep heading without "No comments yet." filler.
    const commentsSection = screen.getByTestId('card-comments');
    expect(commentsSection).toHaveTextContent('Comments 0');
    expect(commentsSection).not.toHaveTextContent('No comments yet.');

    // Dragging files onto folded card-attachments immediately expands full drop section.
    const dt = { types: ['Files'], files: [] };
    await fireEvent.dragEnter(screen.getByTestId('card-attachments'), { dataTransfer: dt });
    await tick();
    expect(screen.getByTestId('card-attachments').tagName).toBe('SECTION');
    await fireEvent.dragLeave(screen.getByTestId('card-attachments'), { dataTransfer: dt });
    await tick();
    expect(screen.getByTestId('card-attachments').tagName).toBe('DIV');

    // Clicking "+ Sub-cards" expands full sub-cards section and focuses input.
    await fireEvent.click(screen.getByTestId('card-subcards-add'));
    await tick();
    expect(screen.getByTestId('card-subcards')).toBeInTheDocument();
    expect(document.activeElement).toBe(screen.getByTestId('subcard-new-input'));

    view.unmount();
    card.close();
    await settle();
  });
});
