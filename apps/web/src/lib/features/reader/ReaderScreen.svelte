<!--
  The reader of a workspace: the views and the feeds (ReaderRail), the list of
  articles (ReaderList) and the article open (ReaderArticle).

  By the width of its box: three panes side by side from 72rem (a large
  monitor: 1440px and up beside the sidebar), two from 52rem (the rail above
  the list, and the article beside them), and one below that (a phone): the
  list, and the article over the whole pane once one is chosen, with a way
  back. The address says which article is open (`itemId`).

  With a keyboard the articles are gone through without a mouse (`reader-keys.ts`).
-->
<script lang="ts">
  import { tick, untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    wantsSnapshot,
    type ReaderApi,
    type ReaderFilter,
    type ReaderItem,
  } from '$lib/state/reader-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import ReaderArticle from './ReaderArticle.svelte';
  import ReaderList from './ReaderList.svelte';
  import ReaderRail from './ReaderRail.svelte';
  import { neighbourAt, readerCommand, sameList } from './reader-keys.ts';
  import type { SentPlace } from './reader-place.ts';
  import { ReaderStore } from './reader-store.svelte.ts';
  import './reader-panes.css';

  interface Props {
    reader: () => Promise<ReaderApi>;
    workspaceId: string;
    /** The article open, from the address. */
    itemId: string | undefined;
    hrefOf: (itemId: string | undefined) => string;
    onOpen: (itemId: string | undefined) => void;
    /** Turned when the connection is back: what is shown is read again (`Offline.synced`). */
    synced?: number | undefined;
    /** Where the articles are: what is made of one goes in it. */
    workspace?: Workspace | undefined;
    /** Goes to what was made. */
    onNavigate?: ((to: SentPlace) => void) | undefined;
  }

  let { reader, workspaceId, itemId, hrefOf, onOpen, synced, workspace, onNavigate }: Props =
    $props();

  const store = $derived(new ReaderStore(workspaceId, reader));
  const rem = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
  let width = $state(0);

  /** Whether the rail has a pane of its own: then its feeds are listed in it. */
  const railBeside = $derived(width >= 72 * rem);

  $effect(() => {
    const current = store;
    untrack(() => {
      void current.loadFeeds();
      void current.list({ view: 'inbox' });
    });
    return () => {
      current.dispose();
    };
  });

  $effect(() => {
    const current = store;
    const id = itemId;
    untrack(() => void current.show(id));
  });

  let syncedBefore = untrack(() => synced);
  $effect(() => {
    if (synced === syncedBefore) return;
    syncedBefore = synced;
    untrack(() => {
      void store.loadFeeds();
      void store.list();
      void store.show(itemId, true);
    });
  });

  let screen = $state<HTMLElement>();
  let pane = $state<HTMLElement>();

  /** The article open and the rows of the list it was last in: archived, it is no longer there. */
  let stood: { id: string; list: ReaderFilter; rows: readonly ReaderItem[] } | undefined;
  $effect(() => {
    // All that was read of the list, not what it is narrowed to: that may be narrowed otherwise next.
    const [rows, list] = [store.items, store.shown];
    if (itemId && list && rows.some((row) => row.id === itemId)) stood = { id: itemId, list, rows };
  });

  /** The most pages one press reads: narrowed, a list may have no more to show in thousands. */
  const PAGES_A_PRESS = 3;

  /**
   * Opens the article after or before the one open. At the end of the list its next page is
   * read, and the place looked up again: the article open may have left the list meanwhile.
   */
  async function step(by: 1 | -1): Promise<void> {
    const [from, list] = [itemId, store.filter];
    const { highlighted, unasked } = store.narrowing;
    // The rows of another list are still shown while the first page of this one is read.
    if (store.listing && store.shown !== list) return;
    for (let read = 0; ; read += 1) {
      const was =
        stood && stood.id === from && sameList(stood.list, store.shown) ? stood : undefined;
      const rows = store.narrowing.items;
      const next = rows[neighbourAt(rows, from, was?.rows, by)];
      if (next) {
        await goTo(next);
        return;
      }
      const cursor = store.nextCursor;
      if (by === -1 || !cursor) return;
      if (read === PAGES_A_PRESS) {
        store.say(m.reader_step_none({ more: m.reader_list_more() }));
        return;
      }
      await store.list(list, true);
      // Another article or list was chosen meanwhile, or the page could not be read.
      if (itemId !== from || store.filter !== list || store.nextCursor === cursor) return;
      if (store.narrowing.highlighted !== highlighted || store.narrowing.unasked !== unasked)
        return;
    }
  }

  async function goTo(item: ReaderItem): Promise<void> {
    onOpen(item.id);
    await tick();
    const card = screen?.querySelector<HTMLElement>('.reader-list a[aria-current="page"]');
    card?.scrollIntoView({ block: 'nearest' });
    // The focus on a card goes along: Enter opens the card it is on.
    if (card?.closest('.reader-list')?.contains(document.activeElement)) {
      card.focus({ preventScroll: true });
    }
  }

  /** Turns the star or the archive of the article shown over, and says which it is now. */
  async function mark(what: 'star' | 'archive'): Promise<void> {
    const item = store.open?.item;
    const changed = item && (await store.marks.turn(item, what));
    if (!changed) return;
    if (what === 'star') {
      store.say(changed.isStarred ? m.reader_notice_starred() : m.reader_notice_unstarred());
    } else {
      store.say(changed.isArchived ? m.reader_notice_archived() : m.reader_notice_unarchived());
    }
  }

  function onkeydown(event: KeyboardEvent): void {
    const command = readerCommand(event);
    if (!command) return;
    event.preventDefault();
    if (command === 'star' || command === 'archive') void mark(command);
    else void step(command === 'next' ? 1 : -1);
  }

  /**
   * Fetches the page of `item`, the article open. Focus stays where it was: on the button
   * pressed while the page is still to be fetched, else on the article, which shows it.
   * Someone who has meanwhile opened another article, or moved focus, keeps their place.
   */
  async function fetchPage(item: ReaderItem, button: HTMLElement): Promise<void> {
    await store.snapshot([item]);
    await tick();
    const active = document.activeElement;
    const stayed = active === null || active === button || active === document.body;
    if (itemId !== item.id || store.open?.item.id !== item.id || !stayed) return;
    if (button.isConnected) button.focus();
    else pane?.focus();
  }

  /** Moves the status notice to document.body so it sits above BottomSheet and outside inert. */
  function topLayer(node: HTMLElement): () => void {
    document.body.append(node);
    return () => {
      node.remove();
    };
  }
