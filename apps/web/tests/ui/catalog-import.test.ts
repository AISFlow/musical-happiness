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
});
