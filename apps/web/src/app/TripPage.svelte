<!--
  One trip (`/w/<workspace>/trips/<trip>?note=…&tab=…`): the trip screen of
  `features/trip/` over its store and its open note (the one asked for, else
  today's, else the first day's), its files from the workspace (receipts,
  opened in the file viewer), a workbook written over it, and the companions'
  link of `features/shell/` (`SharePublicLink`) for one who may share the trip.
  Fetched as its own chunk the first time a trip is opened.
-->
<script lang="ts">
  import type { Editor as TiptapEditor } from '@tiptap/core';
  import LinkIcon from '@lucide/svelte/icons/link';
  import XIcon from '@lucide/svelte/icons/x';
  import { untrack } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import SharePublicLink from '$lib/features/shell/SharePublicLink.svelte';
  import { tripFiles } from '$lib/features/trip/trip-files.ts';
  import type { TripTabName } from '$lib/features/trip/trip-format.ts';
  import TripScreen from '$lib/features/trip/TripScreen.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { nameWindow } from '$lib/layout/window-title.svelte.ts';
  import { isOwnSpace, type MapBasemapConfig } from '$lib/state/backend.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { takeImportNote, type TripImportNote } from '$lib/state/trip-create.ts';
  import { TripNoteStore } from '$lib/state/trip-note.svelte.ts';
  import { TripStore } from '$lib/state/trip.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import NotFound from './NotFound.svelte';
  import TripNoteBody from './TripNoteBody.svelte';
  import type { Router, TripTab } from './router.svelte.ts';

  let { workspace, router }: { workspace: Workspace; router: Router } = $props();

  const route = $derived(router.route.kind === 'trip' ? router.route : undefined);
  const workspaceId = $derived(route?.workspaceId);
  const tripId = $derived(route?.tripId);
  const tab = $derived<TripTabName>(route?.tripTab ?? 'notes');
  const store = $derived(
    workspaceId && tripId ? new TripStore(workspace.backend, workspaceId, tripId) : undefined,
  );
  /** The note shown: the one asked for, else today's, else the first day's, else the first. */
  const noteId = $derived.by(() => {
    const notes = store?.snapshot?.notes ?? [];
    const asked = route?.tripNote;
    if (asked && notes.some((note) => note.id === asked)) return asked;
    const today = new Intl.DateTimeFormat('en-CA').format(new Date());
    const days = notes.filter((note) => note.sectionKind === 'day');
    return (days.find((note) => note.dayDate === today) ?? days[0] ?? notes[0])?.id;
  });
  /** The note open in its room; made anew when a workbook was written over the trip. */
  const opened = $derived.by(() => {
    if (!store || !noteId || store.replaced < 0) return undefined;
    return new TripNoteStore(store, workspace, noteId);
  });
  $effect(() => {
    const note = opened;
    const trip = store;
    if (!note || !trip) return;
    untrack(() => {
      void note.load();
      trip.listenNotes((notes) => {
        note.notesRead(notes);
      });
    });
    return () => {
      if (noteEditor?.noteId === note.noteId) noteEditor = undefined;
      trip.listenNotes(undefined);
      note.close();
    };
  });
  const files = $derived(
    tripId ? tripFiles(workspace.backend, tripId, m.trip_voucher()) : undefined,
  );

  let basemap = $state<MapBasemapConfig | undefined>(undefined);
  $effect(() => {
    const source = workspace.backend;
    if (!source.mapBasemap) {
      basemap = undefined;
      return;
    }
    let active = true;
    void source
      .mapBasemap()
      .then((resolved) => {
        if (active) basemap = resolved;
      })
      .catch(() => {
        if (active) basemap = undefined;
      });
    return () => {
      active = false;
    };
  });

  // Read while it is shown, and the shell's container on the page: the board shown before lets go.
  $effect(() => {
    const opened = store;
    if (!opened) return;
    const deactivate = untrack(() => {
      opened.open();
      return workspace.activateContainer(opened);
    });
    return () => {
      opened.close();
      deactivate();
    };
  });

  nameWindow(() => [store?.snapshot?.container.title || m.trip_untitled()]);

  /** What a workbook gave the trip, told until put away (the page is per trip). */
  let importNote = $state.raw<TripImportNote | undefined>(
    untrack(() => (tripId ? takeImportNote(tripId) : undefined)),
  );

  let noteEditor: { noteId: string; editor: TiptapEditor } | undefined;
  const currentNoteEditor = () => noteEditor;

  async function insertPlace(targetNoteId: string, markdown: string): Promise<boolean> {
    const held = currentNoteEditor();
    if (held?.noteId !== targetNoteId || held.editor.isDestroyed) return false;
    const { appendMarkdown } = await import('$lib/editor/append-markdown.ts');
    if (currentNoteEditor()?.editor !== held.editor) return false;
    return appendMarkdown(held.editor, markdown);
  }

  function replace(file: File): void {
    const current = store;
    if (!current) return;
    void current.replaceXlsx(file).then(
      (done) => {
        workspace.receiveContainer(done.container);
        if (!current.closed) importNote = done;
      },
      () => undefined,
    );
  }

  let sharing = $state(false);
  let shareVersion = $state(0);
  closeOnBack(
    () => sharing,
    () => {
      sharing = false;
    },
  );

  function goTo(next: TripTabName, note: string | undefined): void {
    if (!workspaceId || !tripId || store?.closed) return;
    const tripTab: TripTab | undefined = next === 'notes' ? undefined : next;
    router.go({ workspaceId, tripId, tripTab, tripNote: note }, { replace: true });
  }