</script>

<svelte:window {onkeydown} />

<div class="reader-screen" bind:this={screen} bind:clientWidth={width} data-testid="reader-screen">
  <h1 class="reader-heading">{m.reader_title()}</h1>
  <div class="reader-layout" data-open={itemId ? 'true' : 'false'}>
    <section class="reader-rail" aria-label={m.reader_views_label()}>
      <ReaderRail {store} beside={railBeside} />
    </section>
    <section class="reader-list" aria-label={m.reader_list_label()}>
      <ReaderList {store} openId={itemId} {hrefOf} {onOpen} />
    </section>
    <section
      class="reader-pane"
      aria-label={store.open?.item.title ?? m.reader_title()}
      tabindex="-1"
      bind:this={pane}
    >
      {#if store.open && wantsSnapshot(store.open.item)}
        {@const item = store.open.item}
        <div class="snapshot-pending" data-testid="reader-snapshot-pending">
          <p>{m.reader_snapshot_pending()}</p>
          <Button
            size="sm"
            disabled={store.busy}
            onclick={(event: MouseEvent) => {
              if (event.currentTarget instanceof HTMLElement)
                void fetchPage(item, event.currentTarget);
            }}
            data-testid="reader-snapshot-fetch"
          >
            {m.reader_snapshot_fetch()}
          </Button>
        </div>
      {/if}
      {#if store.open}
        <!-- One article a time: a passage chosen in one is never kept in the next. -->
        {#key store.open.item.id}
          <ReaderArticle
            {store}
            {reader}
            detail={store.open}
            {workspace}
            {onNavigate}
            onBack={() => {
              onOpen(undefined);
            }}
          />
        {/key}
      {:else if store.opening}
        <div class="article-skeleton" aria-busy="true" data-testid="reader-skeleton">
          <span class="sr-only">{m.app_loading()}</span>
          <div class="h-6 w-48 animate-pulse rounded bg-muted" aria-hidden="true"></div>
          <div class="h-4 w-36 animate-pulse rounded bg-muted" aria-hidden="true"></div>
          <div class="h-12 w-full animate-pulse rounded-lg bg-muted/60" aria-hidden="true"></div>
          <div class="h-12 w-full animate-pulse rounded-lg bg-muted/60" aria-hidden="true"></div>
        </div>
      {:else}
        <!-- The way back stands with what is said, on the first screen of a phone. -->
        <div class="article-empty">
          <p>{m.reader_open_empty()}</p>
          <p class="keys" data-testid="reader-keys">{m.reader_keys()}</p>
          {#if itemId}
            <!-- An article that could not be read covers the list on a phone: the way back. -->
            <div class="reader-back">
              <Button
                variant="outline"
                onclick={() => {
                  onOpen(undefined);
                }}
                data-testid="reader-failed-back"
              >
                {m.reader_back()}
              </Button>
            </div>
          {/if}
        </div>
      {/if}
    </section>
  </div>
  <p class="notice" role="status" data-testid="reader-notice" {@attach topLayer}>{store.notice}</p>
</div>

<style>
  .reader-heading {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  .article-empty {
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 1rem;
    height: 100%;
    padding: 1.5rem;
    color: var(--muted-foreground);
    text-align: center;
  }

  .article-skeleton {
    display: grid;
    align-content: start;
    gap: 0.875rem;
    width: 100%;
    max-width: 48rem;
    margin-inline: auto;
    padding: 2rem 1.25rem;
  }

  .article-empty p {
    margin: 0;
  }

  /* Said to those who likely have a keyboard. */
  .article-empty .keys {
    display: none;
    font-size: 0.8125rem;
  }

  @media (hover: hover) and (pointer: fine) {
    .article-empty .keys {
      display: block;
    }
  }

  .reader-pane:focus-visible {
    outline-offset: -2px;
  }

  .snapshot-pending {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem 0.75rem;
    margin: 0.75rem;
    padding: 0.625rem 0.875rem;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--muted);
    font-size: 0.875rem;
  }

  .snapshot-pending p {
    flex: 1 1 16rem;
    margin: 0;
  }

  .notice {
    position: fixed;
    inset-inline: 0;
    bottom: calc(var(--safe-bottom, 0px) + 0.75rem);
    z-index: 60;
    width: fit-content;
    max-width: calc(100% - 2rem);
    margin-inline: auto;
    padding: 0.5rem 0.875rem;
    border-radius: var(--radius);
    background: var(--foreground);
    color: var(--background);
    font-size: 0.875rem;
    pointer-events: none;
  }

  .notice:empty {
    display: none;
  }
</style>
