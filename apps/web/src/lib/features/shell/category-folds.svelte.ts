/**
 * Which sidebar categories are folded on this device, for the signed-in reader.
 *
 * Persisted as one key per `(reader, workspaceId, categoryId)` under the user-scoped
 * `fvoci:view:` namespace (`fvoci:view:<reader>:sidebar-folds:<workspaceId>:<categoryId>`),
 * so every device starts with all categories open, two tabs folding different categories
 * never overwrite each other, deleted categories can be pruned, another user signing in
 * here reads none of it, and sign-out or account erasure clears the family
 * (`app/last-workspace.ts`). Reads are cached in memory per slot and invalidated only on
 * matching `storage` events; when storage is unavailable, folds stay in visit memory.
 */
import { SvelteMap } from 'svelte/reactivity';

import { readStored, storedKeys } from '$lib/device-storage.ts';
import { keepLook, lookKey, VIEW_READER } from '$lib/state/view-looks.ts';

/** Key kind under `fvoci:view:<reader>:sidebar-folds:<workspaceId>:<categoryId>`. */
export const SIDEBAR_FOLDS_LOOK = 'sidebar-folds';

const VIEW_PREFIX = 'fvoci:view:';
const FOLD_MARKER = `:${SIDEBAR_FOLDS_LOOK}:`;

/** Storage key for one category's fold state on this device. */
export function categoryFoldKey(reader: string, workspaceId: string, categoryId: string): string {
  return lookKey(reader, SIDEBAR_FOLDS_LOOK, `${workspaceId}:${categoryId}`);
}

function categoryFoldPrefix(reader: string, workspaceId: string): string {
  return `${lookKey(reader, SIDEBAR_FOLDS_LOOK, workspaceId)}:`;
}

function slotOf(reader: string | undefined, workspaceId: string, categoryId: string): string {
  return `${reader ?? ''}:${workspaceId}:${categoryId}`;
}

function parseFoldKey(
  key: string,
): { reader: string; workspaceId: string; categoryId: string } | null {
  if (!key.startsWith(VIEW_PREFIX)) return null;
  const markerAt = key.indexOf(FOLD_MARKER, VIEW_PREFIX.length);
  if (markerAt <= VIEW_PREFIX.length) return null;
  const reader = key.slice(VIEW_PREFIX.length, markerAt);
  const rest = key.slice(markerAt + FOLD_MARKER.length);
  const sep = rest.indexOf(':');
  if (sep <= 0 || sep >= rest.length - 1) return null;
  return {
    reader,
    workspaceId: rest.slice(0, sep),
    categoryId: rest.slice(sep + 1),
  };
}

/** Reactive per-device category fold state for the current reader and workspace. */
export class CategoryFolds {
  /** Overrides made in this tab, keyed by `${reader}:${workspaceId}:${categoryId}`. */
  readonly #visit = new SvelteMap<string, boolean>();
  /** Non-reactive storage cache per slot; populated lazily and invalidated on storage events. */
  #cache: Record<string, boolean | undefined> = Object.create(null) as Record<
    string,
    boolean | undefined
  >;
  /** Bumped when another tab changes a fold key, clears storage, or signs out. */
  #revision = $state(0);

  /** Whether `categoryId` is folded on this device for `reader` in `workspaceId`. */
  isCollapsed(
    reader: string | undefined,
    workspaceId: string | undefined,
    categoryId: string,
  ): boolean {
    if (!workspaceId || this.#revision < 0) return false;
    const slot = slotOf(reader, workspaceId, categoryId);
    const local = this.#visit.get(slot);
    if (local !== undefined) return local;
    if (!reader) return false;
    const cached = this.#cache[slot];
    if (cached !== undefined) return cached;
    const stored = readStored(categoryFoldKey(reader, workspaceId, categoryId)) === '1';
    this.#cache[slot] = stored;
    return stored;
  }

  /** Folds or unfolds `categoryId` on this device, persisting under `fvoci:view:`. */
  setCollapsed(
    reader: string | undefined,
    workspaceId: string | undefined,
    categoryId: string,
    collapsed: boolean,
  ): void {
    if (!workspaceId) return;
    const slot = slotOf(reader, workspaceId, categoryId);
    this.#visit.set(slot, collapsed);
    if (!reader) return;
    const persisted = keepLook(
      reader,
      SIDEBAR_FOLDS_LOOK,
      `${workspaceId}:${categoryId}`,
      collapsed ? '1' : null,
    );
    if (persisted) this.#cache[slot] = collapsed;
  }

  /** Removes stored fold keys for categories that no longer exist in `workspaceId`. */
  prune(
    reader: string | undefined,
    workspaceId: string | undefined,
    liveCategoryIds: readonly string[],
  ): void {
    if (!reader || !workspaceId || liveCategoryIds.length === 0) return;
    const prefix = categoryFoldPrefix(reader, workspaceId);
    const live: Record<string, true | undefined> = Object.create(null) as Record<
      string,
      true | undefined
    >;
    for (const id of liveCategoryIds) live[id] = true;
    for (const key of storedKeys()) {
      if (!key.startsWith(prefix)) continue;
      const categoryId = key.slice(prefix.length);
      if (live[categoryId]) continue;
      keepLook(reader, SIDEBAR_FOLDS_LOOK, `${workspaceId}:${categoryId}`, null);
      const slot = slotOf(reader, workspaceId, categoryId);
      this.#cache[slot] = undefined;
      if (this.#visit.has(slot)) this.#visit.delete(slot);
    }
  }

  /** Reconciles cached state after another tab changes a fold key, clears storage, or signs out. */
  syncFromStorage(key: string | null): void {
    if (key === null || key === VIEW_READER) {
      this.#cache = Object.create(null) as Record<string, boolean | undefined>;
      this.#visit.clear();
      this.#revision += 1;
      return;
    }
    const parsed = parseFoldKey(key);
    if (!parsed) return;
    const slot = slotOf(parsed.reader, parsed.workspaceId, parsed.categoryId);
    this.#cache[slot] = undefined;
    this.#visit.delete(slot);
    this.#revision += 1;
  }
}