</script>

<!-- What the sheet gave, said under the trip's bar. -->
{#snippet imported()}
  {#if importNote}
    <span data-testid="trip-imported">
      {m.trip_imported({
        notes: importNote.counts.notes,
        expenses: importNote.counts.expenses,
        travelers: importNote.counts.travelers,
      })}
    </span>
    <button type="button" class="import-close" onclick={() => (importNote = undefined)}>
      {m.ui_close()}
    </button>
    {#if importNote.warnings.length > 0}
      <details class="import-skipped" data-testid="trip-import-skipped">
        <summary>{m.trip_import_skipped({ count: importNote.warnings.length })}</summary>
        <ul>
          {#each importNote.warnings as warning, index (index)}<li>{warning}</li>{/each}
        </ul>
      </details>
    {/if}
  {/if}
{/snippet}

{#if !store || store.status === 'missing'}
  <NotFound {router} />
{:else if store.status === 'failed'}
  <div class="grid h-full place-items-center p-6 text-center">
    <div>
      <p class="text-muted-foreground" role="alert">{m.app_problem_load()}</p>
      <Button class="mt-4 roomy:min-h-touch" onclick={() => void store.load()}>
        {m.app_retry()}
      </Button>
    </div>
  </div>
{:else if !store.snapshot || !files}
  <div class="flex h-full flex-col gap-4 p-4 sm:px-6" role="status" data-testid="trip-skeleton">
    <span class="sr-only">{m.app_loading()}</span>
    <div class="flex items-center justify-between gap-3 border-b pb-3" aria-hidden="true">
      <div class="h-6 w-48 animate-pulse rounded bg-muted"></div>
      <div class="h-8 w-24 animate-pulse rounded-md bg-muted"></div>
    </div>
    <div class="grid min-h-0 flex-1 grid-cols-1 gap-4 sm:grid-cols-2" aria-hidden="true">
      <div class="animate-pulse rounded-lg border bg-muted/40 p-4"></div>
      <div class="animate-pulse rounded-lg border bg-muted/40 p-4"></div>
    </div>
  </div>
{:else}
  <TripScreen
    trip={store.snapshot}
    edit={store}
    open={opened}
    {noteId}
    noteAsked={noteId !== undefined && noteId === route?.tripNote}
    onNote={(note: string) => {
      goTo(tab === 'notes' ? tab : 'notes', note);
    }}
    {files}
    locale={workspace.locale}
    {tab}
    onTab={(next: TripTabName) => {
      goTo(next, route?.tripNote);
    }}
    own={isOwnSpace(workspace.info)}
    {basemap}
    notice={importNote ? imported : undefined}
    onReplace={store.canEdit ? replace : undefined}
    onInsertPlace={store.canEdit && noteId
      ? (markdown: string) => insertPlace(noteId, markdown)
      : undefined}
  >
    {#snippet noteBody()}
      {#if opened}
        <TripNoteBody
          note={opened}
          trip={store}
          onEditor={(editorNoteId: string, editor: TiptapEditor | undefined) => {
            if (editor) noteEditor = { noteId: editorNoteId, editor };
            else if (noteEditor?.noteId === editorNoteId) noteEditor = undefined;
          }}
        />
      {/if}
    {/snippet}
    {#snippet tools()}
      {#if store.canShare}
        <Button
          variant="ghost"
          size="sm"
          class="roomy:min-h-touch"
          data-testid="trip-share"
          onclick={() => {
            shareVersion += 1;
            sharing = true;
          }}
        >
          <LinkIcon />
          {m.trip_share_companions()}
        </Button>
      {/if}
    {/snippet}
  </TripScreen>
  <Dialog.Root bind:open={sharing}>
    <Dialog.Content
      showCloseButton={false}
      data-testid="trip-share-dialog"
      class="w-[min(36rem,calc(100%-2rem))] max-w-none sm:max-w-none"
    >
      <Dialog.Header class="flex-row items-start gap-2">
        <div class="min-w-0 flex-1">
          <Dialog.Title class="text-base font-semibold">{m.trip_share_companions()}</Dialog.Title>
          <Dialog.Description class="text-muted-foreground">
            {m.trip_share_hint()}
          </Dialog.Description>
        </div>
        <Dialog.Close>
          {#snippet child({ props }: { props: Record<string, unknown> })}
            <IconButton {...props} label={m.ui_close()}><XIcon /></IconButton>
          {/snippet}
        </Dialog.Close>
      </Dialog.Header>
      <SharePublicLink
        {workspace}
        containerId={store.tripId}
        linkOnly={true}
        openVersion={shareVersion}
        linkOf={(readToken: string) =>
          new URL(router.href({ boardId: store.tripId, readToken }), location.href).href}
      />
    </Dialog.Content>
  </Dialog.Root>
{/if}

<style>
  .import-close {
    margin-inline-start: auto;
    min-height: 2.75rem;
    padding: 0 0.5rem;
    text-decoration: underline;
  }
  .import-skipped {
    flex-basis: 100%;
  }
  .import-skipped > summary {
    min-height: 2.75rem;
    display: flex;
    align-items: center;
    cursor: pointer;
  }
  .import-skipped ul {
    padding-inline-start: 1.25rem;
    list-style: disc;
    overflow-wrap: anywhere;
  }
</style>
