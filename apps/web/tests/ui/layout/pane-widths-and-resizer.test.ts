/**
 * Unit and JSDOM component tests for:
 * - `BrandMark.svelte`, `Sidebar.svelte` header/footer layout, `SidebarStrip.svelte`, and `ActionMenu` `side`
 * - `pane-widths.svelte.ts` persistence, defaults, and clamping
 * - `PaneResizer.svelte` ARIA attributes, pointer capture dragging, double-click reset, keyboard keys, and compact hiding
 * - `WideContentToggle.svelte`
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { routePath } from '../../../src/app/router.svelte.ts';
import BrandMark from '$lib/components/brand/BrandMark.svelte';
import Sidebar from '$lib/features/shell/Sidebar.svelte';
import SidebarStrip from '$lib/features/shell/SidebarStrip.svelte';
import {
  CARD_DIALOG_WIDTH,
  CARD_PANEL_WIDTH,
  GANTT_TITLE_WIDTH,
  maxCardDialogWidth,
  maxCardPanelWidth,
  PANE_WIDTHS_STORAGE_KEY,
  paneWidths,
  PaneWidthsState,
  readStoredPaneWidths,
  SIDEBAR_WIDTH,
  TREE_WIDTH,
} from '$lib/layout/pane-widths.svelte.ts';
import PaneResizer from '$lib/layout/PaneResizer.svelte';
import WideContentToggle from '$lib/components/wide-content-toggle/WideContentToggle.svelte';
import { page } from '$lib/layout/room.svelte.ts';
import type { ContainerPlace } from '$lib/logic/urls.ts';

import { loadTemplates, setup } from '../../state/support.ts';

const root = document.documentElement;
const BOUNDARIES: Record<string, string> = {
  '--container-medium': '37.5rem',
  '--container-expanded': '52.5rem',
  '--container-columns': '34rem',
  '--container-header': '62rem',
  '--stage-min-height': '31.25rem',
};

beforeEach(() => {
  root.style.fontSize = '16px';
  for (const [name, value] of Object.entries(BOUNDARIES)) root.style.setProperty(name, value);
  page.width = 1280;
  page.height = 800;
  paneWidths.resetAll();
});

afterEach(() => {
  cleanup();
  paneWidths.resetAll();
  localStorage.clear();
  root.removeAttribute('style');
  page.width = 0;
  page.height = 0;
});

describe('BrandMark and sidebar header/footer layout', () => {
  it('renders the favicon monogram with semantic primary tokens', () => {
    render(BrandMark, { props: { 'data-testid': 'brand-svg', class: 'size-7' } });
    const svg = screen.getByTestId('brand-svg');
    expect(svg.tagName.toLowerCase()).toBe('svg');
    expect(svg).toHaveAttribute('aria-hidden', 'true');
    const rect = svg.querySelector('rect');
    const path = svg.querySelector('path');
    expect(rect).toHaveAttribute('rx', '7');
    expect(rect).toHaveClass('fill-primary');
    expect(path).toHaveAttribute('d', 'M12 25V12.5A4.5 4.5 0 0 1 16.5 8H21M8.5 15.5H19');
    expect(path).toHaveClass('stroke-primary-foreground');
  });

  it('keeps non-link FVOCI brand in Sidebar header with 2+ workspaces and docks WorkspaceSwitcher above settings', async () => {
    const { workspace } = setup(await loadTemplates());
    await workspace.load();
    expect(workspace.workspaces.length).toBeGreaterThanOrEqual(2);
    const first = workspace.sidebar.flatMap((entry) => entry.containers)[0];

    render(Sidebar, {
      props: {
        workspace,
        containerId: first?.id,
        containerHref: (container: ContainerPlace) =>
          routePath({ workspaceId: container.workspaceId, boardId: container.id }, ''),
        beside: true,
        onOpenContainer: vi.fn(),
        onOpenSettings: vi.fn(),
        onAddBoard: vi.fn(),
        onClose: vi.fn(),
        onSwitchWorkspace: vi.fn(),
      },
    });

    const brand = screen.getByTestId('sidebar-brand');
    expect(brand.tagName.toLowerCase()).toBe('div');
    expect(brand).toHaveAttribute('translate', 'no');
    expect(brand).toHaveTextContent('FVOCI');
    expect(brand.querySelector('svg')).not.toBeNull();

    // All links in the sidebar remain strictly the 8 container links.
    expect(screen.getAllByRole('link')).toHaveLength(8);

    const switcher = screen.getByTestId('workspace-switcher');
    const settings = screen.getByTestId('open-settings');
    expect(
      switcher.compareDocumentPosition(settings) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(brand.compareDocumentPosition(switcher) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('renders decorative BrandMark at the top of SidebarStrip without adding links or buttons', async () => {
    const { workspace } = setup(await loadTemplates());
    await workspace.load();
    render(SidebarStrip, {
      props: {
        workspace,
        containerId: undefined,
        containerHref: (container: ContainerPlace) => `/w/${container.workspaceId}/${container.id}`,
        hidden: false,
        inert: false,
        onOpenContainer: vi.fn(),
        onExpand: vi.fn(),
        onAddBoard: vi.fn(),
        onOpenSettings: vi.fn(),
      },
    });
    expect(screen.getByTestId('strip-brand')).toBeInTheDocument();
    expect(screen.getAllByRole('link')).toHaveLength(8);
  });
});

describe('paneWidths store persistence and clamping', () => {
  it('starts from defaults and clamps each dimension to its documented bounds', () => {
    expect(paneWidths.sidebar).toBe(SIDEBAR_WIDTH.default);
    expect(paneWidths.tree).toBe(TREE_WIDTH.default);
    expect(paneWidths.ganttTitle).toBe(GANTT_TITLE_WIDTH.default);
    expect(paneWidths.cardDialogWidth).toBe(CARD_DIALOG_WIDTH.default);
    expect(paneWidths.cardPanelWidth).toBe(CARD_PANEL_WIDTH.default);
    expect(paneWidths.cardPreferredFrame).toBe('dialog');
    expect(paneWidths.wideContent).toBe(false);

    paneWidths.setSidebarWidth(120);
    expect(paneWidths.sidebar).toBe(200);
    paneWidths.setSidebarWidth(999);
    expect(paneWidths.sidebar).toBe(420);

    paneWidths.setTreeWidth(50);
    expect(paneWidths.tree).toBe(220);
    paneWidths.setTreeWidth(900);
    expect(paneWidths.tree).toBe(480);

    paneWidths.setGanttTitleWidth(80);
    expect(paneWidths.ganttTitle).toBe(160);
    paneWidths.setGanttTitleWidth(800);
    expect(paneWidths.ganttTitle).toBe(440);

    // 90vw on a 1000px viewport is 900px (< 1280px); on a 1600px viewport it caps at 1280px.
    expect(maxCardDialogWidth(1000)).toBe(900);
    expect(maxCardDialogWidth(1600)).toBe(1280);
    paneWidths.setCardDialogWidth(1200, 1000);
    expect(paneWidths.cardDialogWidth).toBe(900);
    paneWidths.setCardDialogWidth(400, 1600);
    expect(paneWidths.cardDialogWidth).toBe(640);

    // 68vw on a 1000px viewport is 680px (< 960px); on a 1600px viewport it caps at 960px.
    expect(maxCardPanelWidth(1000)).toBe(680);
    expect(maxCardPanelWidth(1600)).toBe(960);
    paneWidths.setCardPanelWidth(900, 1000);
    expect(paneWidths.cardPanelWidth).toBe(680);
    paneWidths.setCardPanelWidth(200, 1600);
    expect(paneWidths.cardPanelWidth).toBe(400);
  });

  it('round-trips through localStorage and tolerates malformed JSON', () => {
    paneWidths.setSidebarWidth(310);
    paneWidths.setTreeWidth(350);
    paneWidths.setGanttTitleWidth(280);
    paneWidths.setCardDialogWidth(920, 1440);
    paneWidths.setCardPanelWidth(600, 1440);
    paneWidths.setCardPreferredFrame('panel');
    paneWidths.setWideContent(true);

    const rehydrated = new PaneWidthsState();
    expect(rehydrated.sidebar).toBe(310);
    expect(rehydrated.tree).toBe(350);
    expect(rehydrated.ganttTitle).toBe(280);
    expect(rehydrated.cardDialogWidth).toBe(920);
    expect(rehydrated.cardPanelWidth).toBe(600);
    expect(rehydrated.cardPreferredFrame).toBe('panel');
    expect(rehydrated.wideContent).toBe(true);

    localStorage.setItem(PANE_WIDTHS_STORAGE_KEY, '{not-valid-json');
    const fallback = new PaneWidthsState();
    expect(fallback.sidebar).toBe(256);
    expect(fallback.cardPreferredFrame).toBe('dialog');
    expect(fallback.wideContent).toBe(false);

    expect(
      readStoredPaneWidths({
        sidebarWidth: Number.NaN,
        treeWidth: Number.POSITIVE_INFINITY,
        cardPreferredFrame: 'unexpected',
        wideContent: 'yes',
      }),
    ).toEqual({
      sidebarWidth: 256,
      treeWidth: 288,
      ganttTitleWidth: 224,
      cardDialogWidth: 768,
      cardPanelWidth: 520,
      cardPreferredFrame: 'dialog',
      wideContent: false,
    });
  });
});

describe('PaneResizer interactions and accessibility', () => {
  it('supports pointer dragging, double-click reset, keyboard arrows/Home/End, and compact hiding', async () => {
    let width = 256;
    const onChange = vi.fn((next: number) => {
      width = next;
    });
    const onReset = vi.fn(() => {
      width = 256;
    });

    const view = render(PaneResizer, {
      props: {
        testId: 'test-resizer',
        label: 'Resize sidebar',
        value: width,
        min: 200,
        max: 420,
        onChange,
        onReset,
      },
    });

    const sep = screen.getByRole('separator', { name: 'Resize sidebar' });
    expect(sep).toHaveAttribute('aria-orientation', 'vertical');
    expect(sep).toHaveAttribute('aria-valuemin', '200');
    expect(sep).toHaveAttribute('aria-valuemax', '420');
    expect(sep).toHaveAttribute('aria-valuenow', '256');
    expect(sep).toHaveAttribute('tabindex', '0');

    // Pointer drag: +64px -> 320px, then past max -> clamped at 420px.
    await fireEvent.pointerDown(sep, { button: 0, pointerId: 1, clientX: 256 });
    expect(document.body.style.userSelect).toBe('none');
    await fireEvent.pointerMove(sep, { pointerId: 1, clientX: 320 });
    expect(onChange).toHaveBeenLastCalledWith(320);
    await fireEvent.pointerMove(sep, { pointerId: 1, clientX: 600 });
    expect(onChange).toHaveBeenLastCalledWith(420);
    await fireEvent.pointerUp(sep, { pointerId: 1, clientX: 600 });
    expect(document.body.style.userSelect).toBe('');

    // Re-render with updated value and test keyboard ±16px and Home/End.
    await view.rerender({
      testId: 'test-resizer',
      label: 'Resize sidebar',
      value: 300,
      min: 200,
      max: 420,
      onChange,
      onReset,
    });
    await fireEvent.keyDown(sep, { key: 'ArrowRight' });
    expect(onChange).toHaveBeenLastCalledWith(316);
    await fireEvent.keyDown(sep, { key: 'ArrowLeft' });
    expect(onChange).toHaveBeenLastCalledWith(284);
    await fireEvent.keyDown(sep, { key: 'Home' });
    expect(onChange).toHaveBeenLastCalledWith(200);
    await fireEvent.keyDown(sep, { key: 'End' });
    expect(onChange).toHaveBeenLastCalledWith(420);

    // Double-click resets to default.
    await fireEvent.dblClick(sep);
    expect(onReset).toHaveBeenCalledOnce();

    // Auto-hidden on compact mobile screens.
    page.width = 390;
    page.height = 844;
    await tick();
    expect(screen.queryByRole('separator')).toBeNull();
  });

  it('toggles wideContent via WideContentToggle on desktop and hides on compact mobile', async () => {
    render(WideContentToggle);
    const btn = screen.getByTestId('wide-content-toggle');
    expect(btn).toHaveAttribute('aria-pressed', 'false');

    await fireEvent.click(btn);
    expect(paneWidths.wideContent).toBe(true);
    expect(btn).toHaveAttribute('aria-pressed', 'true');

    page.width = 390;
    page.height = 844;
    await tick();
    expect(screen.queryByTestId('wide-content-toggle')).toBeNull();
  });
});
