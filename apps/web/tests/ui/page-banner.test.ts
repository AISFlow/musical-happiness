/**
 * The cover banner of a page, a board or a card: nothing drawn in a card's dialog until
 * there is a cover, which the host's menu puts on and takes off as the banner tells it
 * (`coverMenu`), the row's place kept while the appearance loads, a failure said rather
 * than taken for "no cover", what is shown kept when the card or board it belongs to is
 * updated, the icon kept in one place, and a card's cover read and written by a member
 * of the workspace who has not joined its open board.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { BannerState } from '$lib/components/page-banner/banner-state.svelte.ts';
import type { CoverMenu } from '$lib/components/page-banner/cover-menu.ts';
import PageBannerHeader from '$lib/components/page-banner/PageBannerHeader.svelte';
import CardContent from '$lib/features/card/CardContent.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import {
  defaultAppearance,
  MAX_COVER_BYTES,
  type PageAppearance,
  type PageBannerHost,
} from '$lib/logic/appearance.ts';
import { BackendError } from '$lib/state/backend.ts';
import { pageAppearanceHost } from '$lib/state/page-appearance-host.ts';
import { reasonLine } from '$lib/state/problem-line.ts';

import { boardOpened, setup } from '../state/support.ts';

const WORKSPACE = '01930000-0000-7000-8000-00000000a001';
const CARD = '01930000-0000-7000-8000-00000000a002';

afterEach(() => {
  vi.unstubAllGlobals();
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

/** The cover as the banner tells its host's menu, read anew at each call. */
function coverMenuOf(value: unknown): () => CoverMenu {
  const read = (value as { coverMenu?: unknown } | null)?.coverMenu;
  if (typeof read !== 'function') throw new Error('the banner gives no coverMenu');
  return read as () => CoverMenu;
}

const props = (host: PageBannerHost) => ({
  host,
  workspaceId: WORKSPACE,
  targetKind: 'block' as const,
  targetId: CARD,
  editable: true,
});

