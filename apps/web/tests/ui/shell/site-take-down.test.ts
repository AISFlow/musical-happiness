/**
 * Taking a site down from its settings: asked first in place, then the site is off, its
 * settings forgotten and its address free for another site; a refusal is said beside the
 * button, and the site stays as it was.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import PublicSiteSettingsSection from '$lib/features/shell/PublicSiteSettingsSection.svelte';
import { NO_SITE } from '$lib/state/public-site.ts';
import { BackendError } from '$lib/state/problems.ts';
import { firstKanban } from '$lib/state/workspace-entry.ts';

import { setup } from '../../state/support.ts';

afterEach(cleanup);

/** A board of the shared workspace published at `/s/handbook`, its settings open. */
async function published() {
  const made = setup();
  const shared = (await made.backend.workspaces()).find((one) => one.kind !== 'personal');
  if (!shared) throw new Error('no shared workspace');
  await made.workspace.load(shared.id);
  const { board } = await made.backend.createBoard(
    shared.id,
    { title: 'Handbook' },
    firstKanban([], 'Board'),
  );
  await made.backend.setPublicSite(board.id, { ...NO_SITE, enabled: true, slug: 'handbook' });
  const view = render(PublicSiteSettingsSection, {
    props: { workspace: made.workspace, container: board, openVersion: 0 },
  });
  return { ...made, board, shared, rerender: view.rerender };
}

