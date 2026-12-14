/**
 * Regression tests for FT-1 shell polish:
 * - Sidebar hover vs active fill distinction & uniform 1-column mobile drawer nav
 * - PersonProfile @handle preservation without 50% intrinsic clipping
 * - SettingsDialog shortcuts button copy (accessible name vs visible Open label) & bottom padding
 * - Transfers passive z-45 layering below modals and F8 data-reached lift above modals
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import PersonProfile from '$lib/components/person/PersonProfile.svelte';
import SettingsDialog from '$lib/features/shell/SettingsDialog.svelte';
import SidebarPages from '$lib/features/shell/SidebarPages.svelte';
import Transfers from '$lib/features/shell/Transfers.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import { TRANSFER_STAYS, Transfers as TransferList } from '$lib/state/transfers.svelte.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { loadTemplates, setup } from '../../state/support.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

describe('sidebar navigation hover distinction and 1-column mobile drawer', () => {
  it('renders Today, Knowledge Graph, and Routines in uniform 1-column rows even in mobile drawers and uses a lighter hover fill than active', async () => {
    const { workspace } = setup(await loadTemplates());
    await workspace.load();
    render(SidebarPages, {
      props: {
        workspace,
        ownSpace: false,
        beside: false,
        todayHub: { active: true, onOpen: vi.fn() },
        graph: { active: false, onOpen: vi.fn() },
        routines: { active: false, onOpen: vi.fn() },
      },
    });

    const todayBtn = screen.getByTestId('open-today-hub');
    const graphBtn = screen.getByTestId('open-graph');
    const routinesBtn = screen.getByTestId('open-routines');

    for (const btn of [todayBtn, graphBtn, routinesBtn]) {
      expect(btn.closest('.grid-cols-2')).toBeNull();
      expect(btn.className).toContain('hover:bg-sidebar-accent/55');
      expect(btn.className).toContain('aria-[current=page]:bg-sidebar-accent');
    }
    expect(todayBtn).toHaveAttribute('aria-current', 'page');
    expect(routinesBtn).not.toHaveAttribute('aria-current');
  });
});

describe('PersonProfile handle layout', () => {
  it('removes max-w-[50%] shrink-0 from @handle so both display name and handle render without premature clipping', () => {
    render(PersonProfile, {
      props: {
        userId: 'u-seoyeon',
        username: 'seoyeon',
        displayName: '김서연',
        locale: 'ko',
      },
    });

    const trigger = screen.getByTestId('person-profile');
    const spans = trigger.querySelectorAll('span');
    expect(spans).toHaveLength(2);
    const [nameSpan, handleSpan] = spans;
    expect(nameSpan?.textContent).toBe('김서연');
    expect(nameSpan?.className).toContain('shrink-0');
    expect(nameSpan?.className).toContain('truncate');
    expect(handleSpan?.textContent.trim()).toBe('@seoyeon');
    expect(handleSpan?.className).not.toContain('max-w-[50%]');
    expect(handleSpan?.className).not.toContain('shrink-0');
    expect(handleSpan?.className).toContain('min-w-0');
    expect(handleSpan?.className).toContain('shrink');
    expect(handleSpan?.className).toContain('truncate');
  });
});

describe('SettingsDialog shortcuts button and bottom breathing room', () => {
  it('shows Open visibly while preserving the Keyboard shortcuts accessible name and pb-6 body spacing', async () => {
    const { workspace } = setup(await loadTemplates());
    await workspace.load();
    const onOpenShortcuts = vi.fn();
    render(SettingsDialog, {
      props: { open: true, workspace, onOpenShortcuts },
    });

    const btn = await screen.findByTestId('settings-open-shortcuts');
    expect(btn).toHaveAccessibleName(m.shell_shortcuts());
    expect(btn.textContent.trim()).toBe(m['TableRow.open']());
    expect(btn.textContent.trim()).not.toBe(m.shell_shortcuts());

    const scroller = btn.closest('.overflow-y-auto');
    expect(scroller?.className).toContain('pb-6');

    await fireEvent.click(btn);
    expect(onOpenShortcuts).toHaveBeenCalledOnce();
  });
});

describe('Transfers z-index layering and auto-dismiss duration', () => {
  it('auto-dismisses completed uploads in 4000ms and layers passively below dialogs until F8 reaches it', () => {
    expect(TRANSFER_STAYS).toBe(4000);
    const shell = {
      report: () => undefined,
      ends: () => false,
      info: { id: 'ws-1' } as { id: string } | undefined,
    };
    const transfers = new TransferList(shell);
    const workspace = { transfers, info: { id: 'ws-1' } } as unknown as Workspace;
    render(Transfers, { props: { workspace } });

    transfers.upload({
      file: new File(['hello'], 'note.txt'),
      send: () => new Promise<string>(() => undefined),
    });
    flushSync();

    const stack = screen.getByTestId('transfers');
    expect(stack.className).toContain('z-45');
    expect(stack.className).toContain('data-reached:z-[60]');
    expect(stack.className).not.toMatch(/(?:^|\s)z-\[60\](?:\s|$)/);

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'F8', bubbles: true }));
    expect(stack).toHaveAttribute('data-reached');
  });
});
