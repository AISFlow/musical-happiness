/**
 * The catalog's import of Google Maps saved places: each file chosen goes to the
 * catalog chosen (or one named after it), what it did is said, a file that fails says
 * why and the rest still go, and the screen reads its catalogs again after each.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { CatalogHub } from '$lib/features/catalog/catalog-hub.svelte.ts';
import CatalogImport from '$lib/features/catalog/CatalogImport.svelte';
import { releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
import { BackendError } from '$lib/state/backend.ts';
import type { Catalog, CatalogPlacesImported, CatalogsApi } from '$lib/state/catalog-types.ts';

afterEach(async () => {
  releaseOverlayEntries();
  cleanup();
  await new Promise((resolve) => setTimeout(resolve, 25));
});

function catalog(id: string, title: string): Catalog {
  return {
    id,
    workspaceId: 'w',
    title,
    icon: '',
    category: 'dining',
    description: '',
    sortOrder: 0,
    createdBy: 'u',
    createdAt: 1,
    updatedAt: 1,
    entryCount: 2,
    placedCount: 2,
  };
}

function imported(of: Catalog, added: number): CatalogPlacesImported {
  return {
    catalog: of,
    catalogCreated: true,
    added,
    placed: added,
    existing: 0,
    skipped: 1,
    overLimit: 0,
    warnings: [{ code: 'no_address', entry: 'Untitled pin' }],
    warningsLeftOut: 0,
  };
}

describe('the catalog import drawer', () => {
  it('imports each file into a catalog of its own, says why one failed and goes on', async () => {
    const importPlaces = vi
      .fn<CatalogsApi['importPlaces']>()
      .mockResolvedValueOnce(imported(catalog('c1', 'Saved Places'), 2))
      .mockRejectedValueOnce(new BackendError(422, { detail: 'no places' }))
      .mockResolvedValueOnce(imported(catalog('c2', 'Seoul'), 1));
    const hub = new CatalogHub({ importPlaces } as unknown as CatalogsApi, 'w');
    const onImported = vi.fn();
    render(CatalogImport, {
      props: { open: true, hub, selected: undefined, returnFocus: () => null, onImported },
    });
    const input = screen.getByTestId<HTMLInputElement>('catalog-import-files');
    const files = [
      new File(['{}'], 'Saved Places.json'),
      new File(['x'], 'notes.json'),
      new File(['Title,URL'], 'Seoul.csv'),
    ];
    Object.defineProperty(input, 'files', { value: files, configurable: true });
    await fireEvent.change(input);
    await fireEvent.change(screen.getByTestId('catalog-import-category'), {
      target: { value: 'cafe_drink' },
    });
    const form = input.closest('form');
    if (!form) throw new Error('the files are chosen in a form');
    await fireEvent.submit(form);

    const outcomes = screen.getByTestId('catalog-import-outcomes');
    await waitFor(() => {
      expect(outcomes.textContent).toContain('Seoul: 1 added');
    });
    expect(importPlaces.mock.calls.map(([, file, at]) => [file.name, at])).toEqual([
      ['Saved Places.json', { catalogId: undefined, category: 'cafe_drink' }],
      ['notes.json', { catalogId: undefined, category: 'cafe_drink' }],
      ['Seoul.csv', { catalogId: undefined, category: 'cafe_drink' }],
    ]);
    expect(outcomes.textContent).toContain('Saved Places: 2 added');
    expect(outcomes.textContent).toContain('notes.json could not be imported: The file is not');
    expect(screen.getAllByTestId('catalog-import-warnings')).toHaveLength(2);
    expect(onImported.mock.calls).toEqual([['c1'], ['c2']]);
  });

  it('sends the places to the catalog shown when the drawer opened', async () => {
    const shown = catalog('c9', 'Coffee');
    const importPlaces = vi
      .fn<CatalogsApi['importPlaces']>()
      .mockResolvedValue({ ...imported(shown, 1), catalogCreated: false });
    const hub = new CatalogHub({ importPlaces } as unknown as CatalogsApi, 'w');
    hub.catalogs = [shown];
    render(CatalogImport, {
      props: { open: true, hub, selected: 'c9', returnFocus: () => null, onImported: vi.fn() },
    });
    expect(screen.queryByTestId('catalog-import-category')).toBeNull();
    const input = screen.getByTestId<HTMLInputElement>('catalog-import-files');
    Object.defineProperty(input, 'files', {
      value: [new File(['{}'], 'a.json')],
      configurable: true,
    });
    await fireEvent.change(input);
    const form = input.closest('form');
    if (!form) throw new Error('the files are chosen in a form');
    await fireEvent.submit(form);
    await waitFor(() => {
      expect(importPlaces).toHaveBeenCalledOnce();
    });
    expect(importPlaces.mock.calls[0]?.[2]).toMatchObject({ catalogId: 'c9' });
  });

  it('says what a full catalog left out, and the catalog limit only when it is refused', async () => {
    const limit = new BackendError(400, {
      detail: 'a workspace has at most 50 catalogs',
      errors: [{ pointer: '/title', detail: 'at most 50', reason: 'too_long' }],
    });
    const importPlaces = vi
      .fn<CatalogsApi['importPlaces']>()
      .mockResolvedValueOnce({ ...imported(catalog('c1', 'Saved Places'), 2), overLimit: 3 })
      .mockRejectedValueOnce(limit)
      .mockRejectedValueOnce(new BackendError(400, { detail: 'the upload timed out' }));
    const hub = new CatalogHub({ importPlaces } as unknown as CatalogsApi, 'w');
    render(CatalogImport, {
      props: { open: true, hub, selected: undefined, returnFocus: () => null, onImported: vi.fn() },
    });
    const input = screen.getByTestId<HTMLInputElement>('catalog-import-files');
    const files = ['a.json', 'b.json', 'c.json'].map((name) => new File(['{}'], name));
    Object.defineProperty(input, 'files', { value: files, configurable: true });
    await fireEvent.change(input);
    const form = input.closest('form');
    if (!form) throw new Error('the files are chosen in a form');
    await fireEvent.submit(form);
    const outcomes = screen.getByTestId('catalog-import-outcomes');
    await waitFor(() => {
      expect(outcomes.textContent).toContain('c.json could not be imported');
    });
    expect(outcomes.textContent).toContain(
      'Saved Places: 2 added (2 on the map), 0 already there, 1 skipped.',
    );
    expect(outcomes.textContent).toContain('3 more were left out');
    expect(outcomes.textContent).toContain(
      'b.json could not be imported: A workspace can hold at most 50 catalogs.',
    );
    expect(outcomes.textContent).toContain(
      'c.json could not be imported: Nothing was imported from it.',
    );
    expect(importPlaces.mock.calls[0]?.[2]).toMatchObject({ category: 'other' });
  });

  it('holds the target and the kind while files are sent, and sends none once it is gone', async () => {
    let answer: (value: CatalogPlacesImported) => void = () => undefined;
    const importPlaces = vi.fn<CatalogsApi['importPlaces']>(
      () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    );
    const hub = new CatalogHub({ importPlaces } as unknown as CatalogsApi, 'w');
    const drawer = render(CatalogImport, {
      props: { open: true, hub, selected: undefined, returnFocus: () => null, onImported: vi.fn() },
    });
    const input = screen.getByTestId<HTMLInputElement>('catalog-import-files');
    const files = ['a.json', 'b.json'].map((name) => new File(['{}'], name));
    Object.defineProperty(input, 'files', { value: files, configurable: true });
    await fireEvent.change(input);
    const form = input.closest('form');
    if (!form) throw new Error('the files are chosen in a form');
    await fireEvent.submit(form);
    await waitFor(() => {
      expect(importPlaces).toHaveBeenCalledOnce();
    });
    expect(screen.getByTestId<HTMLSelectElement>('catalog-import-target').disabled).toBe(true);
    expect(screen.getByTestId<HTMLSelectElement>('catalog-import-category').disabled).toBe(true);
    drawer.unmount();
    answer(imported(catalog('c1', 'a'), 1));
    await new Promise((resolve) => setTimeout(resolve, 25));
    expect(importPlaces).toHaveBeenCalledOnce();
  });
});
