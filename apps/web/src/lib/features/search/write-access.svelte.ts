/**
 * Where the reader may write, for one opening of the palette. The containers
 * the sidebar lists do not say what the reader may do in them, so the server is
 * asked, once for each: of a kind, one after another until one can be written
 * in, which is where a new thing goes first. An answer that fails is asked for
 * again the next time; one that is of the container alone (it is gone, or no
 * longer the reader's) says it is not one to write in. Nothing more is asked
 * once the palette is over: the reader waits for none of it.
 */
import { SvelteMap } from 'svelte/reactivity';

import type { CreateKind } from '$lib/logic/command-palette-create.ts';
import type { Container } from '$lib/logic/wire.ts';
import { isBackendError, isProcessingSuspended } from '$lib/state/problems.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

/** `join`: an open board, wiki or journal the reader joins by writing in it. */
export type Access = 'edit' | 'join' | 'read';

/** What is known of a kind: a container to write in, that there is none, or neither yet. */
export type KindAccess = Container | 'asking' | 'none' | 'failed';

/** Whether a refusal is of the container asked about, and not of the reader or the server. */
function ofContainer(error: unknown): boolean {
  if (!isBackendError(error)) return false;
  return error.status === 404 || (error.status === 403 && !isProcessingSuspended(error));
}

export class WriteAccess {
  readonly #workspace: Workspace;
  /** Whether the palette it is for is over. */
  readonly #over: () => boolean;
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- what was asked, never shown
  readonly #answers = new Map<string, Promise<Access>>();
  readonly #kinds = new SvelteMap<CreateKind, KindAccess>();
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- what was asked, never shown
  readonly #asking = new Map<CreateKind, Promise<Container | undefined>>();

  constructor(workspace: Workspace, over: () => boolean) {
    this.#workspace = workspace;
    this.#over = over;
  }

  /** What the reader may do in a container, as the server says. */
  of(container: Container): Promise<Access> {
    const known = this.#answers.get(container.id);
    if (known) return known;
    const asked = this.#ask(container);
    this.#answers.set(container.id, asked);
    asked.catch(() => this.#answers.delete(container.id));
    return asked;
  }

  async #ask(container: Container): Promise<Access> {
    const permissions = await this.#workspace.backend
      .myPermissions(container.id)
      .catch((error: unknown) => {
        if (ofContainer(error)) return undefined;
        throw error;
      });
    if (!permissions) return 'read';
    if (permissions.canEdit) return 'edit';
    // A trip is joined by being added to it, not by writing in it (`TripStore.joinable`).
    if (container.kind === 'trip') return 'read';
    return permissions.joinPermissions?.canEdit ? 'join' : 'read';
  }

  kind(kind: CreateKind): KindAccess {
    return this.#kinds.get(kind) ?? 'asking';
  }

  /** The first of `targets` the reader may write in; asked again only where that failed. */
  first(kind: CreateKind, targets: readonly Container[]): Promise<Container | undefined> {
    const known = this.#asking.get(kind);
    if (known) return known;
    this.#kinds.set(kind, 'asking');
    const asked = this.#firstOf(targets).then(
      (found) => {
        this.#kinds.set(kind, found ?? 'none');
        return found;
      },
      () => {
        this.#kinds.set(kind, 'failed');
        this.#asking.delete(kind);
        return undefined;
      },
    );
    this.#asking.set(kind, asked);
    return asked;
  }

  async #firstOf(targets: readonly Container[]): Promise<Container | undefined> {
    for (const target of targets) {
      if (this.#over()) return undefined;
      if ((await this.of(target)) !== 'read') return target;
    }
    return undefined;
  }
}
