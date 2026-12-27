<!--
  Synced Block live view (`synced-block.ts`, `SyncedBlockHost.svelte`).

  Subscribes to workspace live `syncedBlockChanged` updates through
  `syncedBlocksStore(workspace)`. Editing in any open Wiki page, Board card,
  or Course unit saves with optimistic concurrency (`expectedVersion`) and
  propagates simultaneously to every other synced instance. A write of
  elsewhere does not replace what is typed here and not yet saved: its save,
  from the version it was typed on, meets the conflict bar instead.

  Nested synced blocks are disabled (`syncedBlocks={undefined}`). Unauthorized
  or deleted synced blocks render the uniform unavailable placeholder with zero
  title or content leak.

  In a talk (`detachContext.roomView`) it is what the room sees of the block,
  and no button in it does anything.
-->
<script lang="ts" module>
  let nextEditorToken = 0;

  function allocateEditorToken(): string {
    nextEditorToken += 1;
    return `synced-view-${String(nextEditorToken)}`;
  }
</script>

<script lang="ts">
  import { onMount, untrack } from 'svelte';

  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import { viewerLinkOf } from '$lib/components/file-viewer/viewing.svelte.ts';
  import { readOnlyViews } from '$lib/editor/board-view-read.ts';
  import BodyView from '$lib/editor/BodyView.svelte';
  import { emptyDoc, type DocNode } from '$lib/editor/schema.ts';
  import { formatSyncedBlockLink } from '$lib/editor/synced-block.ts';
  import type { SyncedBlockDetachContext } from '$lib/editor/synced-block-read.ts';
  import { bodyReferences } from '$lib/features/card/body-references.ts';
  import { editorChunk } from '$lib/features/card/editor-chunk.svelte.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { embeddedActionButtons } from '$lib/state/embedded-action-buttons.svelte.ts';
  import { embeddedBoards } from '$lib/state/embedded-board.svelte.ts';
  import { embeddedTransclusions } from '$lib/state/embedded-transclusions.svelte.ts';
  import { fileSourceOf } from '$lib/state/file-source.ts';
  import { keepsWhatWasWritten } from '$lib/state/problems.ts';
  import type { SyncedBlockUsage } from '$lib/state/synced-block-types.ts';
  import { syncedBlocksStore, type SyncedBlockBase } from '$lib/state/synced-blocks.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import type { Router } from '../router.svelte.ts';
  import SyncedBlockBar from './SyncedBlockBar.svelte';

  interface Props {
    workspace: Workspace;
    router: Router;
    syncedBlockId: string;
    hostBlockId: string;
    detachContext: SyncedBlockDetachContext;
  }

  let { workspace, router, syncedBlockId, hostBlockId, detachContext }: Props = $props();

  const editorToken = allocateEditorToken();
  // What is typed here and was not read by the server for room or pace (`keepsWhatWasWritten`)
  // is kept, and sent again, while this view is shown: not once it is gone (`destroyed`).
  const keptKey = `synced:${editorToken}`;
  let destroyed = false;
  const store = $derived(syncedBlocksStore(workspace));
  const entry = $derived(store.entry(syncedBlockId));
  const view = $derived(entry.view);
  const canEdit = $derived(Boolean(view?.canEdit && detachContext.editable));
  const Editor = $derived(canEdit ? editorChunk.component : undefined);

  let copyNotice = $state<'' | 'copied' | 'failed'>('');
  let savedNotice = $state(false);
  let editorRevision = $state(0);
  let deleteOpen = $state(false);

  let seenRevision = 0;
  // The version the editor's content was made on: what its saves expect.
  const editorBase: SyncedBlockBase = { version: 0 };
  const saveState = {
    dirty: false,
    queuedAfterSave: false,
    pendingDoc: undefined as DocNode | null | undefined,
  };
  let debounceTimer: ReturnType<typeof setTimeout> | undefined;
  let copyTimer: ReturnType<typeof setTimeout> | undefined;
  let savedTimer: ReturnType<typeof setTimeout> | undefined;

  const resolveUser = (userId: string): string =>
    workspace.userName(userId) ?? m['centerPanel.unknown-user']();

  const files = $derived.by(() => {
    const containerId = view?.sourceContainerId;
    if (!containerId) return undefined;
    const base = fileSourceOf(
      workspace.backend,
      () => containerId,
      (error) => {
        workspace.report('load', error);
      },
    );
    return { ...base, view: viewerLinkOf(base) };
  });

  const references = $derived(bodyReferences({ workspace }, hostBlockId));
  const roomView = $derived(detachContext.roomView);
  const actionButtons = $derived(roomView ? undefined : embeddedActionButtons(workspace).host);
  const boards = $derived(embeddedBoards(workspace).host);
  const boardViews = $derived(roomView ? readOnlyViews(boards) : boards);
  const transclusions = $derived(embeddedTransclusions(workspace).hostFor(hostBlockId, roomView));

  onMount(() => {
    const id = untrack(() => syncedBlockId);
    const activeStore = untrack(() => store);
    const release = activeStore.acquire(id);
    const keptSaves = untrack(() => workspace.keptSaves);
    return () => {
      destroyed = true;
      keptSaves.saved(keptKey);
      clearTimeout(debounceTimer);
      clearTimeout(copyTimer);
      clearTimeout(savedTimer);
      // Sent after a save in flight, from the version that one lands on.
      if (saveState.dirty && saveState.pendingDoc !== undefined) {
        saveState.dirty = false;
        void activeStore.save(id, saveState.pendingDoc, editorToken, editorBase);
      }
      release();
    };
  });

  $effect(() => {
    if (canEdit) editorChunk.load();
  });

  // Refresh the inner editor only when an external instance or remote tab updates the
  // block, and nothing typed here waits to be saved or was refused as a conflict: that is
  // kept, and its save, from the version it was typed on, meets the conflict; Reload
  // (`reload`) leaves it.
  $effect(() => {
    const currentRevision = entry.revision;
    const lastBy = entry.lastEditedBy;
    if (entry.status !== 'ready' || currentRevision === seenRevision) return;
    seenRevision = currentRevision;
    if (lastBy === editorToken) return;
    untrack(() => {
      if (saveState.dirty || entry.saving || entry.conflict) return;
      editorBase.version = entry.view?.version ?? editorBase.version;
      editorRevision += 1;
    });
  });

  /** Takes the latest version, leaving what was typed here and not saved. */
  function reload(): void {
    clearTimeout(debounceTimer);
    saveState.dirty = false;
    saveState.queuedAfterSave = false;
    saveState.pendingDoc = undefined;
    void store.load(syncedBlockId, { force: true, clearConflict: true });
  }

  function scheduleSave(nextDoc: DocNode | null): void {
    saveState.pendingDoc = nextDoc;
    saveState.dirty = true;
    clearTimeout(debounceTimer);
    debounceTimer = setTimeout(() => {
      void flushSave();
    }, 300);
  }

  function hasQueuedSave(): boolean {
    return saveState.queuedAfterSave && saveState.dirty;
  }

  /** Whether the editor has content of its own to save; Reload (`reload`) drops it. */
  function holdsTyped(): boolean {
    return saveState.pendingDoc !== undefined;
  }

  /** Saves what is typed; `account`, for a save sent again, is the one it was written under. */
  async function flushSave(account?: string): Promise<void> {
    clearTimeout(debounceTimer);
    if (!saveState.dirty || saveState.pendingDoc === undefined) return;
    if (entry.saving) {
      saveState.queuedAfterSave = true;
      return;
    }
    const docToSave = saveState.pendingDoc;
    saveState.dirty = false;
    saveState.queuedAfterSave = false;
    const updated = await store.save(syncedBlockId, docToSave, editorToken, editorBase, {
      account,
    });
    // Closed meanwhile: what the save came to is no longer this view's to keep.
    if (destroyed) return;
    // Not saved (a conflict, a failure): the editor still holds what the server has not, and a
    // write from elsewhere must not replace it.
    if (!updated && holdsTyped()) saveState.dirty = true;
    if (!updated && holdsTyped() && keepsWhatWasWritten(entry.error)) {
      const again = (as: string | undefined): Promise<void> => flushSave(as);
      workspace.keptSaves.keep(keptKey, { again, there: holdsTyped }, entry.error);
    } else if (updated || !holdsTyped()) workspace.keptSaves.saved(keptKey);
    // Saved, and nothing typed since: the editor holds nothing of its own any more, and what a
    // write from elsewhere shows next is what a detach takes.
    if (updated && saveState.pendingDoc === docToSave && !saveState.dirty) {
      saveState.pendingDoc = undefined;
    }
    if (updated) {
      clearTimeout(savedTimer);
      savedNotice = true;
      savedTimer = setTimeout(() => {
        savedNotice = false;
      }, 2000);
      if (hasQueuedSave()) {
        void flushSave();
      }
    }
  }

  async function copyLink(): Promise<void> {
    if (!view) return;
    const url = formatSyncedBlockLink(view.workspaceId, view.id);
    try {
      await navigator.clipboard.writeText(url);
      copyNotice = 'copied';
    } catch {
      copyNotice = 'failed';
    }
    clearTimeout(copyTimer);
    copyTimer = setTimeout(() => {
      copyNotice = '';
    }, 3000);
  }

  async function detachBlock(): Promise<void> {
    if (!detachContext.editable || !detachContext.detach || !view) return;
    await flushSave();
    detachContext.detach(saveState.pendingDoc ?? view.bodyJson ?? emptyDoc());
  }

  /** Deletes the synced block everywhere, and takes it out of this body: what was typed goes. */
  async function deleteBlock(): Promise<void> {
    clearTimeout(debounceTimer);
    saveState.dirty = false;
    saveState.queuedAfterSave = false;
    saveState.pendingDoc = undefined;
    if (await store.remove(syncedBlockId)) detachContext.detach?.(emptyDoc());
  }

  function openUsage(usage: SyncedBlockUsage): void {
    if (!view) return;
    if (usage.containerKind === 'wiki') {
      router.go({
        workspaceId: view.workspaceId,
        wikiId: usage.containerId,
        pageId: usage.blockId,
      });
    } else if (usage.containerKind === 'board') {
      router.go({
        workspaceId: view.workspaceId,
        boardId: usage.containerId,
        cardId: usage.blockId,
      });
    } else if (usage.containerKind === 'course') {
      router.go({
        workspaceId: view.workspaceId,
        courseId: usage.containerId,
        unitId: usage.blockId,
      });
    }
  }
