/**
 * App-layer wiring for `JournalPage.svelte` (sibling to `wiki-page-tools.ts`):
 * TopBar container tools, deleted-entry trash adapter, body-version source,
 * journal deletion navigation, and retention-aware confirmation copy.
 */
import type { DocNode } from '$lib/editor/schema.ts';
import type { VersionsSource } from '$lib/features/card/body-versions.svelte.ts';
import {
  journalBarTools,
  registerContainerBarTools,
} from '$lib/features/shell/container-bar-tools.svelte.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { forTrashDays } from '$lib/logic/trash-days.ts';
import type { ContainerPlace } from '$lib/logic/urls.ts';
import type { BodyVersions } from '$lib/state/body-versions.ts';
import type { DeletedItem, Paging } from '$lib/state/backend.ts';
import { whileHere } from '$lib/state/here.ts';
import type { JournalEntryStore } from '$lib/state/journal-entry.svelte.ts';
import type { JournalEntryDetail, Journals } from '$lib/state/journal-types.ts';
import type { JournalStore } from '$lib/state/journal.svelte.ts';
import { Trash } from '$lib/state/trash.svelte.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

async function currentBodyOf(entry: JournalEntryStore): Promise<DocNode | null> {
  if (!entry.room?.doc) return entry.body;
  const { bodyOfDoc } = await import('$lib/editor/room-body.ts');
  const doc = bodyOfDoc(entry.room.doc);
  return doc === undefined ? entry.body : doc;
}

/** Builds a `VersionsSource` for a journal entry so `VersionsReading` + `WikiRevisionsDialog` work seamlessly. */
export function journalEntryVersions(entry: JournalEntryStore, api: Journals): VersionsSource {
  const joinedVersions: BodyVersions = {
    list: (ownerId, itemId) => api.bodyVersions.list(ownerId, itemId),
    read: (ownerId, itemId, version) => api.bodyVersions.read(ownerId, itemId, version),
    keep: (ownerId, itemId) => entry.host.writeJoined(() => api.bodyVersions.keep(ownerId, itemId)),
    restore: (ownerId, itemId, version) =>
      entry.host.writeJoined(() => api.bodyVersions.restore(ownerId, itemId, version)),
  };
  return {
    workspace: entry.host.workspace,
    versions: joinedVersions,
    ownerId: entry.host.journalId,
    itemId: entry.entryId,
    settle: () => entry.settleBody(),
    writable: () => entry.room?.writable ?? false,
    opening: () => {
      const status = entry.room?.status;
      if (status === undefined) return entry.status === 'idle' || entry.status === 'loading';
      return status === 'joining' || status === 'receiving';
    },
    current: () => currentBodyOf(entry),
    applyRestored: (restored) => {
      entry.applyRestored(restored as JournalEntryDetail);
    },
  };
}

/** Adapts `JournalStore` deleted entries to the shared `TrashDialog` store. */
export function journalEntryTrash(store: JournalStore): Trash {
  return new Trash(
    store.workspace,
    async (paging: Paging): Promise<DeletedItem[]> => {
      const list = await store.deletedEntries(paging);
      return list.map((item) => ({
        id: item.id,
        title: item.title || m.journal_entry_untitled(),
        deletedAt: item.deletedAt,
        deletedBy: item.deletedBy,
      }));
    },
    async (id: string) => {
      const restored = await store.restoreEntry(id);
      if (!restored) throw new Error('restore failed');
    },
  );
}

/** Registers journal TopBar tools (Share, Trash, Settings/Export/Print/Delete). */
export function offerJournalTools(
  workspace: Workspace,
  store: JournalStore,
  actions: {
    share: () => void;
    trash: () => void;
    settings: () => void;
    deleteJournal: () => void;
  },
): () => void {
  return registerContainerBarTools(workspace, store.journalId, () =>
    store.status === 'ready' && !store.missing
      ? journalBarTools({
          title: store.journal?.title || m.journal_untitled(),
          canEdit: store.canEdit,
          canManage: store.canManage,
          canShare: store.shownPermissions.canShare,
          workspace,
          containerId: store.journalId,
          joinable: store.joinable,
          onShare: actions.share,
          onTrash: actions.trash,
          onEdit: actions.settings,
          onDelete: actions.deleteJournal,
        })
      : undefined,
  );
}

export interface JournalRouterLike {
  readonly route: { readonly kind: string; readonly journalId?: string };
  openContainer(container: ContainerPlace): void;
  go(target: { workspaceId?: string | undefined }, options?: { replace?: boolean }): void;
}

/** Deletes the open journal and navigates to the next available container. */
export async function deleteJournal(
  workspace: Workspace,
  router: JournalRouterLike,
  store: JournalStore,
): Promise<void> {
  const done = await whileHere(workspace, async () => {
    await workspace.deleteContainer(store.journalId);
    return true;
  });
  if (!done || workspace.containers.some((c) => c.id === store.journalId)) return;
  if (router.route.kind !== 'journal' || router.route.journalId !== store.journalId) return;
  const next = workspace.sidebar.flatMap((entry) => entry.containers)[0];
  if (next) router.openContainer(next);
  else router.go({ workspaceId: workspace.info?.id }, { replace: true });
}

export function journalDeleteCopy(days: number | null, title: string): string {
  return forTrashDays(
    days,
    m.shell_delete_journal_info_one,
    m.shell_delete_journal_info,
    { title },
    m.shell_delete_journal_info_indefinite,
  );
}

export function journalDeleteEntryCopy(days: number | null, title: string): string {
  return forTrashDays(
    days,
    m.journal_entry_delete_info_one,
    m.journal_entry_delete_info,
    { title },
    m.journal_entry_delete_info_indefinite,
  );
}

export function journalTrashCopy(days: number | null): string {
  return days === null
    ? m.journal_trash_retention_indefinite()
    : m.journal_trash_retention({ days });
}
