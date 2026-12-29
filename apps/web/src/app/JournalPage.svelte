<!--
  Lazy chronological Journal page (`/w/{workspace}/journals/{journalId}/{entryId?}`):
  supports multiple timestamped entries per day, tags, month jump, keyset pagination,
  collaborative Yjs body editing (`CardBody`), `[[references]]` backlinks, optional
  built-in AI assist (shared workspaces), favorites, sharing/public links, trash, and
  SHA-256 ELN revision sealing via `wikiRevisionsDialogChunk`.
-->
<script lang="ts">
  import HistoryIcon from '@lucide/svelte/icons/history';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';
  import type { Editor as TiptapEditor } from '@tiptap/core';
  import { untrack } from 'svelte';

  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import FavoriteToggle from '$lib/components/favorite-toggle/FavoriteToggle.svelte';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import { holdSaveKey } from '$lib/editor/save-key.ts';
  import AiAssist from '$lib/features/ai/AiAssist.svelte';
  import { bodyReferences } from '$lib/features/card/body-references.ts';
  import { keepVersion, VersionsReading } from '$lib/features/card/body-versions.svelte.ts';
  import CardBacklinks from '$lib/features/card/CardBacklinks.svelte';
  import CardBody from '$lib/features/card/CardBody.svelte';
  import JournalLoadingSkeleton from '$lib/features/journal/JournalLoadingSkeleton.svelte';
  import JournalScreen from '$lib/features/journal/JournalScreen.svelte';
  import JournalTemplatePicker from '$lib/features/journal/JournalTemplatePicker.svelte';
  import { shareDialogChunk, trashDialogChunk } from '$lib/features/shell/dialog-chunks.ts';
  import WikiJoin from '$lib/features/wiki/WikiJoin.svelte';
  import { wikiSettingsDialogChunk } from '$lib/features/wiki/dialog-chunks.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { nameWindow } from '$lib/layout/window-title.svelte.ts';
  import type { JournalTemplate } from '$lib/logic/journal-templates.ts';
  import { offersAssistant } from '$lib/state/assistant.ts';
  import { embeddedBoards } from '$lib/state/embedded-board.svelte.ts';
  import { embeddedTransclusions } from '$lib/state/embedded-transclusions.svelte.ts';
  import type { JournalEntryStore } from '$lib/state/journal-entry.svelte.ts';
  import { JournalStore } from '$lib/state/journal.svelte.ts';
  import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
  import type { Trash } from '$lib/state/trash.svelte.ts';
  import type { ContainerLooks } from '$lib/state/tree-container.svelte.ts';
  import { workspaceFavorites } from '$lib/state/workspace-favorites.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { AssistedBody } from './assisted-body.ts';
  import { BodyStudios } from './body-studios.ts';
  import BodyStudiosHost from './BodyStudiosHost.svelte';
  import {
    deleteJournal,
    EntryTemplates,
    journalDeleteCopy,
    journalDeleteEntryCopy,
    journalEntryTrash,
    journalEntryVersions,
    journalTrashCopy,
    offerJournalTools,
  } from './journal-page-tools.ts';
  import LazyView from './LazyView.svelte';
  import { managedContainerChunk } from './managed-container-chunk.ts';
  import NotFound from './NotFound.svelte';
  import { referencePlaces } from './reference-places.ts';
  import type { Router } from './router.svelte.ts';
  import { wikiRevisionsDialogChunk } from './wiki-revisions-chunk.ts';

  let { workspace, router }: { workspace: Workspace; router: Router } = $props();

  $effect.pre(() => {
    referenceTitles(workspace).places = referencePlaces(router);
  });

  const journalId = $derived(router.route.kind === 'journal' ? router.route.journalId : undefined);
  const entryId = $derived(router.route.kind === 'journal' ? router.route.entryId : undefined);
  const journal = $derived(journalId ? new JournalStore(workspace, journalId) : undefined);

  /** The body of the shown entry, as the assistant is asked about it. */
  const assisted = new AssistedBody();
  const studios = new BodyStudios();
  const templates = new EntryTemplates();

  nameWindow(() => [
    journal?.openEntry?.detail && (journal.openEntry.detail.title || m.journal_entry_untitled()),
    journal?.journal && (journal.journal.title || m.journal_untitled()),
  ]);

  let notice = $state<string | undefined>(undefined);
  let settingsOpen = $state(false);
  let sharing = $state(false);
  let deleteJournalOpen = $state(false);
  let deleteEntryOpen = $state(false);
  let deletingEntry = $state.raw<{ id: string; title: string } | undefined>(undefined);
  let trash = $state.raw<Trash | undefined>(undefined);
  let trashOpen = $state(false);

  type EntryVersionsState = {
    journalId: string | undefined;
    entryId: string | undefined;
    reading: VersionsReading | undefined;
    open: boolean;
  };
  let versions = $derived<EntryVersionsState>({
    journalId,
    entryId,
    reading: undefined,
    open: false,
  });

  $effect(() => {
    const store = journal;
    if (!store) return;
    let deactivate: (() => void) | undefined;
    let unregisterTools: (() => void) | undefined;
    untrack(() => {
      deactivate = workspace.activateContainer(store);
      unregisterTools = offerJournalTools(workspace, store, {
        share: () => {
          sharing = true;
        },
        trash: () => {
          trash = journalEntryTrash(store);
          trashOpen = true;
          void trash.read();
        },
        settings: () => {
          settingsOpen = true;
        },
        deleteJournal: () => {
          deleteJournalOpen = true;
        },
      });
      notice = undefined;
      [trash, trashOpen, sharing] = [undefined, false, false];
      void store.load(entryId);
    });
    return () => {
      unregisterTools?.();
      store.close();
      deactivate?.();
    };
  });

  // Auto-select latest entry when no entryId is in the address bar.
  $effect(() => {
    if (journal?.status !== 'ready' || journal.entriesStatus !== 'ready' || entryId) {
      return;
    }
    const first = journal.entries[0];
    if (first) router.openJournalEntry(first.id, { replace: true });
  });

  // Sync openEntry store with the route's entryId once loaded and not missing.
  $effect(() => {
    const store = journal;
    const id = entryId;
    if (!store || store.missing) return;
    const status = store.status;
    untrack(() => {
      if (status === 'ready') store.showEntry(id);
    });
  });

  // Navigate to the next entry if the currently open entry is deleted.
  $effect(() => {
    const removed = journal?.openEntry?.removed;
    if (!journal || !removed) return;
    if (removed.by === 'others') {
      notice = m.journal_entry_gone({ title: removed.title || m.journal_entry_untitled() });
    }
    router.openJournalEntry(journal.entries[0]?.id, { replace: true });
  });

  async function openVersions(store: JournalStore, entry: JournalEntryStore): Promise<void> {
    try {
      const api = await store.api();
      if (journal !== store || journal.openEntry !== entry || entry.isClosed) return;
      versions = {
        journalId: store.journalId,
        entryId: entry.entryId,
        reading: new VersionsReading(journalEntryVersions(entry, api)),
        open: true,
      };
    } catch (error) {
      if (journal === store) workspace.report('load', error);
    }
  }

  /** The entry a template is on its way into: that waits for who joins by it, and one press adds one. */
  let adding = $state.raw<JournalEntryStore>();

  async function addTemplate(
    store: JournalStore,
    entry: JournalEntryStore,
    template: JournalTemplate,
  ): Promise<void> {
    if (adding === entry) return;
    adding = entry;
    // A join that is refused leaves it to the write after it to say so: that one asks again here.
    const join = () =>
      store.writeJoined(async () => {
        if (store.joinsOnWrite) await workspace.backend.joinContainer(store.journalId);
      });
    try {
      const isAdded = await templates.add(entry, template, store.joinsOnWrite ? join : undefined);
      if (!entry.isClosed) notice = isAdded ? undefined : m.journal_template_not_added();
    } catch (error) {
      workspace.report('save', error);
    } finally {
      if (adding === entry) adding = undefined;
    }
  }

  async function keepEntryVersion(store: JournalStore, entry: JournalEntryStore) {
    try {
      const api = await store.api();
      return await store.writeJoined(() => keepVersion(journalEntryVersions(entry, api)));
    } catch (error) {
      workspace.report('save', error);
      return 'failed' as const;
    }
  }
