/** The entries of a catalog copied or saved at one press, while pages are read and refused. */
import { cleanup, fireEvent, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { PAGE_SIZE, READ_MOST } from '$lib/features/catalog/catalog.ts';
import { m } from '$lib/i18n/paraglide/messages.js';

import { entry, heldPages, hubOf, many, show, textOf } from './catalog-fixtures.ts';

const saved = vi.fn((_file: Blob) => 'blob:saved');

beforeEach(() => {
  saved.mockClear();
  vi.stubGlobal('URL', Object.assign(URL, { createObjectURL: saved }));
  vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => undefined);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  Reflect.deleteProperty(navigator, 'clipboard');
});

function clipboard(value: Partial<Clipboard>): void {
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value });
}

const press = (what: 'copy-markdown' | 'export-csv') =>
  fireEvent.click(screen.getByTestId(`catalog-${what}`));

async function says(text: string): Promise<void> {
  await waitFor(() => {
    expect(screen.getByTestId('catalog-export-said')).toHaveTextContent(text);
  });
}

describe('the entries copied', () => {
  it('are of every page, in the order shown, and it says how many', async () => {
    const writeText = vi.fn((_text: string) => Promise.resolve());
    clipboard({ writeText });
    const { hub } = hubOf(many(PAGE_SIZE + 2));
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'visited');
    await press('copy-markdown');
    await says(m.catalog_export_copied({ count: PAGE_SIZE + 2 }));
    const lines = writeText.mock.calls[0]?.[0].trimEnd().split('\n') ?? [];
    expect(lines).toHaveLength(PAGE_SIZE + 4);
    expect(lines.at(-1)).toBe('- **e049**');
    expect(screen.getAllByTestId('catalog-card')).toHaveLength(PAGE_SIZE);
  });

  it('are in the order and under the title of the press, whatever is chosen after it', async () => {
    const writeText = vi.fn((_text: string) => Promise.resolve());
    clipboard({ writeText });
    const { gate, letGo } = heldPages();
    const all = [entry('z'), ...many(PAGE_SIZE + 1)];
    const { hub } = hubOf(all, gate);
    await hub.loadEntries({ limit: PAGE_SIZE });
    const { rerender } = show(hub, 'visited');
    await press('copy-markdown');
    await rerender({ sort: 'name', title: 'Another' });
    letGo();
    await says(m.catalog_export_copied({ count: all.length }));
    const lines = writeText.mock.calls[0]?.[0].split('\n') ?? [];
    expect(lines[0]).toBe('# Cafés');
    expect(lines[2]).toBe('- **z**');
  });

  it('are promised to the clipboard within the press, before they are read', async () => {
    class Item {
      readonly data: Record<string, Promise<Blob>>;
      constructor(data: Record<string, Promise<Blob>>) {
        this.data = data;
      }
    }
    vi.stubGlobal('ClipboardItem', Item);
    const written: Item[] = [];
    clipboard({
      write: (async (items: Item[]) => {
        written.push(...items);
        await Promise.all(items.flatMap((item) => Object.values(item.data)));
      }) as unknown as Clipboard['write'],
    });
    const { gate, letGo } = heldPages();
    const { hub } = hubOf(many(PAGE_SIZE + 2), gate);
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'visited');
    screen.getByTestId('catalog-copy-markdown').click();
    expect(written).toHaveLength(1);
    letGo();
    await says(m.catalog_export_copied({ count: PAGE_SIZE + 2 }));
    const plain = await written[0]?.data['text/plain'];
    if (!plain) throw new Error('no text was written');
    expect(plain.type).toBe('text/plain');
    expect((await textOf(plain)).split('\n')).toHaveLength(PAGE_SIZE + 5);
  });

  it('are not read for a browser without a clipboard', async () => {
    const { hub, listEntries } = hubOf(many(PAGE_SIZE + 2));
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'visited');
    await press('copy-markdown');
    await says(m.catalog_export_refused());
    expect(listEntries).toHaveBeenCalledOnce();
  });

  it('are refused by the browser, and it says so', async () => {
    clipboard({ writeText: () => Promise.reject(new DOMException('no', 'NotAllowedError')) });
    const { hub } = hubOf(many(2));
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'visited');
    await press('copy-markdown');
    await says(m.catalog_export_refused());
  });

  // An unhandled rejection fails the run.
  it('leave no promise behind where the clipboard refuses at once and a page fails later', async () => {
    vi.stubGlobal('ClipboardItem', vi.fn());
    clipboard({
      write: () => {
        throw new DOMException('no', 'NotAllowedError');
      },
    });
    const { gate, refuse } = heldPages();
    const { hub } = hubOf(many(PAGE_SIZE + 2), gate);
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'visited');
    await press('copy-markdown');
    refuse(new Error('refused'));
    await says(m.catalog_export_failed());
  });
});

