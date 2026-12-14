/**
 * Behavioral regression tests for FT-1 shell polish:
 * - Balanced 2-item Today+Graph mobile drawer row with full-width Routines row, active markers, and distinct hover/active styling
 * - Balanced PersonProfile truncation for short names, long names, and ultra-long handles
 * - SettingsDialog WCAG 2.5.3 Label in Name on the shortcuts button & bottom breathing room
 * - Transfers 6000ms auto-dismiss & hover hold, settled-only z-index lowering with F8 override,
 *   and dynamic mobile graph-summary clearance
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { flushSync, tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import PersonProfile from '$lib/components/person/PersonProfile.svelte';
import SettingsDialog from '$lib/features/shell/SettingsDialog.svelte';
import SidebarPages from '$lib/features/shell/SidebarPages.svelte';
import SidebarStrip from '$lib/features/shell/SidebarStrip.svelte';
import Transfers from '$lib/features/shell/Transfers.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import { Transfers as TransferList } from '$lib/state/transfers.svelte.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { loadTemplates, setup } from '../../state/support.ts';

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

function makeTransfersWorkspace() {
  const shell = {
    report: () => undefined,
    ends: () => false,
    info: { id: 'ws-1' } as { id: string } | undefined,
  };
  const transfers = new TransferList(shell);
  const workspace = { transfers, info: { id: 'ws-1' } } as unknown as Workspace;
  return { transfers, workspace };
}

describe('sidebar navigation layout, interactions, and hover/active distinction', () => {
  it('pairs Today and Knowledge Graph in a balanced 2-item drawer row while keeping Routines full-width outside the grid', async () => {
    const { workspace } = setup(await loadTemplates());
    await workspace.load();
    const openToday = vi.fn();
    const openGraph = vi.fn();
    const openRoutines = vi.fn();

    const drawerView = render(SidebarPages, {
      props: {
        workspace,
        ownSpace: false,
        beside: false,
        todayHub: { active: true, onOpen: openToday },
        graph: { active: false, onOpen: openGraph },
        routines: { active: false, onOpen: openRoutines },
      },
    });

    const todayBtn = screen.getByTestId('open-today-hub');
    const graphBtn = screen.getByTestId('open-graph');
    const routinesBtn = screen.getByTestId('open-routines');

    expect(todayBtn.closest('[data-beside]')).toBeNull();
    const pairRow = todayBtn.closest('.grid-cols-2');
    expect(pairRow).not.toBeNull();
    expect(pairRow).toBe(graphBtn.closest('.grid-cols-2'));
    expect(pairRow?.children).toHaveLength(2);
    expect(routinesBtn.closest('.grid-cols-2')).toBeNull();

    expect(todayBtn).toHaveAttribute('aria-current', 'page');
    expect(graphBtn).not.toHaveAttribute('aria-current');
    expect(routinesBtn).not.toHaveAttribute('aria-current');

    await fireEvent.click(graphBtn);
    await fireEvent.click(routinesBtn);
    expect(openGraph).toHaveBeenCalledOnce();
    expect(openRoutines).toHaveBeenCalledOnce();
    drawerView.unmount();

    // Beside the board (desktop sidebar), all three stack in uniform 1-column rows.
    render(SidebarPages, {
      props: {
        workspace,
        ownSpace: false,
        beside: true,
        todayHub: { active: false, onOpen: openToday },
        graph: { active: true, onOpen: openGraph },
        routines: { active: false, onOpen: openRoutines },
      },
    });
    for (const id of ['open-today-hub', 'open-graph', 'open-routines']) {
      expect(screen.getByTestId(id).closest('.grid-cols-2')).toBeNull();
    }
  });

  it('marks the active container in SidebarStrip and uses a lighter hover tint than active', async () => {
    const { workspace } = setup(await loadTemplates());
    await workspace.load();
    const containers = workspace.sidebar.flatMap((entry) => entry.containers);
    const [first, second] = containers;
    if (!first || !second) throw new Error('expected at least two containers in template');
    const onOpenContainer = vi.fn();

    render(SidebarStrip, {
      props: {
        workspace,
        containerId: first.id,
        containerHref: (container: { id: string }) => `/containers/${container.id}`,
        hidden: false,
        inert: false,
        onOpenContainer,
        onExpand: vi.fn(),
        onAddBoard: vi.fn(),
        onOpenSettings: vi.fn(),
      },
    });

    const strip = screen.getByTestId('sidebar-strip');
    const links = within(strip).getAllByRole('link');
    const firstLink = links.find((link) => link.getAttribute('href') === `/containers/${first.id}`);
    const secondLink = links.find(
      (link) => link.getAttribute('href') === `/containers/${second.id}`,
    );
    expect(firstLink).toHaveAttribute('aria-current', 'page');
    expect(secondLink).not.toHaveAttribute('aria-current');
    expect(firstLink?.className).toContain('hover:bg-sidebar-accent/55');
    expect(firstLink?.className).toContain('aria-[current=page]:bg-sidebar-accent');

    if (secondLink) await fireEvent.click(secondLink);
    expect(onOpenContainer).toHaveBeenCalledWith(expect.objectContaining({ id: second.id }));
  });
});

describe('PersonProfile balanced truncation and profile dialog', () => {
  it('shrink-wraps beside sibling badges, shows full ordinary handles for short names, and opens profile card', async () => {
    render(PersonProfile, {
      props: {
        userId: 'u-seoyeon',
        username: 'seoyeon_research',
        displayName: '서연',
        locale: 'ko',
      },
    });

    const trigger = screen.getByTestId('person-profile');
    expect(trigger.className).toContain('grid');
    expect(trigger.className).toContain('grid-flow-col');
    expect(trigger.className).toContain('auto-cols-[minmax(0,auto)]');
    expect(trigger.className).toContain('max-w-full');
    expect(trigger.className).toContain('min-w-0');
    expect(trigger.className).not.toMatch(/(?:^|\s)w-full(?:\s|$)/);
    expect(trigger.className).not.toMatch(/(?:^|\s)flex-1(?:\s|$)/);

    const [nameSpan, handleSpan] = trigger.querySelectorAll('span');
    expect(nameSpan?.textContent).toBe('서연');
    expect(nameSpan?.className).toContain('min-w-0');
    expect(nameSpan?.className).toContain('truncate');
    expect(nameSpan?.className).not.toContain('shrink-0');

    expect(handleSpan?.textContent.trim()).toBe('@seoyeon_research');
    expect(handleSpan?.className).toContain('min-w-0');
    expect(handleSpan?.className).toContain('truncate');
    expect(handleSpan?.className).not.toContain('shrink-0');
    expect(handleSpan?.className).not.toContain('max-w-[');

    await fireEvent.click(trigger);
    const card = await screen.findByTestId('profile-card');
    expect(within(card).getByText('서연')).toBeInTheDocument();
    expect(card.textContent).toContain('@seoyeon_research');
  });

  it('lets long names and ultra-long handles truncate cleanly inside equal minmax(0,auto) tracks', () => {
    const view = render(PersonProfile, {
      props: {
        userId: 'u-long',
        username: 'seoyeon',
        displayName: '김서연 — 매우 긴 표시 이름과 직책 설명이 함께 들어간 경우',
        locale: 'ko',
      },
    });

    const trigger = screen.getByTestId('person-profile');
    const [longName, normalHandle] = trigger.querySelectorAll('span');
    expect(longName?.className).not.toContain('shrink-0');
    expect(longName?.className).toContain('min-w-0');
    expect(longName?.className).toContain('truncate');
    expect(normalHandle?.textContent.trim()).toBe('@seoyeon');
    expect(normalHandle?.className).toContain('min-w-0');
    expect(normalHandle?.className).toContain('truncate');
    view.unmount();

    render(PersonProfile, {
      props: {
        userId: 'u-long-handle',
        username: 'mingyu_super_long_enterprise_handle_that_must_truncate',
        displayName: '민규',
        locale: 'ko',
      },
    });
    const [shortName, ultraLongHandle] = screen
      .getByTestId('person-profile')
      .querySelectorAll('span');
    expect(shortName?.textContent).toBe('민규');
    expect(shortName?.className).toContain('min-w-0');
    expect(shortName?.className).toContain('truncate');
    expect(ultraLongHandle?.className).toContain('min-w-0');
    expect(ultraLongHandle?.className).toContain('truncate');
  });
});

describe('SettingsDialog WCAG 2.5.3 shortcuts button and bottom breathing room', () => {
  it('starts the shortcuts button accessible name with its visible Open label and includes shortcuts context', async () => {
    const { workspace } = setup(await loadTemplates());
    await workspace.load();
    const onOpenShortcuts = vi.fn();
    render(SettingsDialog, {
      props: { open: true, workspace, onOpenShortcuts },
    });

    const btn = await screen.findByTestId('settings-open-shortcuts');
    const visible = m['TableRow.open']();
    const heading = m.shell_shortcuts();

    expect(btn.textContent.trim()).toBe(visible);
    expect(btn).toHaveAccessibleName(`${visible} ${heading}`);
    const accessibleName = btn.getAttribute('aria-label') ?? '';
    expect(accessibleName.startsWith(visible)).toBe(true);
    expect(accessibleName).toContain(heading);

    const scroller = btn.closest('.overflow-y-auto');
    expect(scroller?.className).toContain('pb-6');

    await fireEvent.click(btn);
    expect(onOpenShortcuts).toHaveBeenCalledOnce();
  });
});

describe('Transfers settled layering, 6000ms auto-dismiss, and mobile graph-summary clearance', () => {
  it('keeps completed uploads visible for 5000ms after hover leave and auto-dismisses at 6000ms', async () => {
    vi.useFakeTimers();
    const { transfers, workspace } = makeTransfersWorkspace();
    render(Transfers, { props: { workspace } });

    let finishUpload: (value: string) => void = () => undefined;
    const { done } = transfers.upload({
      file: new File(['hello'], 'kept.txt'),
      send: () =>
        new Promise<string>((resolve) => {
          finishUpload = resolve;
        }),
    });
    flushSync();

    // Active upload is not settled.
    const stack = screen.getByTestId('transfers');
    expect(stack).not.toHaveAttribute('data-settled');

    finishUpload('file-1');
    await done;
    flushSync();
    expect(stack).toHaveAttribute('data-settled');

    // Hovering with a mouse holds the settled stack past 7000ms.
    await fireEvent(
      stack,
      new PointerEvent('pointerenter', { pointerType: 'mouse', bubbles: false }),
    );
    await vi.advanceTimersByTimeAsync(7_000);
    expect(screen.getByTestId('transfers')).toBeInTheDocument();

    // Leaving the stack gives it the full 6000ms window (still visible at 5000ms).
    await fireEvent(
      stack,
      new PointerEvent('pointerleave', { pointerType: 'mouse', bubbles: false }),
    );
    await vi.advanceTimersByTimeAsync(5_000);
    expect(screen.getByTestId('transfers')).toBeInTheDocument();

    await vi.advanceTimersByTimeAsync(1_000);
    flushSync();
    expect(screen.queryByTestId('transfers')).toBeNull();
  });

  it('marks data-settled only when every shown transfer finished cleanly and lets F8 reach above dialogs', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => undefined);
    const { transfers, workspace } = makeTransfersWorkspace();
    render(Transfers, { props: { workspace } });

    const { done: failedDone } = transfers.upload({
      file: new File(['x'], 'bad.txt'),
      send: () => Promise.reject(new Error('network down')),
    });
    await failedDone;
    flushSync();

    const stack = screen.getByTestId('transfers');
    expect(stack).not.toHaveAttribute('data-settled');

    const { done: okDone } = transfers.upload({
      file: new File(['ok'], 'good.txt'),
      send: () => Promise.resolve('ok-1'),
    });
    await okDone;
    flushSync();
    // Mixed failed + finished is still not settled.
    expect(stack).not.toHaveAttribute('data-settled');

    const failedId = transfers.list.find((one) => one.name === 'bad.txt')?.id;
    if (failedId !== undefined) transfers.dismiss(failedId);
    flushSync();
    // Only the cleanly finished upload remains -> settled.
    expect(stack).toHaveAttribute('data-settled');

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'F8', bubbles: true }));
    expect(stack).toHaveAttribute('data-reached');
    expect(stack).toHaveAttribute('data-settled');

    // Settled z-index drop matches only real modals (aria-modal / alertdialog), not non-modal role=dialog popovers.
    const transfersSource = readFileSync(
      path.resolve(import.meta.dirname, '../../../src/lib/features/shell/Transfers.svelte'),
      'utf8',
    );
    const styleBlock = transfersSource.slice(transfersSource.indexOf('<style>'));
    expect(styleBlock).toContain(
      "[aria-modal='true']:not([data-card-dialog], [data-state='closed'])",
    );
    expect(styleBlock).toContain("[role='alertdialog']:not([data-state='closed'])");
    expect(styleBlock).not.toContain("[role='dialog']");
  });

  it('measures a tall mobile graph-summary dynamically and clears lift when graph-summary unmounts', async () => {
    const callbacks: ResizeObserverCallback[] = [];
    const observed = new Set<Element>();
    class MockResizeObserver {
      constructor(cb: ResizeObserverCallback) {
        callbacks.push(cb);
      }
      observe(target: Element): void {
        observed.add(target);
      }
      unobserve(target: Element): void {
        observed.delete(target);
      }
      disconnect(): void {
        observed.clear();
      }
    }
    vi.stubGlobal('ResizeObserver', MockResizeObserver);

    let summaryHeight = 320;
    const summary = document.createElement('aside');
    summary.dataset.testid = 'graph-summary';
    summary.getBoundingClientRect = () => ({
      top: 844 - summaryHeight - 8,
      bottom: 836,
      left: 8,
      right: 382,
      width: 374,
      height: summaryHeight,
      x: 8,
      y: 844 - summaryHeight - 8,
      toJSON: () => ({}),
    });
    vi.spyOn(window, 'innerHeight', 'get').mockReturnValue(844);
    document.body.append(summary);

    const { transfers, workspace } = makeTransfersWorkspace();
    render(Transfers, { props: { workspace } });

    transfers.upload({
      file: new File(['data'], 'map.png'),
      send: () => new Promise<string>(() => undefined),
    });
    flushSync();
    await tick();

    const stack = screen.getByTestId('transfers');
    expect(stack.style.getPropertyValue('--graph-summary-lift')).toBe('328px');

    // Summary grows taller on mobile (e.g. expanding node lists) -> lift tracks it dynamically.
    summaryHeight = 410;
    for (const cb of callbacks) cb([], {} as ResizeObserver);
    flushSync();
    expect(stack.style.getPropertyValue('--graph-summary-lift')).toBe('418px');

    // Summary closes -> MutationObserver clears the lift custom property.
    summary.remove();
    await waitFor(() => {
      expect(stack.style.getPropertyValue('--graph-summary-lift')).toBe('');
    });
  });
});
