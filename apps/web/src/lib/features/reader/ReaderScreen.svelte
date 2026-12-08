<!--
  The reader of a workspace: the views and the feeds (ReaderRail), the list of
  articles (ReaderList) and the article open (ReaderArticle).

  By the width of its box: three panes side by side from 72rem (a large
  monitor: 1440px and up beside the sidebar), two from 52rem (the rail above
  the list, and the article beside them), and one below that (a phone): the
  list, and the article over the whole pane once one is chosen, with a way
  back. The address says which article is open (`itemId`).
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { ReaderApi } from '$lib/state/reader-types.ts';

  import ReaderArticle from './ReaderArticle.svelte';
  import ReaderList from './ReaderList.svelte';
  import ReaderRail from './ReaderRail.svelte';
  import { ReaderStore } from './reader-store.svelte.ts';
  import './reader-panes.css';

  interface Props {
    reader: () => Promise<ReaderApi>;
    workspaceId: string;
    /** The article open, from the address. */
    itemId: string | undefined;
    hrefOf: (itemId: string | undefined) => string;
    onOpen: (itemId: string | undefined) => void;
  }

  let { reader, workspaceId, itemId, hrefOf, onOpen }: Props = $props();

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

  /** Moves the status notice to document.body so it sits above BottomSheet and outside inert. */
  function topLayer(node: HTMLElement): () => void {
    document.body.append(node);
    return () => {
      node.remove();
    };
  }
</script>

<div class="reader-screen" bind:clientWidth={width} data-testid="reader-screen">
  <h1 class="reader-heading">{m.reader_title()}</h1>
  <div class="reader-layout" data-open={itemId ? 'true' : 'false'}>
    <section class="reader-rail" aria-label={m.reader_views_label()}>
      <ReaderRail {store} beside={railBeside} />
    </section>
    <section class="reader-list" aria-label={m.reader_list_label()}>
      <ReaderList {store} openId={itemId} {hrefOf} {onOpen} />
    </section>
    <section class="reader-pane" aria-label={store.open?.item.title ?? m.reader_title()}>
      {#if store.open}
        <!-- One article a time: a passage chosen in one is never kept in the next. -->
        {#key store.open.item.id}
          <ReaderArticle
            {store}
            detail={store.open}
            onBack={() => {
              onOpen(undefined);
            }}
          />
        {/key}
      {:else}
        <p class="article-empty" role={store.opening ? 'status' : undefined}>
          {store.opening ? m.app_loading() : m.reader_open_empty()}
        </p>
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
    place-items: center;
    height: 100%;
    padding: 1.5rem;
    color: var(--muted-foreground);
    text-align: center;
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
