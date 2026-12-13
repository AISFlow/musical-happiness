/**
 * Which sidebar categories are folded on this device, for the signed-in reader.
 *
 * Kept per reader and workspace under the user-scoped `fvoci:view:` namespace
 * (`lib/state/view-looks.ts`, backed by `lib/device-storage.ts`), so every device
 * starts with all categories open, another user signing in here reads none of it,
 * and sign-out or account erasure clears the family (`app/last-workspace.ts`).
 * When storage is unavailable, folding stays in memory for this visit.
 */
import { SvelteMap } from 'svelte/reactivity';

import { readStoredJson } from '$lib/device-storage.ts';
import { keepLook, lookKey } from '$lib/state/view-looks.ts';

/** Key kind under `fvoci:view:<reader>:sidebar-folds:<workspaceId>`. */
export const SIDEBAR_FOLDS_LOOK = 'sidebar-folds';

function readFoldedIds(reader: string, workspaceId: string): string[] {
  const stored = readStoredJson(lookKey(reader, SIDEBAR_FOLDS_LOOK, workspaceId));
  return Array.isArray(stored) ? stored.filter((id): id is string => typeof id === 'string') : [];
}

/** Reactive per-device category fold state for the current reader and workspace. */
export class CategoryFolds {
  /** Overrides made during this visit, keyed by `${reader}:${workspaceId}:${categoryId}`. */
  readonly #visit = new SvelteMap<string, boolean>();
  /** Bumped when another tab on this device changes `fvoci:view:` storage. */
  #revision = $state(0);

  /** Whether `categoryId` is folded on this device for `reader` in `workspaceId`. */
  isCollapsed(
    reader: string | undefined,
    workspaceId: string | undefined,
    categoryId: string,
  ): boolean {
    if (!workspaceId || this.#revision < 0) return false;
    const visitKey = `${reader ?? ''}:${workspaceId}:${categoryId}`;
    const local = this.#visit.get(visitKey);
    if (local !== undefined) return local;
    if (!reader) return false;
    return readFoldedIds(reader, workspaceId).includes(categoryId);
  }

  /** Folds or unfolds `categoryId` on this device, persisting under `fvoci:view:`. */
  setCollapsed(
    reader: string | undefined,
    workspaceId: string | undefined,
    categoryId: string,
    collapsed: boolean,
  ): void {
    if (!workspaceId) return;
    const visitKey = `${reader ?? ''}:${workspaceId}:${categoryId}`;
    this.#visit.set(visitKey, collapsed);
    if (!reader) return;
    const current = readFoldedIds(reader, workspaceId);
    const updated = collapsed
      ? current.includes(categoryId)
        ? current
        : [...current, categoryId]
      : current.filter((id) => id !== categoryId);
    const next = updated.length === 0 ? null : JSON.stringify(updated);
    keepLook(reader, SIDEBAR_FOLDS_LOOK, workspaceId, next);
  }

  /** Re-reads stored folds after another tab on this device changed `localStorage`. */
  syncFromStorage(key: string | null): void {
    if (key !== null && !key.startsWith('fvoci:view:')) return;
    this.#visit.clear();
    this.#revision += 1;
  }
}
