<!--
  Responsive chronological journal layout: 2-column split pane on wide screens
  (timeline rail + open entry editor) and single pane with an accessible
  slide-over drawer (`coverPane` inert + Escape/Tab trap + `closeOnBack`) on
  narrow mobile viewports (`390x844`).
-->
<script lang="ts">
  import ListIcon from '@lucide/svelte/icons/list';
  import PlusIcon from '@lucide/svelte/icons/plus';
  import XIcon from '@lucide/svelte/icons/x';
  import { tick, untrack, type Snippet } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { focusRevealed } from '$lib/focus.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isComposing } from '$lib/keys.ts';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { coverPane } from '$lib/layout/over-pane.svelte.ts';
  import { clampWidth, paneWidths, roomMax, TREE_WIDTH } from '$lib/layout/pane-widths.svelte.ts';
  import PaneResizer from '$lib/layout/PaneResizer.svelte';
  import { pane } from '$lib/layout/room.svelte.ts';
  import type { JournalTemplate } from '$lib/logic/journal-templates.ts';
  import { whileHere } from '$lib/state/here.ts';
  import type { JournalEntryStore } from '$lib/state/journal-entry.svelte.ts';
  import type { JournalEntryPatch } from '$lib/state/journal-types.ts';
  import type { JournalStore } from '$lib/state/journal.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { templateContent } from './journal-template-words.ts';
  import { JournalView } from './journal-view.svelte.ts';
  import JournalDossierExport from './JournalDossierExport.svelte';
  import JournalEntryView from './JournalEntryView.svelte';
  import JournalFilterBar from './JournalFilterBar.svelte';
  import JournalLoadingSkeleton from './JournalLoadingSkeleton.svelte';
  import JournalTemplatePicker from './JournalTemplatePicker.svelte';
  import JournalTimeline from './JournalTimeline.svelte';
  import './journal-wide.css';

  interface Props {
    journal: JournalStore;
    entry: JournalEntryStore | undefined;
    entryHref: (entryId: string) => string;
    onOpenEntry: (entryId: string) => void;
    missingEntry: Snippet;
    body: Snippet<[JournalEntryStore]>;
    entryActions?: Snippet<[JournalEntryStore]> | undefined;
    notice?: string | undefined;
    onDismissNotice?: (() => void) | undefined;
  }

  let {
    journal,
    entry,
    entryHref,
    onOpenEntry,
    missingEntry,
    body,
    entryActions,
    notice,
    onDismissNotice,
  }: Props = $props();

  const narrow = $derived(pane.measured && !pane.columns);
  const railMax = $derived(roomMax(TREE_WIDTH, pane.width));
  const railWidth = $derived(clampWidth(paneWidths.tree, TREE_WIDTH.min, railMax));

  const place = $derived(`${journal.journalId} ${entry?.entryId ?? ''}`);
  const away = (_over: string): boolean => false;
  let drawer = $derived(away(place));
  const drawerOut = $derived(narrow && drawer);
  coverPane(() => drawerOut);

  const view = $derived(new JournalView(journal));
  // What the texts name is read only while the filters that show it are on the screen.
  const isReading = $derived((!narrow || drawer) && view.bodies.reading);
  $effect(() => {
    const { bodies } = view;
    return isReading ? untrack(() => bodies.follow()) : undefined;
  });
  $effect(() => {
    const left = view;
    return () => {
      left.leave();
    };
  });

  let panel = $state<HTMLElement>();
  let opener = $state<HTMLElement | null>(null);
  let creating = $state(false);
  let createdEntryId = $state<string | undefined>(undefined);

  async function openDrawer(): Promise<void> {
    drawer = true;
    await tick();
    const target =
      panel?.querySelector<HTMLElement>('[aria-current="page"]') ??
      panel?.querySelector<HTMLElement>('button, a[href]');
    focusRevealed(target);
  }

  async function closeDrawer(): Promise<void> {
    drawer = false;
    await tick();
    focusRevealed(opener);
  }

  closeOnBack(
    () => drawerOut,
    () => {
      void closeDrawer();
    },
  );

  function selectEntry(entryId: string): void {
    if (drawerOut) void closeDrawer();
    createdEntryId = undefined;
    onOpenEntry(entryId);
  }

  async function createEntry(template?: JournalTemplate): Promise<void> {
    if (creating) return;
    creating = true;
    const current = journal;
    const draft = template && { body: { type: 'doc', content: templateContent(template) } };
    try {
      const made = await whileHere(current.workspace, () => current.createEntry(draft));
      if (!made || journal !== current) return;
      if (drawerOut) drawer = false;
      createdEntryId = made.id;
      onOpenEntry(made.id);
    } finally {
      creating = false;
    }
  }

  const stops = (within: HTMLElement): HTMLElement[] =>
    Array.from(
      within.querySelectorAll<HTMLElement>(
        'button:not([tabindex="-1"]):not(:disabled), a[href]:not([tabindex="-1"]), input:not(:disabled), [tabindex="0"]',
      ),
    );

  function onkeydown(event: KeyboardEvent): void {
    // An input method takes its keys first: Escape there gives up a word, not the drawer.
    if (!drawerOut || event.defaultPrevented || !panel || isComposing(event)) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      void closeDrawer();
      return;
    }
    if (event.key !== 'Tab') return;
    const focusable = stops(panel);
    if (focusable.length === 0) return;
    const first = focusable[0];
    const last = focusable.at(-1);
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last?.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first?.focus();
    }
  }

  const detail = $derived(entry?.detail);
  const authorName = $derived(
    detail?.createdBy ? journal.workspace.userName(detail.createdBy) : undefined,
  );
