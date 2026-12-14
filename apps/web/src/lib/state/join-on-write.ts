/**
 * Joining an open board or wiki by the reader's first write on it. A reader
 * who works in the workspace (no guest) and is no member of an open container
 * whose server-provided `joinPermissions` allows writing or commenting sees it
 * as if joined, and the first write joins first: there is no gate to press
 * before writing. A course is joined by its own button, as what it keeps of
 * the reader starts then.
 */
import type { ContainerMember } from '../logic/container-members.ts';
import type { Container } from '../logic/wire.ts';

import type { MyContainerPermissions } from './authority-types.ts';
import type { Workspace } from './workspace.svelte.ts';

/**
 * Whether a first write joins: the container is open and joinable, and the
 * server's authoritative `joinPermissions` grants editing or commenting.
 */
export function joinsOnWrite(
  joinable: boolean,
  permissions: MyContainerPermissions | undefined,
): boolean {
  if (!joinable) return false;
  const joined = permissions?.joinPermissions;
  return Boolean(joined && (joined.canEdit || joined.canComment));
}

export interface JoinOnWriteHost {
  readonly workspace: Workspace;
  /** Whether the next write joins first (`joinsOnWrite`). */
  readonly joinsOnWrite: boolean;
  members: ContainerMember[];
}

/**
 * Joins before a write, once for every write that waits on it; a write that
 * joins nothing goes at once, as it would without this. A join that is
 * refused leaves the write to go and be refused as well, which says so as any
 * refused write does.
 */
export class JoinOnWrite {
  readonly #host: JoinOnWriteHost;
  /** Reads again what the reader may do, now that they are a member. */
  readonly #refreshPermissions: () => Promise<void>;
  #joining: Promise<void> | undefined;

  constructor(host: JoinOnWriteHost, refreshPermissions: () => Promise<void>) {
    this.#host = host;
    this.#refreshPermissions = refreshPermissions;
  }

  /** Sends `write`: at once, or where it is the reader's first on `containerId` once they are a member. */
  run<T>(containerId: string, write: () => Promise<T>): Promise<T> {
    if (this.#host.joinsOnWrite) {
      this.#joining ??= this.#join(containerId).finally(() => {
        this.#joining = undefined;
      });
    }
    return this.#joining ? this.#joining.then(write) : write();
  }

  async #join(containerId: string): Promise<void> {
    const host = this.#host;
    let member: ContainerMember;
    try {
      member = await host.workspace.backend.joinContainer(containerId);
    } catch {
      return;
    }
    // Read authoritative member permissions before adding the member so nothing reads stale flags in between.
    await this.#refreshPermissions();
    host.members = [...host.members.filter((one) => one.userId !== member.userId), member];
  }
}

/**
 * Lists an open board or wiki the reader has opened among the workspace's, where
 * the list was read before it was made: it then waits, with the rest the reader
 * may join, at the sidebar's foot.
 */
export function listOpened(workspace: Workspace, container: Container): void {
  if (container.visibility !== 'open') return;
  if (workspace.containers.some((known) => known.id === container.id)) return;
  workspace.receiveContainer(container);
}