describe('taking a site down', () => {
  it('is asked first, then frees the address for another site', async () => {
    const { backend, board, shared } = await published();
    await fireEvent.click(await screen.findByTestId('share-site-remove-ask'));
    expect(screen.getByText(/Another site may then take the address \/s\/handbook\./)).toBeTruthy();
    expect((await backend.publicSite(board.id)).enabled).toBe(true);

    await fireEvent.click(screen.getByTestId('share-site-remove-confirm'));

    expect(await screen.findByTestId('share-site-removed')).toBeTruthy();
    expect(screen.queryByTestId('share-site-remove')).toBeNull();
    expect(await backend.publicSite(board.id)).toEqual(NO_SITE);
    const { board: other } = await backend.createBoard(
      shared.id,
      { title: 'Other' },
      firstKanban([], 'Board'),
    );
    const taken = await backend.setPublicSite(other.id, {
      ...NO_SITE,
      enabled: true,
      slug: 'handbook',
    });
    expect(taken.slug).toBe('handbook');
  });

  it('says why beside the button when it is refused, and keeps the site', async () => {
    const { backend, board } = await published();
    backend.failNext('deletePublicSite', new BackendError(403, { detail: 'admins only' }));
    await fireEvent.click(await screen.findByTestId('share-site-remove-ask'));
    await fireEvent.click(screen.getByTestId('share-site-remove-confirm'));

    expect((await screen.findByTestId('share-site-remove-refused')).textContent.trim()).toBe(
      'Only an admin can take the site down.',
    );
    await waitFor(async () => {
      expect((await backend.publicSite(board.id)).slug).toBe('handbook');
    });
    expect(screen.getByTestId('share-site-remove-ask')).toBeTruthy();
  });

  it('blocks editing and Save while takedown is asking or removing without stranding removal', async () => {
    const { backend } = await published();
    const titleInput = await screen.findByTestId<HTMLInputElement>('share-site-title');
    await fireEvent.input(titleInput, { target: { value: 'Edited title' } });

    const setSpy = vi.spyOn(backend, 'setPublicSite');
    let finishDelete!: () => void;
    const origDelete = backend.deletePublicSite.bind(backend);
    const deleteSpy = vi.spyOn(backend, 'deletePublicSite').mockImplementation(
      (id) =>
        new Promise<void>((resolve, reject) => {
          finishDelete = () => {
            void origDelete(id).then(resolve, reject);
          };
        }),
    );

    await fireEvent.click(screen.getByTestId('share-site-remove-ask'));
    expect(titleInput.disabled).toBe(true);
    expect(screen.getByTestId<HTMLButtonElement>('share-site-save').disabled).toBe(true);
    await fireEvent.submit(screen.getByTestId('share-site-section'));
    expect(setSpy).not.toHaveBeenCalled();

    await fireEvent.click(screen.getByTestId('share-site-remove-confirm'));
    expect(deleteSpy).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId<HTMLButtonElement>('share-site-save').disabled).toBe(true);
    // Attempting a programmatic form submit while DELETE is in flight must not bump readings or run Save.
    await fireEvent.submit(screen.getByTestId('share-site-section'));
    expect(setSpy).not.toHaveBeenCalled();

    finishDelete();
    expect(await screen.findByTestId('share-site-removed')).toBeTruthy();
    expect(screen.queryByTestId('share-site-remove')).toBeNull();
  });

  it('blocks takedown while Save is in flight and re-enables it when Save finishes', async () => {
    const { backend } = await published();
    const titleInput = await screen.findByTestId<HTMLInputElement>('share-site-title');
    await fireEvent.input(titleInput, { target: { value: 'Updated title' } });

    let finishSave!: () => void;
    const origSet = backend.setPublicSite.bind(backend);
    vi.spyOn(backend, 'setPublicSite').mockImplementation(
      (id, site) =>
        new Promise((resolve, reject) => {
          finishSave = () => {
            void origSet(id, site).then(resolve, reject);
          };
        }),
    );
    const deleteSpy = vi.spyOn(backend, 'deletePublicSite');

    await fireEvent.submit(screen.getByTestId('share-site-section'));
    const askButton = screen.getByTestId<HTMLButtonElement>('share-site-remove-ask');
    expect(askButton.disabled).toBe(true);
    expect(titleInput.disabled).toBe(true);
    await fireEvent.click(askButton);
    expect(screen.queryByTestId('share-site-remove-confirm')).toBeNull();
    expect(deleteSpy).not.toHaveBeenCalled();

    finishSave();
    await waitFor(() => {
      expect(screen.getByTestId<HTMLButtonElement>('share-site-remove-ask').disabled).toBe(false);
    });
    expect(deleteSpy).not.toHaveBeenCalled();
  });

  it('serializes reopen reload and takedown behind an in-flight Save', async () => {
    const { workspace, backend, board, rerender } = await published();
    const titleInput = await screen.findByTestId<HTMLInputElement>('share-site-title');
    await fireEvent.input(titleInput, { target: { value: 'Serialized title' } });

    const order: string[] = [];
    let finishSave!: () => void;
    const origSet = backend.setPublicSite.bind(backend);
    vi.spyOn(backend, 'setPublicSite').mockImplementation(
      (id, site) =>
        new Promise((resolve, reject) => {
          order.push('set:start');
          finishSave = () => {
            void origSet(id, site).then((saved) => {
              order.push('set:done');
              resolve(saved);
            }, reject);
          };
        }),
    );
    const origRead = backend.publicSite.bind(backend);
    const readSpy = vi.spyOn(backend, 'publicSite').mockImplementation(async (id) => {
      order.push('read');
      return origRead(id);
    });
    const origDelete = backend.deletePublicSite.bind(backend);
    vi.spyOn(backend, 'deletePublicSite').mockImplementation(async (id) => {
      order.push('delete');
      return origDelete(id);
    });

    await fireEvent.submit(screen.getByTestId('share-site-section'));
    expect(order).toEqual(['set:start']);

    // Reopen the dialog while Save is still in flight: reload waits for the write to settle.
    await rerender({ workspace, container: board, openVersion: 1 });
    await Promise.resolve();
    await Promise.resolve();
    expect(readSpy).not.toHaveBeenCalled();
    expect(screen.queryByTestId('share-site-remove-ask')).toBeNull();

    finishSave();
    const askButton = await screen.findByTestId('share-site-remove-ask');
    expect(screen.getByTestId<HTMLInputElement>('share-site-title').value).toBe('Serialized title');

    await fireEvent.click(askButton);
    await fireEvent.click(screen.getByTestId('share-site-remove-confirm'));
    expect(await screen.findByTestId('share-site-removed')).toBeTruthy();
    expect(order).toEqual(['set:start', 'set:done', 'read', 'delete']);
  });

  it('restores keyboard focus across takedown confirmation, cancel, refusal, and completion', async () => {
    const { backend } = await published();

    const askButton = await screen.findByTestId('share-site-remove-ask');
    await fireEvent.click(askButton);
    await waitFor(() => {
      expect(document.activeElement).toBe(screen.getByTestId('share-site-remove-cancel'));
    });

    await fireEvent.click(screen.getByTestId('share-site-remove-cancel'));
    await waitFor(() => {
      expect(document.activeElement).toBe(screen.getByTestId('share-site-remove-ask'));
    });

    // Refused takedown returns focus to the ask button once it remounts.
    backend.failNext('deletePublicSite', new BackendError(403, { detail: 'admins only' }));
    await fireEvent.click(screen.getByTestId('share-site-remove-ask'));
    const confirmButton = screen.getByTestId('share-site-remove-confirm');
    confirmButton.focus();
    await fireEvent.click(confirmButton);
    await screen.findByTestId('share-site-remove-refused');
    await waitFor(() => {
      expect(document.activeElement).toBe(screen.getByTestId('share-site-remove-ask'));
    });

    // Completed takedown moves focus to the site toggle when the removal block unmounts.
    await fireEvent.click(screen.getByTestId('share-site-remove-ask'));
    const confirmAgain = screen.getByTestId('share-site-remove-confirm');
    confirmAgain.focus();
    await fireEvent.click(confirmAgain);
    await screen.findByTestId('share-site-removed');
    await waitFor(() => {
      expect(document.activeElement).toBe(screen.getByTestId('share-site-enabled'));
    });
  });
});