</script>

<section
  class="synced-frame"
  aria-label={m.synced_block_label()}
  data-testid="synced-block"
  data-synced-block-id={syncedBlockId}
  data-synced-block-state={entry.status === 'deleted' ? 'unseen' : entry.status}
>
  {#if entry.status === 'loading'}
    <p class="said" role="status">{m.app_loading()}</p>
  {:else if entry.status === 'unseen' || entry.status === 'deleted' || !view}
    <p class="said" data-synced-block-state="unseen">{m.editor_synced_block_unseen()}</p>
  {:else if entry.status === 'failed'}
    <p class="said" role="alert">
      {m.app_problem_load()}
      <button
        type="button"
        class="retry-btn"
        onclick={() => {
          void store.load(syncedBlockId, { force: true });
        }}
      >
        {m.app_retry()}
      </button>
    </p>
  {:else}
    <SyncedBlockBar
      usages={view.usages}
      canEdit={view.canEdit}
      canDetach={Boolean(detachContext.editable && detachContext.detach)}
      saving={entry.saving}
      {savedNotice}
      {copyNotice}
      onOpenUsage={openUsage}
      onShowUsages={() => {
        // Which blocks embed it follows their bodies, which no event here tells of.
        void store.load(syncedBlockId);
      }}
      onCopyLink={() => {
        void copyLink();
      }}
      onDetach={() => {
        void detachBlock();
      }}
      onDelete={canEdit
        ? () => {
            deleteOpen = true;
          }
        : undefined}
    />
    <ConfirmDialog
      bind:open={deleteOpen}
      title={m.synced_block_delete_title()}
      description={m.synced_block_delete_description()}
      confirmLabel={m.synced_block_delete()}
      destructive
      onConfirm={() => {
        void deleteBlock();
      }}
    />

    {#if copyNotice !== ''}
      <p class="notice" role="status" data-testid="synced-block-copy-status">
        {copyNotice === 'copied' ? m.synced_block_copied() : m.synced_block_copy_failed()}
      </p>
    {/if}

    {#if entry.conflict}
      <div class="conflict-bar" role="alert" data-testid="synced-block-conflict">
        <span>{m.synced_block_conflict()}</span>
        <button type="button" class="retry-btn" data-testid="synced-block-reload" onclick={reload}>
          {m.synced_block_reload()}
        </button>
      </div>
    {/if}

    <div class="synced-body" data-testid="synced-block-body">
      {#if canEdit && Editor}
        <Editor
          doc={view.bodyJson}
          revision={editorRevision}
          editable={true}
          {resolveUser}
          {references}
          {boardViews}
          {transclusions}
          syncedBlocks={undefined}
          {actionButtons}
          label={m.synced_block_label()}
          placeholder={m.synced_block_placeholder()}
          class="min-h-12 text-base outline-none"
          onChange={scheduleSave}
          onBlur={() => {
            void flushSave();
          }}
          onSave={() => {
            void flushSave();
          }}
        />
      {:else}
        <BodyView
          doc={roomView ? roomView(view.bodyJson) : view.bodyJson}
          {resolveUser}
          {files}
          {references}
          {boardViews}
          {transclusions}
          syncedBlocks={undefined}
          {actionButtons}
          class="text-base"
        >
          {#snippet empty()}
            <p class="said">{m.synced_block_empty()}</p>
          {/snippet}
          {#snippet invalid()}
            <p class="said">{m.editor_synced_block_unseen()}</p>
          {/snippet}
        </BodyView>
      {/if}
    </div>
  {/if}
</section>

<style>
  .synced-frame {
    margin-block: 0.375rem;
    border: 1px solid var(--border);
    border-inline-start: 3px solid var(--primary);
    border-radius: var(--radius-lg);
    padding: 0.5rem 0.875rem 0.75rem;
    background: var(--background);
    word-break: keep-all;
  }
  .retry-btn {
    display: inline-flex;
    align-items: center;
    min-height: 1.875rem;
    margin-inline-start: 0.5rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    padding: 0 0.5rem;
    font-size: 0.8125rem;
    font-weight: 500;
    color: var(--foreground);
    background: transparent;
    cursor: pointer;
  }
  .retry-btn:hover {
    background: var(--muted);
  }
  .retry-btn:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .notice {
    margin: 0 0 0.5rem;
    font-size: 0.8125rem;
    color: var(--muted-foreground);
  }
  .conflict-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
    margin-block-end: 0.5rem;
    border: 1px solid var(--destructive);
    border-radius: var(--radius-md);
    padding: 0.375rem 0.625rem;
    font-size: 0.8125rem;
    color: var(--destructive);
    background: var(--background);
  }
  .synced-body {
    min-width: 0;
  }
  .said {
    margin: 0;
    font-size: 0.875rem;
    color: var(--muted-foreground);
  }
</style>
