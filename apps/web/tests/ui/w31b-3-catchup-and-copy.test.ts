/**
 * Wave 31B-3 verification suite:
 * - Layout-shift-free loading skeletons, main-landmark preservation, and calm
 *   route-level retry recovery across BoardPage and WikiPage (preserving
 *   remembered wiki pages on bare URLs)
 * - Grouped 8-domain OperatorNav rail with orientation-aware WAI-ARIA keyboard
 *   navigation, `role="presentation"` wrappers, and modifier-key passthrough
 * - Migration Hub stepper stripped numbering, `data-done` markers, and
 *   localized screen-reader completion labels
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import BoardPage from '../../src/app/BoardPage.svelte';
import { Router } from '../../src/app/router.svelte.ts';
import WikiPage from '../../src/app/WikiPage.svelte';
import JournalLoadingSkeleton from '$lib/features/journal/JournalLoadingSkeleton.svelte';
import MigrationHubScreen from '$lib/features/migration-hub/MigrationHubScreen.svelte';
import OperatorLoadingSkeleton from '$lib/features/operator-admin/OperatorLoadingSkeleton.svelte';
import OperatorNav from '$lib/features/operator-admin/OperatorNav.svelte';
import type { OperatorTabId } from '$lib/features/operator-admin/operator-nav.ts';
import BoardLoadingSkeleton from '$lib/features/views/BoardLoadingSkeleton.svelte';
import WikiLoadingSkeleton from '$lib/features/wiki/WikiLoadingSkeleton.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import { paneWidths } from '$lib/layout/pane-widths.svelte.ts';
import type { ContainerPlace } from '$lib/logic/urls.ts';
import { BackendError } from '$lib/state/backend.ts';

import { setup } from '../state/support.ts';

afterEach(() => {
  cleanup();
  paneWidths.resetAll();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function mockMinWidth64Rem(matches: boolean): void {
  vi.spyOn(window, 'matchMedia').mockImplementation((query: string): MediaQueryList => {
    const list = new EventTarget() as MediaQueryList;
    Object.assign(list, {
      matches: query.includes('64rem') ? matches : false,
      media: query,
      onchange: null,
      addListener: () => undefined,
      removeListener: () => undefined,
    });
    return list;
  });
}

describe('Wave 31B-3 loading skeletons and route-level retry recovery', () => {
  it('renders accessible loading skeletons, preserves main landmark on fullPage operator skeleton, and honors Journal wideContent', () => {
    render(BoardLoadingSkeleton);
    expect(screen.getByTestId('board-loading-skeleton')).toHaveAttribute('role', 'status');
    expect(screen.getByTestId('board-loading-skeleton')).toHaveTextContent(m.app_loading());
    cleanup();

    render(WikiLoadingSkeleton);
    expect(screen.getByTestId('wiki-loading-skeleton')).toHaveAttribute('role', 'status');
    expect(screen.getByTestId('wiki-loading-skeleton')).toHaveTextContent(m.app_loading());
    cleanup();

    paneWidths.setWideContent(true);
    render(JournalLoadingSkeleton);
    const journalSkeleton = screen.getByTestId('journal-loading-skeleton');
    expect(journalSkeleton).toHaveAttribute('role', 'status');
    expect(journalSkeleton).toHaveAttribute('data-wide', 'true');
    expect(journalSkeleton).toHaveTextContent(m.app_loading());
    cleanup();

    render(OperatorLoadingSkeleton, { fullPage: true });
    const operatorMain = screen.getByTestId('operator-loading');
    expect(operatorMain.tagName).toBe('MAIN');
    expect(operatorMain).not.toHaveAttribute('role', 'status');
    expect(screen.getByRole('main')).toBe(operatorMain);
    expect(screen.getByRole('status')).toHaveTextContent(m.operator_loading());
  });

  it('recovers a failed BoardPage load to ready when clicking Retry', async () => {
    const { workspace, backend, world } = setup();
    await workspace.load();
    await workspace.enter(world.workspace.id);
    const boardId = workspace.containers.find((container) => container.kind === 'board')?.id;
    if (!boardId) throw new Error('expected seeded board');

    history.replaceState(null, '', `/w/${world.workspace.id}/boards/${boardId}`);
    const router = new Router('');

    backend.failNext('container', new BackendError(500));
    render(BoardPage, { workspace, router });

    const errorView = await screen.findByTestId('board-load-error');
    expect(errorView).toHaveTextContent(m.app_problem_load());
    expect(workspace.board?.status).toBe('failed');

    await fireEvent.click(screen.getByRole('button', { name: m.app_retry() }));

    await waitFor(() => {
      expect(workspace.board?.status).toBe('ready');
      expect(screen.getByTestId('board-page')).toBeInTheDocument();
    });
  });

  it('preserves the remembered page when retrying a failed bare WikiPage URL', async () => {
    const { workspace, backend, world } = setup();
    await workspace.load();
    await workspace.enter(world.workspace.id);
    const wiki = await backend.wiki.createWiki(world.workspace.id, {
      title: 'Handbook',
      visibility: 'open',
    });
    const first = await backend.wiki.createPage(wiki.id, { title: 'Overview' });
    const second = await backend.wiki.createPage(wiki.id, { title: 'Runbook' });
    expect(first.id).not.toBe(second.id);
    workspace.rememberWikiPage(wiki.id, second.id);

    history.replaceState(null, '', `/w/${world.workspace.id}/wikis/${wiki.id}`);
    const router = new Router('');

    backend.failNext('container', new BackendError(500));
    render(WikiPage, { workspace, router });

    const errorView = await screen.findByTestId('wiki-load-error');
    expect(errorView).toHaveTextContent(m.app_problem_load());

    await fireEvent.click(screen.getByRole('button', { name: m.app_retry() }));

    await waitFor(() => {
      expect(router.route).toEqual({
        kind: 'wiki',
        workspaceId: world.workspace.id,
        wikiId: wiki.id,
        pageId: second.id,
      });
    });
  });
});

describe('OperatorNav orientation-aware keyboard navigation & WAI-ARIA ownership', () => {
  it('uses vertical arrows at >= 64rem, ignores horizontal arrows and modifier chords, and marks groups role=presentation', async () => {
    mockMinWidth64Rem(true);
    const selected: OperatorTabId[] = [];
    const { rerender } = render(OperatorNav, {
      activeTab: 'overview',
      onSelect: (tab: OperatorTabId) => {
        selected.push(tab);
      },
    });

    const nav = screen.getByTestId('operator-nav');
    expect(nav).toHaveAttribute('role', 'tablist');
    expect(nav).toHaveAttribute('aria-orientation', 'vertical');
    const groups = nav.querySelectorAll('.operator-nav-group');
    expect(groups).toHaveLength(3);
    for (const group of groups) {
      expect(group).toHaveAttribute('role', 'presentation');
    }
    expect(nav.querySelectorAll('[role="tab"]')).toHaveLength(8);
    expect(screen.getByTestId('operator-tab-overview')).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByTestId('operator-tab-overview')).toHaveAttribute('tabindex', '0');
    expect(screen.getByTestId('operator-tab-subjects')).toHaveAttribute('tabindex', '-1');

    // Horizontal arrows and modified chords are ignored when vertical.
    await fireEvent.keyDown(nav, { key: 'ArrowRight' });
    await fireEvent.keyDown(nav, { key: 'ArrowLeft' });
    await fireEvent.keyDown(nav, { key: 'ArrowDown', altKey: true });
    await fireEvent.keyDown(nav, { key: 'ArrowDown', ctrlKey: true });
    await fireEvent.keyDown(nav, { key: 'Home', metaKey: true });
    expect(selected).toEqual([]);

    await fireEvent.keyDown(nav, { key: 'ArrowDown' });
    expect(selected.at(-1)).toBe('subjects');

    await rerender({
      activeTab: 'subjects',
      onSelect: (tab: OperatorTabId) => {
        selected.push(tab);
      },
    });
    await fireEvent.keyDown(nav, { key: 'ArrowUp' });
    expect(selected.at(-1)).toBe('overview');

    await rerender({
      activeTab: 'overview',
      onSelect: (tab: OperatorTabId) => {
        selected.push(tab);
      },
    });
    await fireEvent.keyDown(nav, { key: 'End' });
    expect(selected.at(-1)).toBe('growth');

    await rerender({
      activeTab: 'growth',
      onSelect: (tab: OperatorTabId) => {
        selected.push(tab);
      },
    });
    await fireEvent.keyDown(nav, { key: 'Home' });
    expect(selected.at(-1)).toBe('overview');
  });

  it('uses horizontal arrows below 64rem and preserves browser modifier shortcuts', async () => {
    mockMinWidth64Rem(false);
    const selected: OperatorTabId[] = [];
    const { rerender } = render(OperatorNav, {
      activeTab: 'overview',
      onSelect: (tab: OperatorTabId) => {
        selected.push(tab);
      },
    });

    const nav = screen.getByTestId('operator-nav');
    expect(nav).toHaveAttribute('aria-orientation', 'horizontal');

    // Vertical arrows and Alt/Ctrl/Meta shortcuts must not be swallowed.
    await fireEvent.keyDown(nav, { key: 'ArrowDown' });
    await fireEvent.keyDown(nav, { key: 'ArrowUp' });
    const altLeft = new KeyboardEvent('keydown', {
      key: 'ArrowLeft',
      altKey: true,
      bubbles: true,
      cancelable: true,
    });
    nav.dispatchEvent(altLeft);
    expect(altLeft.defaultPrevented).toBe(false);
    expect(selected).toEqual([]);

    await fireEvent.keyDown(nav, { key: 'ArrowRight' });
    expect(selected.at(-1)).toBe('subjects');

    await rerender({
      activeTab: 'subjects',
      onSelect: (tab: OperatorTabId) => {
        selected.push(tab);
      },
    });
    await fireEvent.keyDown(nav, { key: 'ArrowLeft' });
    expect(selected.at(-1)).toBe('overview');
  });
});

describe('MigrationHubScreen stepper numbering and completion semantics', () => {
  it('strips duplicate numeric prefixes beside step badges and marks completed steps with data-done and accessible completion text', async () => {
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe = vi.fn();
        unobserve = vi.fn();
        disconnect = vi.fn();
      },
    );
    const { workspace } = setup();
    await workspace.load();
    const sharedWs = workspace.workspaces.find((ws) => ws.kind !== 'personal');
    if (!sharedWs) throw new Error('expected shared workspace');
    await workspace.enter(sharedWs.id);

    render(MigrationHubScreen, {
      props: {
        workspace,
        workspaceId: sharedWs.id,
        containerHref: (place: ContainerPlace) =>
          `/w/${place.workspaceId}/${place.kind}s/${place.id}`,
        onOpenContainer: vi.fn(),
      },
    });

    const step1 = screen.getByTestId('migration-step-1');
    const step2 = screen.getByTestId('migration-step-2');
    expect(step1).toHaveAttribute('aria-current', 'step');
    expect(step1).not.toHaveAttribute('data-done');
    expect(step1.textContent).not.toContain('1.');
    expect(step2.textContent).not.toContain('2.');

    const trello = new File(
      [JSON.stringify({ name: 'Migrated', cards: [{ id: 'c1', name: 'One', closed: false }] })],
      'trello.json',
      { type: 'application/json' },
    );
    await fireEvent.change(screen.getByTestId('migration-file-input'), {
      target: { files: [trello] },
    });

    await waitFor(() => {
      expect(screen.getByTestId('migration-preview-step')).toBeInTheDocument();
    });

    expect(step1).toHaveAttribute('data-done', 'true');
    expect(step1).not.toHaveAttribute('aria-current');
    expect(step1).toHaveTextContent(m.migrate_step_done());
    expect(step2).toHaveAttribute('aria-current', 'step');
    expect(step2).not.toHaveAttribute('data-done');
  });
});
