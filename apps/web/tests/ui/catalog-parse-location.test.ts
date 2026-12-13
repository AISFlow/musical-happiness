/**
 * Component tests for `parseCatalogLocation` inside `EntryDrawer`:
 * - parses a map link or coordinates via `CatalogsApi.parseLocation`, showing
 *   coordinates and filling an empty place name
 * - shows a refusal beside the field on 400 while keeping what the reader typed
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import EntryDrawer from '$lib/features/catalog/EntryDrawer.svelte';
import { CatalogHub } from '$lib/features/catalog/catalog-hub.svelte.ts';
import { releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
import type { Catalog, CatalogsApi } from '$lib/state/catalog-types.ts';
import { BackendError } from '$lib/state/problems.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(() => {
  cleanup();
  releaseOverlayEntries();
  vi.restoreAllMocks();
});

const SAMPLE_CATALOG: Catalog = {
  id: 'c1',
  workspaceId: 'w1',
  title: 'Coffee',
  icon: '☕',
  category: 'cafe_drink',
  description: '',
  sortOrder: 0,
  createdBy: 'u1',
  createdAt: 1,
  updatedAt: 1,
  entryCount: 0,
  placedCount: 0,
};

function fakeWorkspace(): Workspace {
  return {
    me: { id: 'u1' },
    info: { id: 'w1', role: 'admin', kind: 'shared' },
  } as unknown as Workspace;
}

function makeApi(parseLocation: NonNullable<CatalogsApi['parseLocation']>): CatalogsApi {
  return {
    listCatalogs: vi.fn().mockResolvedValue([SAMPLE_CATALOG]),
    createCatalog: vi.fn(),
    updateCatalog: vi.fn(),
    deleteCatalog: vi.fn(),
    listEntries: vi.fn().mockResolvedValue({ entries: [], nextCursor: null }),
    createEntry: vi.fn(),
    updateEntry: vi.fn(),
    deleteEntry: vi.fn(),
    putCover: vi.fn(),
    removeCover: vi.fn(),
    coverUrl: () => undefined,
    recap: vi.fn(),
    importPlaces: vi.fn(),
    parseLocation,
  };
}

describe('parseCatalogLocation in EntryDrawer', () => {
  it('parses coordinates and fills an empty place name, preserving typed text on 400 refusal', async () => {
    const parseLocation = vi
      .fn()
      .mockResolvedValueOnce({
        lat: 37.5776,
        lng: 126.9866,
        label: 'Onion Anguk',
        source: 'google_maps_url',
      })
      .mockRejectedValueOnce(new BackendError(400, { detail: 'names no place' }));

    const hub = new CatalogHub(makeApi(parseLocation), 'w1');
    hub.catalogs = [SAMPLE_CATALOG];

    render(EntryDrawer, {
      props: {
        open: true,
        hub,
        workspace: fakeWorkspace(),
        entry: undefined,
        catalogId: 'c1',
        returnFocus: () => null,
        onChanged: vi.fn(),
      },
    });

    const input = screen.getByTestId<HTMLInputElement>('catalog-entry-location');
    const parseBtn = screen.getByTestId('catalog-entry-location-parse');
    expect(parseBtn).toBeDisabled();

    const mapUrl = 'https://www.google.com/maps/place/Onion+Anguk/@37.5776,126.9866,17z';
    await fireEvent.input(input, { target: { value: mapUrl } });
    expect(parseBtn).toBeEnabled();
    await fireEvent.click(parseBtn);

    await waitFor(() => {
      expect(screen.getByTestId('catalog-entry-location-parsed')).toHaveTextContent(
        'Coordinates: 37.5776, 126.9866 · Onion Anguk',
      );
    });
    expect(parseLocation).toHaveBeenCalledWith('w1', mapUrl, expect.any(AbortSignal));
    expect(screen.getByTestId<HTMLInputElement>('catalog-entry-place-name').value).toBe(
      'Onion Anguk',
    );

    // A refused link shows an error beside the field and keeps what was typed.
    await fireEvent.input(input, { target: { value: 'https://maps.app.goo.gl/short' } });
    await fireEvent.click(parseBtn);

    await waitFor(() => {
      expect(screen.getByTestId('catalog-entry-location-error')).toBeTruthy();
    });
    expect(input.value).toBe('https://maps.app.goo.gl/short');
  });

  it('discards a late parse after the input changes and never overwrites a user-edited placeName', async () => {
    let finishFirst!: (value: { lat: number; lng: number; label: string; source: string }) => void;
    let firstSignal: AbortSignal | undefined;
    const parseLocation = vi
      .fn()
      .mockImplementationOnce(
        (_ws: string, _text: string, signal?: AbortSignal) =>
          new Promise((resolve) => {
            firstSignal = signal;
            finishFirst = resolve;
          }),
      )
      .mockResolvedValueOnce({
        lat: 37.5665,
        lng: 126.978,
        label: 'Server Suggested Name',
        source: 'coordinates',
      });

    const hub = new CatalogHub(makeApi(parseLocation), 'w1');
    hub.catalogs = [SAMPLE_CATALOG];

    render(EntryDrawer, {
      props: {
        open: true,
        hub,
        workspace: fakeWorkspace(),
        entry: undefined,
        catalogId: 'c1',
        returnFocus: () => null,
        onChanged: vi.fn(),
      },
    });

    const input = screen.getByTestId<HTMLInputElement>('catalog-entry-location');
    const nameInput = screen.getByTestId<HTMLInputElement>('catalog-entry-place-name');
    const parseBtn = screen.getByTestId('catalog-entry-location-parse');

    await fireEvent.input(input, { target: { value: '37.5776, 126.9866' } });
    await fireEvent.click(parseBtn);
    expect(parseLocation).toHaveBeenCalledTimes(1);

    // User changes the location text before the first parse settles.
    await fireEvent.input(input, { target: { value: '37.5665, 126.9780' } });
    expect(firstSignal?.aborted).toBe(true);

    // Even if the first promise resolves late, its coordinates and label are ignored.
    finishFirst({ lat: 37.5776, lng: 126.9866, label: 'Stale Place', source: 'coordinates' });
    await Promise.resolve();
    expect(screen.queryByTestId('catalog-entry-location-parsed')).toBeNull();
    expect(nameInput.value).toBe('');

    // User explicitly edits placeName (even clearing it after typing): late auto-fill stays out.
    await fireEvent.input(nameInput, { target: { value: 'My Cafe' } });
    await fireEvent.input(nameInput, { target: { value: '' } });
    await fireEvent.click(parseBtn);

    await waitFor(() => {
      expect(screen.getByTestId('catalog-entry-location-parsed')).toHaveTextContent(
        'Coordinates: 37.5665, 126.9780 · Server Suggested Name',
      );
    });
    expect(nameInput.value).toBe('');
  });

  it('auto-parses when paste and insertFromPaste input arrive in separate tasks and enforces maxlength', async () => {
    const mapUrl = 'https://www.google.com/maps/place/Cafe+B/@37.5512,126.9882,17z';
    const parseLocation = vi.fn().mockResolvedValueOnce({
      lat: 37.5512,
      lng: 126.9882,
      label: 'Cafe B',
      source: 'google_maps_url',
    });

    const hub = new CatalogHub(makeApi(parseLocation), 'w1');
    hub.catalogs = [SAMPLE_CATALOG];

    render(EntryDrawer, {
      props: {
        open: true,
        hub,
        workspace: fakeWorkspace(),
        entry: undefined,
        catalogId: 'c1',
        returnFocus: () => null,
        onChanged: vi.fn(),
      },
    });

    const input = screen.getByTestId<HTMLInputElement>('catalog-entry-location');
    expect(input.maxLength).toBe(2048);

    const paste = new Event('paste', { bubbles: true, cancelable: true });
    Object.defineProperty(paste, 'clipboardData', {
      value: { getData: () => mapUrl },
    });
    input.dispatchEvent(paste);

    // Yield a macrotask so any microtask queued in handlePaste has already flushed before input fires.
    await new Promise<void>((resolve) => {
      setTimeout(resolve, 0);
    });
    expect(parseLocation).not.toHaveBeenCalled();

    input.value = mapUrl;
    input.dispatchEvent(
      new InputEvent('input', {
        bubbles: true,
        inputType: 'insertFromPaste',
        data: mapUrl,
      }),
    );

    await waitFor(() => {
      expect(screen.getByTestId('catalog-entry-location-parsed')).toHaveTextContent(
        'Coordinates: 37.5512, 126.9882 · Cafe B',
      );
    });
    expect(parseLocation).toHaveBeenCalledTimes(1);
    expect(parseLocation).toHaveBeenCalledWith('w1', mapUrl, expect.any(AbortSignal));
  });

  it('clears an auto-filled placeName when location text changes so a second link fills its own label', async () => {
    const parseLocation = vi
      .fn()
      .mockResolvedValueOnce({
        lat: 37.5776,
        lng: 126.9866,
        label: 'Place A',
        source: 'google_maps_url',
      })
      .mockResolvedValueOnce({
        lat: 35.6586,
        lng: 139.7454,
        label: 'Place B',
        source: 'google_maps_url',
      });

    const hub = new CatalogHub(makeApi(parseLocation), 'w1');
    hub.catalogs = [SAMPLE_CATALOG];

    render(EntryDrawer, {
      props: {
        open: true,
        hub,
        workspace: fakeWorkspace(),
        entry: undefined,
        catalogId: 'c1',
        returnFocus: () => null,
        onChanged: vi.fn(),
      },
    });

    const input = screen.getByTestId<HTMLInputElement>('catalog-entry-location');
    const nameInput = screen.getByTestId<HTMLInputElement>('catalog-entry-place-name');
    const parseBtn = screen.getByTestId('catalog-entry-location-parse');

    await fireEvent.input(input, {
      target: { value: 'https://www.google.com/maps/place/Place+A/@37.5776,126.9866,17z' },
    });
    await fireEvent.click(parseBtn);
    await waitFor(() => {
      expect(nameInput.value).toBe('Place A');
    });

    // Replacing the location text clears the auto-filled name so Place B's label takes over.
    await fireEvent.input(input, {
      target: { value: 'https://www.google.com/maps/place/Place+B/@35.6586,139.7454,17z' },
    });
    expect(nameInput.value).toBe('');

    await fireEvent.click(parseBtn);
    await waitFor(() => {
      expect(nameInput.value).toBe('Place B');
    });
  });
});