describe('the entries saved', () => {
  it('are a file of every page', async () => {
    const { hub } = hubOf(many(PAGE_SIZE + 2));
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'visited');
    await press('export-csv');
    await says(m.catalog_export_saved({ count: PAGE_SIZE + 2 }));
    const file = saved.mock.calls[0]?.[0];
    if (!file) throw new Error('nothing was saved');
    expect((await textOf(file)).trimEnd().split('\r\n')).toHaveLength(PAGE_SIZE + 3);
  });

  it('are those of the region the map is narrowed to, past the places it shows', async () => {
    const all = [' Busan', 'Seoul', 'Seoul', 'Busan'].map((region, n) =>
      entry(`e${String(n)}`, { lat: 1, lng: 1, region }),
    );
    const { hub } = hubOf(all);
    await hub.loadEntries({ limit: 2 });
    const { rerender } = show(hub, 'visited', 'map');
    expect(await screen.findByTestId('catalog-map-partial')).toHaveTextContent('first 2 places');
    await fireEvent.click(screen.getByRole('button', { name: 'Busan 1' }));
    await press('export-csv');
    await says(m.catalog_export_saved({ count: 2 }));
    expect(await textOf(saved.mock.calls[0]?.[0] ?? new Blob())).not.toContain('Seoul');
    // Every place is read now. The region is the map's: it narrows no other view.
    expect(screen.queryByTestId('catalog-map-partial')).toBeNull();
    await rerender({ view: 'list' });
    await press('export-csv');
    await says(m.catalog_export_saved({ count: all.length }));
  });

  it('are none where a page cannot be read, and it says that', async () => {
    const { hub } = hubOf(many(PAGE_SIZE + 2), () => {
      throw new Error('refused');
    });
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'visited');
    await press('export-csv');
    await says(m.catalog_export_failed());
    expect(saved).not.toHaveBeenCalled();
  });

  it('are none where there are more than are read', async () => {
    const { hub } = hubOf(many(READ_MOST + 600));
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'visited');
    await press('export-csv');
    await says(m.catalog_export_many({ count: '10,000' }));
    expect(saved).not.toHaveBeenCalled();
  });

  it('are none where the list changed meanwhile', async () => {
    const { gate, letGo } = heldPages();
    const { hub } = hubOf(many(PAGE_SIZE + 2), gate);
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'visited');
    await press('export-csv');
    await hub.loadEntries({ q: 'other', limit: PAGE_SIZE });
    letGo();
    await says(m.catalog_export_left());
    expect(saved).not.toHaveBeenCalled();
  });

  it('are none once the screen was left', async () => {
    const { gate, letGo } = heldPages();
    const { hub } = hubOf(many(PAGE_SIZE + 2), gate);
    await hub.loadEntries({ limit: PAGE_SIZE });
    const { unmount } = show(hub, 'visited');
    await press('export-csv');
    unmount();
    letGo();
    expect(await hub.readAll()).toHaveLength(PAGE_SIZE + 2);
    await new Promise((resolve) => setTimeout(resolve, 5));
    expect(saved).not.toHaveBeenCalled();
  });

  it('tell of a file that could not be made as that, not as a refused copy', async () => {
    saved.mockImplementationOnce(() => {
      throw new RangeError('Invalid string length');
    });
    const { hub } = hubOf(many(2));
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'visited');
    await press('export-csv');
    await says(m.catalog_export_unsaved());
  });
});
