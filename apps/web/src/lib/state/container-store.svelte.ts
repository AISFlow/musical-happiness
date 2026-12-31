/**
 * What the stores of an open wiki, course (`TreeContainer`) and journal (`JournalStore`) have in
 * common: the container, its people, what the reader may do in it, and the changes told of it.
 */
import type { Container, ContainerMember, MemberRole } from '../logic/wire.ts';

import {
  READ_ONLY_PERMISSIONS,
  type Change,
  type ContainerRole,
  type MyContainerPermissions,
} from './backend.ts';
import { roleOf } from './board-parts.ts';
import { ContainerPresence } from './board-presence.svelte.ts';
import { JoinOnWrite, joinsOnWrite } from './join-on-write.ts';
import { MemberWrites, type Shareable } from './member-writes.ts';
import { noteMembership } from './memberships.svelte.ts';
import { orderMembers } from './order.ts';
import { PermissionsGate } from './permissions-gate.ts';
import type { LoadStatus, Workspace } from './workspace.svelte.ts';

export abstract class ContainerStore implements Shareable {
  readonly workspace: Workspace;
  readonly containerId: string;

  status = $state<LoadStatus>('idle');
  missing = $state(false);
  joining = $state(false);
  container = $state.raw<Container | undefined>(undefined);
  permissions = $state.raw<MyContainerPermissions>({ ...READ_ONLY_PERMISSIONS });
  #members = $state.raw<ContainerMember[]>([]);

  /** Whether the reader, no member of it, may join it now. */
  abstract readonly joinable: boolean;

  readonly orderedMembers = $derived.by(() =>
    orderMembers(
      this.members,
      (userId) => this.workspace.userName(userId) ?? '',
      this.workspace.locale,
    ),
  );
  readonly role = $derived<MemberRole>(
    roleOf(this.members.find((member) => member.userId === this.workspace.me?.id)),
  );
  readonly joinRole = $derived(this.permissions.joinRole);
  readonly joinsOnWrite = $derived.by(
    () =>
      this.#joiner !== undefined &&
      joinsOnWrite(this.joinable && this.role === '', this.permissions),
  );
  readonly shownPermissions = $derived.by(() =>
    this.joinsOnWrite && this.permissions.joinPermissions
      ? this.permissions.joinPermissions
      : this.permissions,
  );
  readonly canEdit = $derived(this.shownPermissions.canEdit);

  readonly presence: ContainerPresence;
  protected readonly people: MemberWrites;
  protected readonly permGate: PermissionsGate;
  readonly #joiner: JoinOnWrite | undefined;

  #stopWatching: (() => void) | undefined;
  #closed = false;
  #readings = 0;

  /** `joinsByWrite`: whether a reader's first write joins an open container (a course has a button). */
  constructor(workspace: Workspace, containerId: string, joinsByWrite: boolean) {
    this.workspace = workspace;
    this.containerId = containerId;
    this.presence = new ContainerPresence(this);
    this.people = new MemberWrites(this);
    this.permGate = new PermissionsGate({
      read: () => this.workspace.backend.myPermissions(this.containerId),
      isClosed: () => this.#closed,
      currentReading: () => this.#readings,
      apply: (permissions) => {
        this.takePermissions(permissions);
      },
    });
    if (joinsByWrite) {
      this.#joiner = new JoinOnWrite(this, async () => {
        const fallback =
          this.permissions.joinPermissions ?? (this.role !== '' ? this.permissions : undefined);
        await this.permGate.refresh(fallback ? { ...fallback } : undefined);
      });
    }
  }

  /** Its members as read; whether the reader is one is told to the sidebar (`noteMembership`). */
  get members(): ContainerMember[] {
    return this.#members;
  }
  set members(members: ContainerMember[]) {
    this.#members = members;
    noteMembership(this.workspace, this.containerId, members);
  }

  protected takePermissions(permissions: MyContainerPermissions): void {
    this.permissions = permissions;
  }

  /** Sends `write`, joining first where it is the reader's first on a container joined by writing. */
  writeJoined<T>(write: () => Promise<T>): Promise<T> {
    return this.#joiner ? this.#joiner.run(this.containerId, write) : write();
  }

  isClosed(): boolean {
    return this.#closed;
  }
  protected nextReading(): number {
    return ++this.#readings;
  }
  protected currentReading(): number {
    return this.#readings;
  }
  protected beginWatch(onChange: (change: Change) => void): void {
    this.#stopWatching?.();
    this.#stopWatching = this.workspace.backend.watchContainer(this.containerId, onChange);
  }
  close(): void {
    this.#closed = true;
    this.#stopWatching?.();
    this.#stopWatching = undefined;
  }

  abstract setOpen(open: boolean): Promise<void>;
  abstract setMinimumRole(role: ContainerRole): Promise<void>;
  addMember(userId: string, role: ContainerRole): Promise<void> {
    return this.people.add(userId, role);
  }
  setMemberRole(userId: string, role: ContainerRole): Promise<void> {
    return this.people.setRole(userId, role);
  }
  removeMember(userId: string): Promise<void> {
    return this.people.remove(userId);
  }
}
