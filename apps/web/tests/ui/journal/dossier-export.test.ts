/** The entries of a journal's timeline saved as a file, from the press on (journal-dossier-save.ts). */
import { fireEvent, screen, waitFor } from '@testing-library/svelte';
import { expect, it, vi } from 'vitest';
import * as Y from 'yjs';

import { setFileSource } from '$lib/editor/files.ts';
import type { JournalEntriesPage } from '$lib/state/journal-types.ts';
import { BackendError } from '$lib/state/problems.ts';

import { deferred, GEL, notebook, PRIMER, saved } from './support.ts';

it('saves the entries shown, oldest first, as a dossier and as an index', async () => {
  await notebook();
  await fireEvent.click(await screen.findByRole('button', { name: '#gel 2' }));
  await fireEvent.click(screen.getByTestId('journal-export-md'));
  await waitFor(() => {
    expect(saved).toHaveLength(1);
  });
  const dossier = (await saved[0]?.blob.text()) ?? '';
  expect(saved[0]?.name).toMatch(/^Bench log - \d{4}-\d\d-\d\d\.md$/);
  expect(dossier).toContain('- Filters: #gel\n- Entries: 2');
  expect(dossier.indexOf('· Gel run](#entry-1)')).toBeGreaterThan(0);
  expect(dossier.indexOf('· Primer order](#entry-2)')).toBeGreaterThan(0);
  expect(dossier).toContain('- [[Protocol A]]: [1](#entry-1)');

  await fireEvent.click(screen.getByTestId('journal-export-csv'));
  await waitFor(() => {
    expect(saved).toHaveLength(2);
  });
  const rows = ((await saved[1]?.blob.text()) ?? '').trimEnd().split('\r\n');
  expect(rows[0]).toBe(
    '"Entry ID","Date","Title","Sealed revisions","Tags","References","Updated"',
  );
  expect(rows[1]).toMatch(/"Gel run",0,"pcr; gel","Protocol A",/);
  expect(rows).toHaveLength(3);
});

const press = (format: 'md' | 'csv'): Promise<unknown> =>
  fireEvent.click(screen.getByTestId(`journal-export-${format}`));
/** The text of the one file saved. */
async function file(): Promise<string> {
  await waitFor(() => {
    expect(saved).toHaveLength(1);
  });
  return (await saved[0]?.blob.text()) ?? '';
}

it('writes the open entry as it stands here, before the server has stored it', async () => {
  const { store } = await notebook([GEL]);
  store.showEntry(store.entries[0]?.id);
  store.openEntry?.openBody();
  await waitFor(() => {
    expect(store.openEntry?.room?.doc).toBeDefined();
  });
  vi.spyOn(store.openEntry ?? store, 'settleBody').mockReturnValue(new Promise(() => undefined));
  const line = new Y.XmlElement('paragraph');
  line.insert(0, [new Y.XmlText('Just typed')]);
  store.openEntry?.room?.doc?.getXmlFragment('default').push([line]);
  await press('md');
  expect(await file()).toContain('Just typed');
});

it('links to pictures and files where they are, and says so of one that is gone', async () => {
  const before = setFileSource({ url: (id) => `/files/${id}` });
  const file1 = new File(['x'], 'gel (1).png', { type: 'image/png' });
  const { api, store, workspace } = await notebook([PRIMER]);
  const { fileId } = await workspace.backend.upload(store.journalId, file1);
  const block = (type: string, id: string) => ({ type, attrs: { fileId: id } });
  const content = [
    { type: 'image', attrs: { fileId, alt: 'Lane 3' } },
    block('file', fileId),
    block('file', crypto.randomUUID()),
  ];
  vi.spyOn(api, 'getEntry').mockImplementation((_, id) => {
    const [entry] = store.entries;
    if (entry?.id !== id) throw new Error('expected the one entry');
    return Promise.resolve({ ...entry, body: { type: 'doc', content } });
  });
  await press('md');
  const dossier = await file();
  const address = new URL(`/files/${fileId}`, location.href).href;
  expect(dossier).toContain(`[Lane 3](${address})\n\n[gel (1).png](${address})\n\n`);
  expect(dossier).not.toContain('attachments/');
  setFileSource(before);
});

it('is not offered while the entries of another month are on their way, or did not come', async () => {
  const { api, store } = await notebook();
  const list = vi.spyOn(api, 'listEntries');
  const answer = deferred<JournalEntriesPage>();
  list.mockReturnValueOnce(answer.promise);
  const report = vi.spyOn(store.workspace, 'report').mockReturnValue(undefined);
  store.setMonthFilter('2026-10');
  await waitFor(() => {
    expect(screen.getByTestId('journal-export-md')).toBeDisabled();
  });
  answer.reject(new BackendError(503));
  await fireEvent.click(await screen.findByRole('button', { name: 'Try again' }));
  expect(report).toHaveBeenCalledOnce();
  await waitFor(() => {
    expect(screen.queryAllByTestId('journal-timeline-item')).toEqual([]);
  });
});

it('saves nothing when a text cannot be read', async () => {
  const { reads, workspace } = await notebook();
  await screen.findByRole('button', { name: '#gel 2' });
  const report = vi.spyOn(workspace, 'report').mockReturnValue(undefined);
  reads.mockRejectedValueOnce(new BackendError(503));
  await press('md');
  await waitFor(() => {
    expect(report).toHaveBeenCalledWith('load', expect.any(BackendError));
  });
  expect(saved).toEqual([]);
});

type Notebook = Awaited<ReturnType<typeof notebook>>;
it.each<[string, (book: Notebook, leave: () => void) => void]>([
  [
    'another place is opened',
    (_, leave) => {
      leave();
    },
  ],
  [
    'the journal may be read no more',
    ({ store }) => {
      store.missing = true;
    },
  ],
  [
    'its screen is gone',
    ({ view }) => {
      view.unmount();
    },
  ],
])('saves nothing once %s, though the last answer still comes', async (_, happens) => {
  const book = await notebook();
  await screen.findByRole('button', { name: '#gel 2' });
  const leave = book.workspace.activateContainer(book.store);
  const answer = deferred();
  const learn = vi
    .spyOn(book.workspace, 'learnUsers')
    .mockImplementation(() => answer.promise.then(() => undefined));
  await press('md');
  await waitFor(() => {
    expect(learn).toHaveBeenCalled();
  });
  happens(book, leave);
  answer.resolve(undefined);
  await new Promise((resolve) => setTimeout(resolve, 20));
  expect(saved).toEqual([]);
});

it('saves nothing while what an entry links to has no answer', async () => {
  const { store, workspace } = await notebook([PRIMER], (_, { workspace: { backend } }) => {
    vi.spyOn(backend.references, 'resolve').mockRejectedValue(new BackendError(503));
  });
  const [linked] = store.entries;
  await store.createEntry({
    body: {
      type: 'doc',
      content: [
        { type: 'paragraph', content: [{ type: 'reference', attrs: { id: linked?.id ?? '' } }] },
      ],
    },
  });
  const report = vi.spyOn(workspace, 'report').mockReturnValue(undefined);
  await fireEvent.click(screen.getByTestId('journal-export-csv'));
  await waitFor(() => {
    expect(report).toHaveBeenCalledWith('load', expect.any(Error));
  });
  expect(saved).toEqual([]);
});
