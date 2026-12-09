/**
 * The cover banner of a page, a board or a card: nothing drawn in a card's dialog until
 * there is a cover, the row's place kept while the appearance loads, a failure said
 * rather than taken for "no cover", what is shown kept
 * when the card or board it belongs to is updated, and the icon kept in one place.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import PageBannerHeader from '$lib/components/page-banner/PageBannerHeader.svelte';
import {
  defaultAppearance,
  type PageAppearance,
  type PageBannerHost,
} from '$lib/logic/appearance.ts';

const WORKSPACE = '01930000-0000-7000-8000-00000000a001';
const CARD = '01930000-0000-7000-8000-00000000a002';

afterEach(() => {
  cleanup();
});

/** A host whose appearance starts empty and takes every save, counting what it is asked. */
function hostOf(
  overrides: Partial<PageBannerHost> = {},
): PageBannerHost & { loads: () => number; saves: unknown[] } {
  let current: PageAppearance = defaultAppearance(WORKSPACE, 'block', CARD);
  let loads = 0;
  const saves: unknown[] = [];
  return {
    load: () => {
      loads += 1;
      return Promise.resolve(current);
    },
    save: (input) => {
      saves.push(input);
      current = {
        ...current,
        ...(input.coverPreset ? { coverKind: 'gradient', coverPreset: input.coverPreset } : {}),
        ...(input.coverKind === 'none' ? { coverKind: 'none', coverPreset: null } : {}),
        ...(input.icon !== undefined ? { icon: input.icon } : {}),
      };
      return Promise.resolve(current);
    },
    clear: () => Promise.resolve(),
    uploadCover: () => Promise.reject(new Error('no upload here')),
    coverUrl: () => undefined,
    loads: () => loads,
    saves,
    ...overrides,
  };
}

function hasAddCover(value: unknown): value is { addCover: () => void } {
  return typeof value === 'object' && value !== null && 'addCover' in value;
}

const props = (host: PageBannerHost) => ({
  host,
  workspaceId: WORKSPACE,
  targetKind: 'block' as const,
  targetId: CARD,
  editable: true,
});

describe('the cover banner', () => {
  it('draws nothing in a card dialog until there is a cover, which its menu puts on', async () => {
    const host = hostOf();
    const shown = render(PageBannerHeader, {
      ...props(host),
      manageIcon: false,
      offerWhenUnset: false,
    });
    await waitFor(() => {
      expect(host.loads()).toBe(1);
    });
    await tick();
    expect(screen.queryByTestId('page-banner-header')).toBeNull();
    expect(screen.queryByTestId('banner-add-cover')).toBeNull();

    const exported: unknown = shown.component;
    if (!hasAddCover(exported)) throw new Error('the banner gives no addCover');
    exported.addCover();
    const banner = await screen.findByTestId('page-cover-banner');
    expect(banner.getAttribute('data-cover-preset')).toBe('ocean');
  });

  it('keeps the place of its row while the appearance loads, where the row is drawn anyway', async () => {
    const pending = (): Promise<PageAppearance> => new Promise(() => undefined);
    const editor = render(PageBannerHeader, { ...props(hostOf({ load: pending })) });
    await tick();
    const kept = editor.container.querySelector(
      '.page-banner-root[aria-hidden="true"] .banner-meta-row',
    );
    expect(kept).not.toBeNull();
    editor.unmount();
    // A reader of a page with no icon is offered nothing: no place is kept.
    const reader = render(PageBannerHeader, {
      ...props(hostOf({ load: pending })),
      editable: false,
      manageIcon: false,
    });
    await tick();
    expect(reader.container.querySelector('.page-banner-root')).toBeNull();
  });

  it('says a failed load, and offers no cover that would replace one the page may have', async () => {
    const host = hostOf({ load: () => Promise.reject(new Error('offline')) });
    render(PageBannerHeader, props(host));
    expect(await screen.findByTestId('banner-load-error')).toHaveAttribute('role', 'alert');
    expect(screen.queryByTestId('banner-add-cover')).toBeNull();
    expect(host.saves).toEqual([]);
  });

  it('says a save that failed', async () => {
    const host = hostOf({ save: () => Promise.reject(new Error('forbidden')) });
    render(PageBannerHeader, props(host));
    await fireEvent.click(await screen.findByTestId('banner-add-cover'));
    expect(await screen.findByTestId('banner-save-error')).toHaveAttribute('role', 'alert');
  });

  it('keeps what it shows when the card it belongs to is updated and its host made again', async () => {
    const host = hostOf();
    const shown = render(PageBannerHeader, props(host));
    await fireEvent.click(await screen.findByTestId('banner-add-cover'));
    const banner = await screen.findByTestId('page-cover-banner');
    const again = hostOf();
    await shown.rerender({ ...props(again) });
    await tick();
    expect(again.loads()).toBe(0);
    expect(screen.getByTestId('page-cover-banner')).toBe(banner);
  });

  it('writes an icon to the board it belongs to alone', async () => {
    const host = hostOf();
    const onIconChange = vi.fn();
    render(PageBannerHeader, { ...props(host), icon: '', onIconChange });
    await fireEvent.click(await screen.findByTestId('banner-add-icon'));
    expect(onIconChange).toHaveBeenCalledTimes(1);
    expect(host.saves).toEqual([]);
  });
});
