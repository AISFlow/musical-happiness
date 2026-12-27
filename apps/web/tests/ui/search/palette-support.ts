/** The palette over the backend in memory: the search of the workspace, opened, with a container of each kind. */
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';

import WorkspaceSearch from '../../../src/app/WorkspaceSearch.svelte';
import { Router } from '../../../src/app/router.svelte.ts';
import { ownSpaceOf } from '$lib/state/memory/spaces.ts';
import type { Container } from '$lib/logic/wire.ts';

import { loadTemplates, setup, type Setup } from '../../state/support.ts';

export interface PaletteWorld extends Setup {
  /** Ids of the two workspaces every reader has. */
  shared: string;
  own: string;
  router: Router;
}

export interface Places {
  wiki: Container;
  journal: Container;
  trip: Container;
}

/** A wiki, a journal and a trip in a workspace, made by the reader. */
export async function placesIn({ backend }: Setup, workspaceId: string): Promise<Places> {
  const journals = await backend.journals();
  const trips = await backend.trips();
  return {
    wiki: await backend.wiki.createWiki(workspaceId, { title: 'Handbook', visibility: 'private' }),
    journal: await journals.createJournal(workspaceId, { title: 'Lab log', visibility: 'private' }),
    trip: await trips.createTrip(workspaceId, { title: 'Jeju', visibility: 'private' }),
  };
}

export async function paletteWorld(): Promise<PaletteWorld> {
  history.replaceState(null, '', '/');
  const made = setup(await loadTemplates());
  const reader = made.backend.userId;
  return {
    ...made,
    shared: made.world.workspace.id,
    own: ownSpaceOf(made.world, reader).id,
    router: new Router(''),
  };
}

/** The pages the server has and the backend in memory has none of: never read here, only gone to. */
export function withEveryPage({ backend }: Setup): void {
  const never = (): Promise<never> => new Promise(() => undefined);
  Object.assign(backend, { library: never, goals: never, catalogs: never, reader: never });
}

export const field = (): HTMLInputElement => screen.getByTestId('search-field');
export const options = (): HTMLElement[] => screen.queryAllByRole('option');
export const chosen = (): HTMLElement | undefined =>
  options().find((option) => option.getAttribute('aria-selected') === 'true');
export const command = (id: string): HTMLElement | null =>
  document.querySelector(`[data-command="${id}"]`);
export const typeIn = (testId: string, value: string): Promise<boolean> =>
  fireEvent.input(screen.getByTestId(testId), { target: { value } });
export const press = (at: HTMLElement, key: string, more: KeyboardEventInit = {}) =>
  fireEvent.keyDown(at, { key, ...more });

/** The search of the workspace, open. */
export async function openPalette({ workspace, router }: PaletteWorld): Promise<void> {
  render(WorkspaceSearch, { workspace, router });
  await reopen();
}

export async function reopen(): Promise<void> {
  await fireEvent.click(await screen.findByTestId('open-search'));
  await screen.findByTestId('search-field', {}, { timeout: 5000 });
}

/** Opens the form of a kind by its command, once the reader is known to may. */
export async function openForm(kind: string): Promise<void> {
  await typeIn('search-field', '>');
  await waitFor(() => {
    const row = command(`create-${kind}`);
    if (!row || row.hasAttribute('aria-disabled')) throw new Error(`${kind} is not offered yet`);
  });
  const row = command(`create-${kind}`);
  if (row) await fireEvent.click(row);
  await screen.findByTestId('create-form');
}
