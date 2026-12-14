/**
 * Behavioral tests for Wave 31B-1 layout contracts:
 * - `page.wide` (`>= --container-wide`, 90rem / 1440px) across mobile, laptop, 1440p, and zoomed root font sizes
 * - `$derived` memoization on `PaneRoom` (`pane.columns`) and reactive font-size-only updates on `page.wide`
 * - Unified `overlayPresentation`, `dialogPresentation`, and `pageWidthTier` in `lib/layout/presentation.ts`
 * - `PaneResizer` separator semantics without redundant `aria-keyshortcuts`
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import PaneResizer from '$lib/layout/PaneResizer.svelte';
import {
  dialogPresentation,
  overlayPresentation,
  pageWidthTier,
} from '$lib/layout/presentation.ts';
import { page, pane, insets } from '$lib/layout/room.svelte.ts';

import { watched } from '../../state/watched.svelte.ts';

const root = document.documentElement;

beforeEach(() => {
  root.style.fontSize = '16px';
  root.style.setProperty('--container-medium', '37.5rem');
  root.style.setProperty('--container-expanded', '52.5rem');
  root.style.setProperty('--container-wide', '90rem');
  root.style.setProperty('--container-columns', '34rem');
  root.style.setProperty('--container-header', '62rem');
  root.style.setProperty('--container-view-row', '44rem');
  root.style.setProperty('--stage-min-height', '31.25rem');
  page.width = 0;
  page.height = 0;
  pane.width = 0;
  pane.height = 0;
});

afterEach(() => {
  vi.unstubAllGlobals();
  cleanup();
  root.removeAttribute('style');
  page.width = 0;
  page.height = 0;
  pane.width = 0;
  pane.height = 0;
});

describe('page.wide reactive contract (--container-wide: 90rem) and $derived memoization', () => {
  it('stays false before mount and across compact, medium, short landscape, and 1280px viewports', async () => {
    expect(page.measured).toBe(false);
    expect(page.wide).toBe(false);

    for (const [width, height, expectedStage] of [
      [390, 844, 'compact'],
      [768, 1024, 'medium'],
      [1500, 420, 'compact'],
      [1280, 800, 'expanded'],
      [1439, 900, 'expanded'],
    ] as const) {
      page.width = width;
      page.height = height;
      await tick();
      expect(page.stage, `${width}x${height}`).toBe(expectedStage);
      expect(page.wide, `${width}x${height}`).toBe(false);
    }
  });

  it('becomes true at 1440px, 1920x1080, and 2560x1440 and scales with root font size', async () => {
    page.width = 1440;
    page.height = 900;
    await tick();
    expect(page.stage).toBe('expanded');
    expect(page.wide).toBe(true);

    page.width = 2560;
    page.height = 1440;
    await tick();
    expect(page.wide).toBe(true);

    // At 20px root font size, 90rem = 1800px, so 1600px drops back below wide.
    root.style.fontSize = '20px';
    page.width = 1600;
    page.height = 1000;
    await tick();
    expect(page.wide).toBe(false);

    page.width = 1920;
    await tick();
    expect(page.wide).toBe(true);
  });

  it('updates page.wide reactively when only root font size changes at a fixed viewport width', async () => {
    const seen: boolean[] = [];
    const stop = watched(() => {
      seen.push(page.wide);
    });
    try {
      page.width = 1440;
      page.height = 900;
      await tick();
      expect(page.wide).toBe(true);
      expect(seen.at(-1)).toBe(true);

      // Viewport stays fixed at 1440x900; root font size increases from 16px to 20px (90rem = 1800px).
      root.style.fontSize = '20px';
      await waitFor(() => {
        expect(page.wide).toBe(false);
        expect(seen.at(-1)).toBe(false);
      });

      root.style.fontSize = '16px';
      await waitFor(() => {
        expect(page.wide).toBe(true);
        expect(seen.at(-1)).toBe(true);
      });
    } finally {
      stop();
    }
  });

  it('memoizes pane.columns so width ticks not crossing --container-columns do not re-run effects', async () => {
    const seen: boolean[] = [];
    pane.width = 700;
    const stop = watched(() => {
      seen.push(pane.columns);
    });
    try {
      await tick();
      expect(seen).toEqual([true]);

      // Resize within the multi-column band (>= 544px) must not re-trigger dependent effects.
      pane.width = 740;
      await tick();
      pane.width = 820;
      await tick();
      expect(seen).toEqual([true]);

      // Crossing below 34rem (544px) re-runs the effect exactly once.
      pane.width = 500;
      await tick();
      expect(seen).toEqual([true, false]);

      // Further resizing within the single-column band stays memoized.
      pane.width = 460;
      await tick();
      expect(seen).toEqual([true, false]);
    } finally {
      stop();
    }
  });

  it('keeps the 1rem insets probe content-box so safe-area padding cannot collapse rem tracking', async () => {
    let observedProbe: Element | undefined;
    let resizeCallback: ResizeObserverCallback | undefined;
    class StubResizeObserver {
      constructor(cb: ResizeObserverCallback) {
        resizeCallback = cb;
      }
      observe(target: Element): void {
        observedProbe = target;
      }
      disconnect(): void {
        observedProbe = undefined;
      }
    }
    vi.stubGlobal('ResizeObserver', StubResizeObserver);

    const stopWatch = insets.watch();
    const sheet = document.createElement('style');
    document.head.append(sheet);
    try {
      expect(observedProbe).toBeInstanceOf(HTMLElement);
      const probeEl = observedProbe as HTMLElement;
      expect(probeEl.style.boxSizing).toBe('content-box');
      expect(probeEl.style.width).toBe('1rem');

      // Remove inline fontSize so only the stylesheet rule controls root font-size (no html attribute mutation).
      root.style.removeProperty('font-size');
      sheet.textContent = ':root { font-size: 16px; }';
      page.width = 1440;
      page.height = 900;
      await tick();
      expect(page.wide).toBe(true);

      const fireRem = (width: number): void => {
        resizeCallback?.([{ contentRect: { width } } as ResizeObserverEntry], {} as ResizeObserver);
      };
      fireRem(16);
      sheet.textContent = ':root { font-size: 20px; }';
      fireRem(20);
      await tick();
      expect(page.wide).toBe(false);
    } finally {
      sheet.remove();
      stopWatch();
    }
  });

  it('falls back to 90rem when --container-wide is absent from the document stylesheet', async () => {
    root.style.removeProperty('--container-wide');
    page.width = 1280;
    page.height = 800;
    await tick();
    expect(page.wide).toBe(false);

    page.width = 1440;
    await tick();
    expect(page.wide).toBe(true);
  });
});

describe('unified presentation helpers', () => {
  it('maps compact to sheet and medium/expanded to popover or dialog consistently', () => {
    expect(overlayPresentation('compact')).toBe('sheet');
    expect(overlayPresentation('medium')).toBe('popover');
    expect(overlayPresentation('expanded')).toBe('popover');

    expect(dialogPresentation('compact')).toBe('sheet');
    expect(dialogPresentation('medium')).toBe('dialog');
    expect(dialogPresentation('expanded')).toBe('dialog');
  });

  it('resolves canonical pageWidthTier without ever reporting wide outside expanded stage', () => {
    expect(pageWidthTier('compact', true)).toBe('compact');
    expect(pageWidthTier('medium', true)).toBe('medium');
    expect(pageWidthTier('expanded', false)).toBe('expanded');
    expect(pageWidthTier('expanded', true)).toBe('wide');
  });

  it('exposes separator ARIA state without redundant aria-keyshortcuts and handles Arrow/Home/End keys', async () => {
    const onChange = vi.fn();
    page.width = 1440;
    page.height = 900;
    await tick();
    render(PaneResizer, {
      props: {
        label: 'Resize sidebar',
        value: 256,
        min: 200,
        max: 420,
        onChange,
        onReset: vi.fn(),
      },
    });
    const separator = screen.getByRole('separator', { name: 'Resize sidebar' });
    expect(separator).toHaveAttribute('aria-orientation', 'vertical');
    expect(separator).toHaveAttribute('aria-valuenow', '256');
    expect(separator).not.toHaveAttribute('aria-keyshortcuts');

    await fireEvent.keyDown(separator, { key: 'ArrowRight' });
    await fireEvent.keyDown(separator, { key: 'Home' });
    await fireEvent.keyDown(separator, { key: 'End' });
    expect(onChange).toHaveBeenCalledWith(272);
    expect(onChange).toHaveBeenCalledWith(200);
    expect(onChange).toHaveBeenCalledWith(420);
  });
});