</script>

<svelte:window
  onkeydown={(event: KeyboardEvent) => {
    if (journal?.openEntry) holdSaveKey(event);
  }}
  onpagehide={() => {
    void journal?.settleBody();
  }}
/>

{#if !journal || journal.status === 'idle' || journal.status === 'loading'}
  <JournalLoadingSkeleton />
{:else if journal.missing}
  {@const store = journal}
  <LazyView chunk={managedContainerChunk}>
    {#snippet children(ManagedContainer)}
      <ManagedContainer
        {workspace}
        {store}
        kind="journal"
        shown={() => workspace.activeContainer === store}
        {router}
        onJoined={() => {
          if (entryId) store.showEntry(entryId);
        }}
      />
    {/snippet}
  </LazyView>
{:else if journal.status === 'failed'}
  {@const failedJournal = journal}
  <JournalLoadingSkeleton onRetry={() => void failedJournal.load(entryId)} />
{:else}
  {@const store = journal}
  {@const days = workspace.trashRetentionDays}
  {@const journalTitle = store.journal?.title || m.journal_untitled()}
  <div class="flex h-full min-h-0 flex-col" data-testid="journal-page">
    {#if store.joinable && !store.joinsOnWrite}
      <WikiJoin
        kind="journal"
        joining={store.joining}
        role={store.joinRole}
        onJoin={() => void store.join()}
      />
    {/if}
    <div data-print-document-title class="hidden">{journalTitle}</div>
    <div class="min-h-0 flex-1">
      <JournalScreen
        journal={store}
        entry={store.openEntry}
        {notice}
        onDismissNotice={() => {
          notice = undefined;
        }}
        entryHref={(id: string) => router.href({ ...router.route, entryId: id })}
        onOpenEntry={(id: string) => {
          router.openJournalEntry(id);
        }}
      >
        {#snippet missingEntry()}
          <NotFound {router} />
        {/snippet}
        {#snippet body(entry: JournalEntryStore)}
          <CardBody
            container={store}
            card={entry}
            of="page"
            testId="journal-entry-body"
            references={bodyReferences(store, entry.entryId)}
            boardViews={embeddedBoards(workspace).host}
            transclusions={embeddedTransclusions(workspace).hostFor(entry.entryId)}
            keep={() => keepEntryVersion(store, entry)}
            {...studios.slashFor(workspace.secretAccountingEnabled)}
            onEditor={(editor: TiptapEditor) => {
              assisted.hold(entry.entryId, editor);
              studios.adopt(entry.entryId, editor);
              templates.hold(entry.entryId, editor);
            }}
          />
          <CardBacklinks {workspace} blockId={entry.entryId} of="page" heading="h2" />
        {/snippet}
        {#snippet entryActions(entry: JournalEntryStore)}
          {@const assistant = workspace.backend.assistant}
          {@const workspaceId = store.container?.workspaceId}
          {#if assistant && workspaceId && offersAssistant(workspace.info) && workspace.me?.id}
            {#key entry.entryId}
              <AiAssist
                {assistant}
                {workspaceId}
                target={{
                  kind: 'journal_entry',
                  journalId: store.journalId,
                  entryId: entry.entryId,
                }}
                canEdit={store.canEdit}
                insert={(markdown: string) => assisted.insert(entry.entryId, markdown)}
                drafts={assisted.drafts(workspace, router, entry.entryId)}
              />
            {/key}
          {/if}
          {#if store.canEdit}
            <JournalTemplatePicker
              label={m.journal_template_add()}
              hint={m.journal_template_add_hint()}
              busy={adding === entry}
              onPick={(template: JournalTemplate) => void addTemplate(store, entry, template)}
            />
          {/if}
          <FavoriteToggle stars={workspaceFavorites(workspace)} targetId={entry.entryId} />
          <IconButton
            label={m.journal_entry_revisions()}
            data-testid="journal-entry-revisions"
            onclick={() => void openVersions(store, entry)}
          >
            <HistoryIcon class="size-4" aria-hidden="true" />
          </IconButton>
          {#if store.canEdit}
            <IconButton
              label={m.journal_entry_delete()}
              data-testid="journal-entry-delete"
              onclick={() => {
                deletingEntry = {
                  id: entry.entryId,
                  title: entry.detail?.title || m.journal_entry_untitled(),
                };
                deleteEntryOpen = true;
              }}
            >
              <Trash2Icon class="size-4" aria-hidden="true" />
            </IconButton>
          {/if}
        {/snippet}
      </JournalScreen>
    </div>
  </div>

  {#if versions.reading && versions.journalId && versions.entryId}
    {@const activeJournalId = versions.journalId}
    {@const activeEntryId = versions.entryId}
    {@const setVersionsOpen = (next: boolean) => {
      versions = { ...versions, open: next };
    }}
    <LazyDialog chunk={wikiRevisionsDialogChunk} bind:open={() => versions.open, setVersionsOpen}>
      {#snippet children(WikiRevisionsDialog)}
        <WikiRevisionsDialog
          bind:open={() => versions.open, setVersionsOpen}
          reading={versions.reading}
          container={store}
          wikiId={activeJournalId}
          pageId={activeEntryId}
          loadRevisions={workspace.backend.journalRevisions}
          onSealChanged={(info: { isNew: boolean; knownTotal?: number | undefined }) => {
            store.noteEntrySealed(activeEntryId, info);
          }}
        />
      {/snippet}
    </LazyDialog>
  {/if}

  <LazyDialog chunk={shareDialogChunk} bind:open={sharing}>
    {#snippet children(ShareDialog)}
      <ShareDialog
        bind:open={sharing}
        {workspace}
        shareable={store}
        linkOf={(readToken: string) =>
          new URL(router.href({ boardId: store.journalId, readToken }), location.href).href}
        membersOnly={!store.shownPermissions.canShare}
        readOnly={!store.shownPermissions.canManageRoles}
        canManageVisibility={store.shownPermissions.canManageVisibility}
      />
    {/snippet}
  </LazyDialog>

  {#if store.canEdit}
    <LazyDialog chunk={trashDialogChunk} bind:open={trashOpen}>
      {#snippet children(TrashDialog)}
        <TrashDialog
          bind:open={trashOpen}
          {trash}
          {workspace}
          title={m.journal_trash()}
          description={journalTrashCopy(days)}
          untitled={m.journal_entry_untitled()}
          testId="journal-trash"
        />
      {/snippet}
    </LazyDialog>
  {/if}

  {#if store.journal && store.canManage}
    {@const shownJournal = store.journal}
    <LazyDialog chunk={wikiSettingsDialogChunk} bind:open={settingsOpen}>
      {#snippet children(WikiSettingsDialog)}
        <WikiSettingsDialog
          bind:open={settingsOpen}
          wiki={shownJournal}
          dialogTitle={m.journal_settings_title()}
          onSave={(looks: ContainerLooks) => void store.changeJournal(looks)}
        />
      {/snippet}
    </LazyDialog>
  {/if}

  <ConfirmDialog
    bind:open={deleteEntryOpen}
    title={m.journal_entry_delete_title()}
    description={deletingEntry ? journalDeleteEntryCopy(days, deletingEntry.title) : undefined}
    confirmLabel={m.shared_delete()}
    destructive
    onConfirm={() => {
      if (deletingEntry) void store.deleteEntry(deletingEntry.id);
    }}
  />

  <ConfirmDialog
    bind:open={deleteJournalOpen}
    title={m.shell_delete_journal_title()}
    description={journalDeleteCopy(days, journalTitle)}
    confirmLabel={m['DeleteBoardDialog.confirm-delete']()}
    destructive
    onConfirm={() => void deleteJournal(workspace, router, store)}
  />

  <BodyStudiosHost {studios} secret={workspace.secretAccountingEnabled} />
{/if}
