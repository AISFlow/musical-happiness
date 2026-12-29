/** What the tests of the stores read a workspace and its sidebar by. */
import { vi } from 'vitest';

import { type Container } from '$lib/logic/wire.ts';
import { type ChangeListener } from '$lib/state/backend.ts';
import type { MemoryBackend } from '$lib/state/memory/backend.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { loadTemplates, setup } from './support.ts';

/** The workspace of the templates, read. */
export async function withTemplates() {
  const made = setup(await loadTemplates());
  await made.workspace.load();
  return made;
}

/** A category of the sidebar and the boards filed in it. */
export function filedIn(workspace: Workspace, index: number) {
  const entry = workspace.sidebar[index];
  if (!entry) throw new Error(`the sidebar has no category ${index}`);
  const { category, containers } = entry;
  const [first, second] = containers;
  if (!first || !second) throw new Error('the category has fewer than two boards');
  return { category, first, second };
}

export const boardsIn = (workspace: Workspace, index: number): string[] | undefined =>
  workspace.sidebar[index]?.containers.map((board) => board.id);

export const boardsShown = (workspace: Workspace): string[] =>
  workspace.sidebar.flatMap((entry) => entry.containers.map((board) => board.id));

/** The first board of the sidebar, in whichever category. */
export const firstShown = (workspace: Workspace): Container | undefined =>
  workspace.sidebar.flatMap((entry) => entry.containers)[0];

export const idsOf = (list: readonly { id: string }[]): string[] => list.map((one) => one.id);

export const titlesOf = (list: readonly { title: string }[]): string[] =>
  list.map((one) => one.title);

/** The first board, open to the workspace; `leave` takes the reader off its members. */
export async function openToAll(made: ReturnType<typeof setup>, change: Partial<Container> = {}) {
  const { workspace, world, backend } = made;
  await workspace.load();
  const id = firstShown(workspace)?.id;
  const stored = world.containers.get(id ?? '');
  if (!id || !stored) throw new Error('the seed has no board');
  world.containers.set(id, { ...stored, visibility: 'open', ...change });
  const readerId = (await backend.me()).id;
  const members = () => world.members.get(id) ?? [];
  const leave = (): void => {
    world.members.set(
      id,
      members().filter((member) => member.userId !== readerId),
    );
  };
  return { id, stored, readerId, members, leave };
}

/** The listeners of the containers watched from now on. */
export function listenersOf(backend: MemoryBackend): ChangeListener[] {
  const listeners: ChangeListener[] = [];
  const watch = backend.watchContainer.bind(backend);
  vi.spyOn(backend, 'watchContainer').mockImplementation((containerId, listener) => {
    listeners.push(listener);
    return watch(containerId, listener);
  });
  return listeners;
}
