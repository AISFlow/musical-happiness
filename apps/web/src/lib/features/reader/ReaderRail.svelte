<!--
  The rail of the reader: the views (the inbox with what is unread, the starred,
  the archive), the bar that keeps a page from its address, and the feeds. With
  a pane of its own (`beside`) the feeds are listed in it; above the list they
  open from a button, in a popover or, on a phone, a sheet.
-->
<script lang="ts">
  import { PickerPresentation } from '$lib/components/picker-surface/default-presentation.svelte.ts';
  import PickerSurface from '$lib/components/picker-surface/PickerSurface.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { ReaderView } from '$lib/state/reader-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import ReaderFeeds from './ReaderFeeds.svelte';
  import ReaderImport from './ReaderImport.svelte';
  import type { ReaderStore } from './reader-store.svelte.ts';

  let { store, beside }: { store: ReaderStore; beside: boolean } = $props();

  const presentation = new PickerPresentation();
  let feedsOpen = $state(false);
  let importOpen = $state(false);
  let address = $state('');

  const views = $derived<{ view: ReaderView; label: string; count: number }[]>([
    { view: 'inbox', label: m.reader_view_inbox(), count: store.counts.inboxUnread },
    { view: 'starred', label: m.reader_view_starred(), count: store.counts.starred },
    { view: 'archive', label: m.reader_view_archive(), count: store.counts.archived },
  ]);

  async function clip(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!address.trim() || store.busy) return;
    if (await store.clip(address)) address = '';
  }
</script>

<div class="reader-rail-body">
  <form class="reader-clip" onsubmit={clip} data-testid="reader-clip-form">
    <Input
      type="url"
      bind:value={address}
      aria-label={m.reader_clip_label()}
      placeholder={m.reader_clip_placeholder()}
      inputmode="url"
      autocomplete="off"
      required
      data-testid="reader-clip-url"
    />
    <Button
      type="submit"
      disabled={store.busy}
      class="roomy:min-h-touch"
      data-testid="reader-clip-submit"
    >
      {m.reader_clip_submit()}
    </Button>
  </form>

  <nav class="reader-views" aria-label={m.reader_views_label()}>
    {#each views as { view, label, count } (view)}
      {@const current = store.filter.view === view && !store.filter.feedId}
      <button
        type="button"
        class="view"
        aria-current={current ? 'page' : undefined}
        data-testid="reader-view-{view}"
        onclick={() => void store.list({ view })}
      >
        <span class="view-label">{label}</span>
        {#if count > 0}
          <span
            class="view-count"
            aria-label={view === 'inbox' ? m.reader_unread_count({ count }) : undefined}
          >
            {count}
          </span>
        {/if}
      </button>
    {/each}
  </nav>

  <PickerSurface
    bind:open={importOpen}
    presentation={presentation.current}
    title={m.reader_import_title()}
  >
    {#snippet trigger({ props }: { props: Record<string, unknown> })}
      <Button
        {...props}
        variant="outline"
        class="roomy:min-h-touch"
        data-testid="reader-import-open"
      >
        {m.reader_import_open()}
      </Button>
    {/snippet}
    <ReaderImport {store} />
  </PickerSurface>

  {#if beside}
    <div class="feeds-beside">
      <h2 class="feeds-title">{m.reader_feeds_title()}</h2>
      <ReaderFeeds {store} />
    </div>
  {:else}
    <PickerSurface
      bind:open={feedsOpen}
      presentation={presentation.current}
      title={m.reader_feeds_title()}
    >
      {#snippet trigger({ props }: { props: Record<string, unknown> })}
        <Button
          {...props}
          variant="outline"
          class="roomy:min-h-touch"
          data-testid="reader-feeds-open"
        >
          {m.reader_feeds_open({ count: store.feeds.length })}
        </Button>
      {/snippet}
      <div class="feeds-sheet">
        <ReaderFeeds {store} onChose={() => (feedsOpen = false)} />
      </div>
    </PickerSurface>
  {/if}
</div>

<style>
  .view {
    display: inline-flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
    min-height: 2rem;
    padding: 0.25rem 0.625rem;
    border-radius: var(--radius);
    color: var(--muted-foreground);
    font-size: 0.875rem;
    white-space: nowrap;
  }

  .view:hover {
    background: var(--muted);
    color: var(--foreground);
  }

  .view[aria-current='page'] {
    background: var(--secondary);
    color: var(--foreground);
    font-weight: 600;
  }

  .view:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }

  .view-count {
    color: var(--muted-foreground);
    font-size: 0.75rem;
    font-variant-numeric: tabular-nums;
  }

  .feeds-sheet {
    width: 20rem;
    max-width: 100%;
  }

  .feeds-title {
    padding: 0.75rem 0.625rem 0.25rem;
    color: var(--muted-foreground);
    font-size: 0.75rem;
    font-weight: 600;
    letter-spacing: 0.02em;
  }

  .feeds-beside {
    flex: 1 1 100%;
  }

  :global([data-presentation='sheet']) .feeds-sheet {
    width: 100%;
  }

  @media (pointer: coarse) {
    .view {
      min-height: var(--spacing-touch, 2.75rem);
    }
  }
</style>
