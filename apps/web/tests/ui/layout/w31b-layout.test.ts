/**
 * Behavioral tests for Wave 31B-1 layout contracts:
 * - `page.wide` (`>= --container-wide`, 90rem / 1440px) across mobile, laptop, 1440p, and zoomed root font sizes
 * - Unified `overlayPresentation`, `dialogPresentation`, and `pageWidthTier` in `lib/layout/presentation.ts`
 * - `PaneResizer` keyboard shortcut discoverability (`aria-keyshortcuts`)
 */
import { cleanup, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import PaneResizer from '$lib/layout/PaneResizer.svelte';
import {
  dialogPresentation,
  overlayPresentation,
  pageWidthTier,
} from '$lib/layout/presentation.ts';
import { page } from '$lib/layout/room.svelte.ts';

const root = document.documentElement;

beforeEach(() => {
  root.style.fontSize = '16px';
  root.style.setProperty('--container-medium', '37.5rem');
  root.style.setProperty('--container-expanded', '52.5rem');
  root.style.setProperty('--container-wide', '90rem');
  root.style.setProperty('--stage-min-height', '31.25rem');
  page.width = 0;
  page.height = 0;
});

afterEach(() => {
  cleanup();
  root.removeAttribute('style');
  page.width = 0;
  page.height = 0;
});

describe('page.wide reactive contract (--container-wide: 90rem)', () => {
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

  it('exposes keyboard resize shortcuts on PaneResizer separator', async () => {
    page.width = 1440;
    page.height = 900;
    await tick();
    render(PaneResizer, {
      props: {
        label: 'Resize sidebar',
        value: 256,
        min: 200,
        max: 420,
        onChange: vi.fn(),
        onReset: vi.fn(),
      },
    });
    expect(screen.getByRole('separator', { name: 'Resize sidebar' })).toHaveAttribute(
      'aria-keyshortcuts',
      'ArrowLeft ArrowRight Home End',
    );
  });
});