describe('the cover banner', () => {
  it('draws nothing in a card dialog until there is a cover, which its menu puts on and takes off', async () => {
    let arrive: (() => void) | undefined;
    const base = hostOf();
    const host = hostOf({
      load: (signal) =>
        new Promise((resolve) => {
          arrive = () => {
            resolve(base.load(signal));
          };
        }),
    });
    const shown = render(PageBannerHeader, {
      ...props(host),
      manageIcon: false,
      offerWhenUnset: false,
    });
    const menu = coverMenuOf(shown.component);
    // Until the appearance is known, "add" would replace a cover the card may have: it waits.
    expect(menu().state).toBe('loading');
    menu().add();
    await tick();
    expect(host.saves).toEqual([]);

    arrive?.();
    await waitFor(() => {
      expect(menu().state).toBe('none');
    });
    expect(screen.queryByTestId('page-banner-header')).toBeNull();
    expect(screen.queryByTestId('banner-add-cover')).toBeNull();
    menu().add();
    const banner = await screen.findByTestId('page-cover-banner');
    expect(banner.getAttribute('data-cover-preset')).toBe('ocean');
    expect(menu().state).toBe('set');

    menu().remove();
    await waitFor(() => {
      expect(screen.queryByTestId('page-cover-banner')).toBeNull();
    });
    expect(menu().state).toBe('none');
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
    const shown = render(PageBannerHeader, props(host));
    expect(await screen.findByTestId('banner-load-error')).toHaveAttribute('role', 'alert');
    expect(screen.queryByTestId('banner-add-cover')).toBeNull();
    expect(coverMenuOf(shown.component)().state).toBe('failed');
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

describe("a card's cover on an open board the reader has not joined", () => {
  it('is shown to them, and changed from the card\'s "…" once a write has joined them', async () => {
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe = vi.fn();
        unobserve = vi.fn();
        disconnect = vi.fn();
      },
    );
    const made = setup();
    await made.workspace.load();
    const first = made.workspace.sidebar.flatMap((entry) => entry.containers)[0];
    const stored = first && made.world.containers.get(first.id);
    if (!first || !stored) throw new Error('the seed has no board');
    const readerId = (await made.backend.me()).id;
    const cardId = (await made.backend.cards(first.id)).find((card) => !card.fields.isTemplate)?.id;
    if (!cardId) throw new Error('the seed board has no card');
    const appearances = await made.backend.pageAppearances();
    const workspaceId = made.world.workspace.id;
    await appearances.put(workspaceId, 'block', cardId, {
      coverKind: 'gradient',
      coverPreset: 'sunset',
    });
    made.world.containers.set(first.id, { ...stored, visibility: 'open' });
    made.world.members.set(
      first.id,
      (made.world.members.get(first.id) ?? []).filter((member) => member.userId !== readerId),
    );
    const board = await boardOpened(made.workspace, first.id);
    const card = await board.showCard(cardId);
    await waitFor(() => {
      expect(card.status).toBe('ready');
    });
    expect([board.role, board.joinsOnWrite, board.canEdit]).toEqual(['', true, true]);
    const joins = vi.spyOn(made.backend, 'joinContainer');

    render(CardContent, {
      board,
      view: board.views[0],
      card,
      frame: 'dialog',
      cardHref: (id: string) => `/card/${id}`,
      onClose: () => undefined,
    });
    const cover = await screen.findByTestId('page-cover-banner');
    expect(cover.getAttribute('data-cover-preset')).toBe('sunset');

    await fireEvent.click(screen.getByTestId('card-menu'));
    await fireEvent.click(await screen.findByRole('menuitem', { name: 'Remove cover' }));
    await waitFor(() => {
      expect(screen.queryByTestId('page-cover-banner')).toBeNull();
    });
    expect(joins).toHaveBeenCalledOnce();
    expect((await appearances.get(workspaceId, 'block', cardId)).coverKind).toBe('none');
    expect(made.workspace.problems).toHaveLength(0);
  });
});

describe('BannerState reasonLine capture', () => {
  it('records localized uploadError and saveError via reasonLine and clears them on retry or success', async () => {
    const cases: [number, string, () => string][] = [
      [422, 'unsupported_image_format', m.problem_unsupported_image_format],
      [413, 'file_too_large', m.problem_file_too_large],
      [507, 'storage_full', m.problem_storage_full],
    ];
    for (const [status, reason, expected] of cases) {
      const state = new BannerState(
        hostOf({
          reasonOf: reasonLine,
          uploadCover: () =>
            Promise.reject(new BackendError(status as 413 | 422 | 507, { reason })),
        }),
        WORKSPACE,
        'block',
        CARD,
      );
      await state.handleFile(new File(['img'], 'cover.png', { type: 'image/png' }));
      expect(state.uploadFailed).toBe(true);
      expect(state.uploadError).toBe(expected());
    }

    // Generic upload error leaves uploadError undefined so templates keep their own fallback.
    const generic = new BannerState(
      hostOf({
        reasonOf: reasonLine,
        uploadCover: () => Promise.reject(new Error('network blip')),
      }),
      WORKSPACE,
      'block',
      CARD,
    );
    await generic.handleFile(new File(['img'], 'cover.png', { type: 'image/png' }));
    expect(generic.uploadFailed).toBe(true);
    expect(generic.uploadError).toBeUndefined();

    // Client-side MAX_COVER_BYTES check populates uploadError with problem_file_too_large.
    const oversized = new File([new Uint8Array(MAX_COVER_BYTES + 1)], 'huge.png', {
      type: 'image/png',
    });
    await generic.handleFile(oversized);
    expect(generic.uploadFailed).toBe(true);
    expect(generic.uploadError).toBe(m.problem_file_too_large());

    // applySave & removeCover capture saveError via reasonLine and reset on subsequent success.
    let failSave = true;
    const base = hostOf({ reasonOf: reasonLine });
    const saving = new BannerState(
      {
        ...base,
        save: (input) =>
          failSave
            ? Promise.reject(new BackendError(403, { reason: 'plan_limit' }))
            : base.save(input),
        clear: () => Promise.reject(new BackendError(409, { reason: 'version_conflict' })),
      },
      WORKSPACE,
      'block',
      CARD,
    );
    await saving.applySave({ coverKind: 'gradient', coverPreset: 'ocean' });
    expect(saving.saveFailed).toBe(true);
    expect(saving.saveError).toBe(m.problem_plan());

    await saving.removeCover();
    expect(saving.saveFailed).toBe(true);
    expect(saving.saveError).toBe(m.problem_version_conflict());

    failSave = false;
    await saving.applySave({ coverKind: 'gradient', coverPreset: 'ocean' });
    expect(saving.saveFailed).toBe(false);
    expect(saving.saveError).toBeUndefined();

    // pageAppearanceHost wires reasonOf to reasonLine automatically.
    const made = setup();
    const host = pageAppearanceHost({ backend: made.backend }, WORKSPACE, 'block', CARD);
    expect(host?.reasonOf?.(new BackendError(507, { reason: 'storage_full' }))).toBe(
      m.problem_storage_full(),
    );
  });

  it('renders mapped uploadError and saveError in PageBannerHeader and falls back on generic errors', async () => {
    let uploadRejection: Error = new BackendError(422, {
      reason: 'unsupported_image_format',
    });
    const uploadHost = hostOf({
      reasonOf: reasonLine,
      uploadCover: () => Promise.reject(uploadRejection),
    });
    const first = render(PageBannerHeader, props(uploadHost));
    await fireEvent.click(await screen.findByTestId('banner-add-cover'));
    const fileInput = await screen.findByTestId('banner-file-input');

    await fireEvent.change(fileInput, {
      target: { files: [new File(['img'], 'bad.heic', { type: 'image/heic' })] },
    });
    expect(await screen.findByTestId('banner-upload-error')).toHaveTextContent(
      m.problem_unsupported_image_format(),
    );

    uploadRejection = new Error('network blip');
    await fireEvent.change(fileInput, {
      target: { files: [new File(['img'], 'cover.png', { type: 'image/png' })] },
    });
    await waitFor(() => {
      expect(screen.getByTestId('banner-upload-error')).toHaveTextContent(m.banner_upload_failed());
    });
    first.unmount();

    let saveRejection: Error = new BackendError(403, { reason: 'plan_limit' });
    const saveHost = hostOf({
      reasonOf: reasonLine,
      save: () => Promise.reject(saveRejection),
    });
    render(PageBannerHeader, props(saveHost));
    await fireEvent.click(await screen.findByTestId('banner-add-cover'));
    expect(await screen.findByTestId('banner-save-error')).toHaveTextContent(m.problem_plan());

    saveRejection = new Error('transient failure');
    await fireEvent.click(screen.getByTestId('banner-preset-sunset'));
    await waitFor(() => {
      expect(screen.getByTestId('banner-save-error')).toHaveTextContent(m.banner_save_failed());
    });
  });
});
