/**
 * Mid-drag resize invariant for `Table.svelte`:
 * the cached scroller left edge clamps pointer row-drag overlays without forcing
 * `getBoundingClientRect()` on every pointer-move frame, and refreshes immediately
 * if the scroller or viewport resizes while a drag is in progress.
 */
import { cleanup, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';

import type { SeedTemplate } from '$lib/state/memory/seed.ts';

import { openFirstBoard, setup } from '../../state/support.ts';

import TableHarness from './TableHarness.svelte';

function seed(): SeedTemplate {
  return {
    key: 'table-drag-resize',
    onboarding: false,
    board: {
      id: 'b',
      title: 'Table',
      description: '',
      icon: '',
      showDescription: false,
      cardProperties: [{ id: 'note', name: 'Note', type: 'text', options: [] }],
    },
    views: [
      {
        id: 'v',
        title: 'All',
        fields: {
          viewType: 'table',
          shownProperties: ['note'],
          visibleGroups: [],
          hiddenGroups: [],
          collapsedGroups: [],
          sort: [],
          columnWidths: {},
          columnCalculations: {},
          filter: { operation: 'and', filters: [] },
        },
      },
    ],
    cards: [
      {
        id: 'c1',
        title: 'Alpha',
        fields: { icon: '', isTemplate: false, order: 'A', properties: { note: 'one' } },
        body: null,
      },
      {
        id: 'c2',
        title: 'Beta',
        fields: { icon: '', isTemplate: false, order: 'B', properties: { note: 'two' } },
        body: null,
      },
    ],
    files: [],
  };
}

function pointer(type: string, x: number, y: number): Event {
  const event = new MouseEvent(type, {
    bubbles: true,
    cancelable: true,
    clientX: x,
    clientY: y,
    button: 0,
    buttons: type === 'pointerup' ? 0 : 1,
  });
  Object.defineProperties(event, {
    pointerId: { value: 1 },
    pointerType: { value: 'mouse' },
    isPrimary: { value: true },
  });
  return event;
}

beforeAll(() => {
  vi.stubGlobal('CSS', { escape: (value: string) => value });
  Element.prototype.scrollIntoView = () => undefined;
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.stubGlobal('CSS', { escape: (value: string) => value });
});

describe('Table row drag overlay clamping across mid-drag resize', () => {
  it('refreshes dragScrollerLeft on scroller ResizeObserver and small window resize', async () => {
    const observers: { targets: Set<Element>; cb: ResizeObserverCallback }[] = [];
    vi.stubGlobal(
      'ResizeObserver',
      class {
        readonly #entry: { targets: Set<Element>; cb: ResizeObserverCallback };
        constructor(cb: ResizeObserverCallback) {
          this.#entry = { targets: new Set(), cb };
          observers.push(this.#entry);
        }
        observe(target: Element): void {
          this.#entry.targets.add(target);
        }
        unobserve(target: Element): void {
          this.#entry.targets.delete(target);
        }
        disconnect(): void {
          this.#entry.targets.clear();
        }
      },
    );

    const { board } = await openFirstBoard(setup([seed()]));
    const viewId = board.orderedViews[0]?.id ?? '';
    render(TableHarness, { props: { board, viewId, onOpenCard: vi.fn() } });
    await tick();

    const grid = screen.getByRole('grid');
    grid.setPointerCapture = vi.fn();
    grid.hasPointerCapture = vi.fn(() => false);
    grid.releasePointerCapture = vi.fn();
    let scrollerRect = new DOMRect(260, 0, 800, 600);
    const gridRectSpy = vi
      .spyOn(grid, 'getBoundingClientRect')
      .mockImplementation(() => scrollerRect);

    const rows = [...grid.querySelectorAll<HTMLElement>('[data-nav-row][data-drag-item]')];
    expect(rows).toHaveLength(2);
    rows.forEach((row, index) => {
      vi.spyOn(row, 'getBoundingClientRect').mockImplementation(
        () => new DOMRect(scrollerRect.left, 40 + index * 36, scrollerRect.width, 36),
      );
    });
    const list = grid.querySelector<HTMLElement>('[role="rowgroup"][data-drag-list]');
    if (!list) throw new Error('missing drag list');
    vi.spyOn(list, 'getBoundingClientRect').mockImplementation(
      () => new DOMRect(scrollerRect.left, 40, scrollerRect.width, 72),
    );

    const [firstRow] = rows;
    if (!firstRow) throw new Error('missing first row');
    const handle = firstRow.querySelector<HTMLElement>('[data-drag-handle]');
    if (!handle) throw new Error('missing row drag handle');

    // Start pointer drag past mouseDistance threshold (grab offset = (0, 10)).
    handle.dispatchEvent(pointer('pointerdown', 260, 50));
    window.dispatchEvent(pointer('pointermove', 260, 60));
    await tick();

    const overlay = document.querySelector<HTMLElement>('[data-drag-overlay]');
    if (!overlay) throw new Error('expected active row drag overlay');

    // Moving left of initial scroller left (260) clamps to 260.
    window.dispatchEvent(pointer('pointermove', 120, 62));
    await tick();
    expect(overlay.style.translate).toBe('260px 52px');

    // Mid-drag pane resize (sidebar collapse) shifts scroller left from 260 to 40.
    scrollerRect = new DOMRect(40, 0, 1020, 600);
    for (const observer of observers) {
      if (observer.targets.has(grid)) {
        observer.cb([], {} as ResizeObserver);
      }
    }
    await tick();
    // Overlay immediately reflects the updated left edge (120 > 40, no longer stuck at 260).
    expect(overlay.style.translate).toBe('120px 52px');

    // Moving further left clamps to the new edge (40), not stale 260.
    window.dispatchEvent(pointer('pointermove', 20, 64));
    await tick();
    expect(overlay.style.translate).toBe('40px 54px');

    // Small window resize (within Sortable's resizeTolerance so drag stays active) refreshes left again.
    const readsBeforeWindowResize = gridRectSpy.mock.calls.length;
    scrollerRect = new DOMRect(90, 0, 970, 600);
    window.dispatchEvent(new Event('resize'));
    await tick();
    expect(gridRectSpy.mock.calls.length).toBeGreaterThan(readsBeforeWindowResize);
    expect(overlay.style.translate).toBe('90px 54px');

    // Cleanly end drag.
    window.dispatchEvent(pointer('pointerup', 90, 64));
    await tick();
  });
});