</script>

<svelte:window {onkeydown} />

{#snippet templates()}
  <JournalTemplatePicker
    label={m.journal_template_new()}
    hint={m.journal_template_new_hint()}
    variant="outline"
    disabled={creating}
    onPick={(template: JournalTemplate) => void createEntry(template)}
  />
{/snippet}

{#snippet filters()}
  <JournalFilterBar {view} />
{/snippet}

{#snippet dossier()}
  <JournalDossierExport {view} />
{/snippet}

{#snippet rail()}
  <JournalTimeline
    entries={view.shown}
    tags={journal.tags}
    activeEntryId={entry?.entryId}
    status={journal.entriesStatus}
    hasMore={journal.hasMore}
    loadingMore={journal.loadingMore}
    canEdit={journal.canEdit}
    {creating}
    tagFilter={journal.tagFilter}
    monthFilter={journal.monthFilter}
    locale={journal.workspace.locale}
    timeZone={journal.workspace.regional.timeZone}
    hourCycle={journal.workspace.regional.hourCycle}
    {entryHref}
    onSelect={selectEntry}
    onCreate={journal.canEdit ? () => void createEntry() : undefined}
    onTagFilter={(tag: string | undefined) => {
      journal.setTagFilter(tag);
    }}
    onMonthFilter={(month: string) => {
      journal.setMonthFilter(month);
    }}
    onClearFilters={() => {
      journal.clearFilters();
    }}
    onLoadMore={() => void journal.loadMore()}
    beside={narrow ? undefined : templates}
    {filters}
    narrowed={view.active > 0}
    footer={dossier}
  />
{/snippet}

<div
  class="journal-workbench relative flex h-full min-h-0"
  data-testid="journal-screen"
  data-wide={paneWidths.wideContent ? 'true' : undefined}
>
  {#if !narrow}
    <aside
      aria-label={m.journal_timeline_label()}
      class="journal-rail flex h-full min-h-0 shrink-0 flex-col border-r bg-sidebar"
      style:width="{railWidth}px"
    >
      {@render rail()}
    </aside>
    <PaneResizer
      testId="journal-timeline-resizer"
      visible={!narrow}
      label={m.wiki_resize_tree()}
      value={railWidth}
      min={TREE_WIDTH.min}
      max={railMax}
      onChange={(next: number) => {
        paneWidths.setTreeWidth(next);
      }}
      onReset={() => {
        paneWidths.resetTreeWidth();
      }}
    />
  {/if}

  <div class="flex min-h-0 min-w-0 flex-1 flex-col" inert={drawerOut || undefined}>
    {#if narrow}
      <div class="flex shrink-0 items-center justify-between gap-2 border-b px-3 py-2">
        <Button
          bind:ref={opener}
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          data-testid="journal-open-timeline"
          onclick={() => void openDrawer()}
        >
          <ListIcon class="size-4" aria-hidden="true" />
          {m.journal_open_timeline()}
        </Button>
        {#if journal.canEdit}
          <div class="flex items-center gap-1.5">
            {@render templates()}
            <Button
              size="sm"
              class="roomy:min-h-touch"
              disabled={creating}
              data-testid="journal-new-entry-mobile"
              onclick={() => void createEntry()}
            >
              <PlusIcon class="size-4" aria-hidden="true" />
              {m.journal_new_entry()}
            </Button>
          </div>
        {/if}
      </div>
    {/if}

    {#if notice}
      <div
        class="flex shrink-0 items-center justify-between gap-2 border-b bg-muted px-4 py-2 text-sm"
        role="status"
      >
        <span>{notice}</span>
        {#if onDismissNotice}
          <IconButton label={m.ui_close()} onclick={onDismissNotice}>
            <XIcon class="size-4" aria-hidden="true" />
          </IconButton>
        {/if}
      </div>
    {/if}

    <div class="@container/doc min-h-0 flex-1 overflow-y-auto overscroll-contain">
      {#if entry?.missing}
        {@render missingEntry()}
      {:else if entry && detail}
        {#key entry.entryId}
          <JournalEntryView
            store={entry}
            {detail}
            canEdit={journal.canEdit}
            autofocus={createdEntryId === entry.entryId}
            {authorName}
            locale={journal.workspace.locale}
            timeZone={journal.workspace.regional.timeZone}
            hourCycle={journal.workspace.regional.hourCycle}
            onPatch={async (patch: JournalEntryPatch) =>
              Boolean(await journal.patchEntry(entry.entryId, patch))}
            {body}
            actions={entryActions}
          />
        {/key}
      {:else if entry?.status === 'loading'}
        <JournalLoadingSkeleton rail={false} />
      {:else if entry?.status === 'failed'}
        {@const failedEntry = entry}
        <JournalLoadingSkeleton rail={false} onRetry={() => void failedEntry.load()} />
      {:else if journal.entriesStatus === 'ready' && journal.entries.length === 0}
        <div class="grid h-full place-items-center p-6 text-center" data-testid="journal-empty">
          <div class="grid max-w-sm justify-items-center gap-3">
            <h2 class="text-lg font-medium">{m.journal_empty_title()}</h2>
            <p class="text-sm text-muted-foreground">{m.journal_empty_hint()}</p>
            {#if journal.canEdit}
              <div class="flex items-center gap-1.5">
                <Button
                  class="roomy:min-h-touch"
                  disabled={creating}
                  data-testid="journal-empty-create"
                  onclick={() => void createEntry()}
                >
                  <PlusIcon class="size-4" aria-hidden="true" />
                  {m.journal_new_entry()}
                </Button>
                {@render templates()}
              </div>
            {/if}
          </div>
        </div>
      {:else}
        <div class="grid h-full place-items-center p-6 text-center">
          <p class="text-muted-foreground">{m.journal_pick_entry()}</p>
        </div>
      {/if}
      <div
        class="h-[calc(var(--safe-bottom)+var(--keyboard))]"
        aria-hidden="true"
        data-print-hide
      ></div>
    </div>
  </div>

  {#if drawerOut}
    <button
      type="button"
      aria-label={m.journal_close_timeline()}
      class="fixed inset-0 z-30 scrim"
      onclick={() => void closeDrawer()}
    ></button>
    <div
      bind:this={panel}
      role="dialog"
      aria-modal="true"
      aria-label={m.journal_timeline_label()}
      data-testid="journal-timeline-drawer"
      class="fixed inset-y-0 left-0 z-40 flex w-[min(18rem,85%)] flex-col border-r bg-background pt-(--safe-top) pb-(--safe-bottom) pl-(--safe-left) shadow-lg"
    >
      <div class="flex shrink-0 items-center justify-between border-b px-3 py-2">
        <span class="text-sm font-medium">{m.journal_timeline_label()}</span>
        <IconButton label={m.journal_close_timeline()} onclick={() => void closeDrawer()}>
          <XIcon class="size-4" aria-hidden="true" />
        </IconButton>
      </div>
      <div class="min-h-0 flex-1">
        {@render rail()}
      </div>
    </div>
  {/if}
</div>
