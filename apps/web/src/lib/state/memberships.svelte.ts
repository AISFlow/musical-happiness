/**
 * Of the open containers no category of the reader's files, the ones the
 * reader is known to be a member of: directly, or by a group (a membership
 * with an `inheritedRole`), as read where each was opened. The server files a
 * container in the reader's categories when they join it or are added to it,
 * not when a group of theirs is given a role on it: such a one is the
 * reader's all the same, listed with their own (`sidebarOf`), not among those
 * that wait to be joined (`openToJoinOf`).
 */
import { SvelteMap } from 'svelte/reactivity';

import type { ContainerMember } from '../logic/container-members.ts';

import { roleOf } from './board-parts.ts';
import type { SidebarReader } from './order.ts';
import type { Workspace } from './workspace.svelte.ts';

/**
 * What is known of each workspace (one for the app), each change a new set. Made as the module
 * loads, outside anything that reads it: state made while a derived runs is not a dependency of
 * that run, and the sidebar that made it would miss the first change.
 */
const known = new SvelteMap<Workspace, ReadonlySet<string>>();
const inheritedOnly = new SvelteMap<Workspace, ReadonlySet<string>>();
const tracked = new WeakSet<Workspace>();
const NONE: ReadonlySet<string> = new Set();

function updateSet(
  store: SvelteMap<Workspace, ReadonlySet<string>>,
  workspace: Workspace,
  containerId: string,
  present: boolean,
): void {
  const before = store.get(workspace) ?? NONE;
  if (present === before.has(containerId)) return;
  store.set(
    workspace,
    new Set(present ? [...before, containerId] : [...before].filter((one) => one !== containerId)),
  );
}

/** Notes, from the members of `containerId` as read, whether the reader is one of them. */
export function noteMembership(
  workspace: Workspace,
  containerId: string,
  members: readonly ContainerMember[],
): void {
  if (!tracked.has(workspace)) {
    tracked.add(workspace);
    if ('onClose' in workspace && typeof workspace.onClose === 'function') {
      workspace.onClose(() => {
        known.delete(workspace);
        inheritedOnly.delete(workspace);
      });
    }
  }
  const meId = workspace.me?.id;
  const mine = members.find((one) => one.userId === meId);
  const member = mine !== undefined && roleOf(mine) !== '';
  const onlyInherited = mine?.synthetic === true;
  updateSet(known, workspace, containerId, member);
  updateSet(inheritedOnly, workspace, containerId, onlyInherited);
}

/** Whether the reader's known membership of `containerId` comes solely from a group (`inheritedRole`). */
export function isInheritedOnlyMember(workspace: Workspace, containerId: string): boolean {
  return (inheritedOnly.get(workspace) ?? NONE).has(containerId);
}

/** The reader of `workspace`'s sidebar: who they are, whether a guest, and what they are known to be a member of. */
export function readerOf(workspace: Workspace): SidebarReader {
  return {
    id: workspace.me?.id,
    guest: workspace.info?.role === 'guest',
    memberOf: known.get(workspace) ?? NONE,
  };
}
