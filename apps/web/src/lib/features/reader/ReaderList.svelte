<!--
  The articles of the view, the feed or the words asked for, as compact cards:
  what is unread is marked, then the title, where it is from, how long it takes
  to read and its first lines. A card is a link to the article in the reader,
  so that it opens in another tab as well; a plain click opens it here
  (`onOpen`). More are asked for a page at a time. What is typed narrows the
  articles listed at once, and is asked of the server when it is sent.
-->
<script lang="ts">
  import HighlighterIcon from '@lucide/svelte/icons/highlighter';
  import StarIcon from '@lucide/svelte/icons/star';

  import { SEARCH } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { hostOf } from '$lib/logic/reader-filter.ts';
  import type { ReaderItem } from '$lib/state/reader-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import type { ReaderStore } from './reader-store.svelte.ts';

  interface Props {
    store: ReaderStore;
    openId: string | undefined;
    hrefOf: (itemId: string) => string;
    onOpen: (itemId: string) => void;
  }

  let { store, openId, hrefOf, onOpen }: Props = $props();

  const narrowing = $derived(store.narrowing);

  function search(event: SubmitEvent): void {
    event.preventDefault();
    void store.list({ ...store.filter, q: narrowing.typed.trim() || undefined });
  }

  function onSearchInput(): void {
    if (narrowing.typed === '' && store.filter.q) {
      void store.list({ ...store.filter, q: undefined });
    }
  }

  function open(event: MouseEvent, item: ReaderItem): void {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    onOpen(item.id);
  }

  function from(item: ReaderItem): string {
    const site = item.siteName || hostOf(item.url);
    return [site, m.reader_minutes({ minutes: Math.max(item.readingMinutes, 1) })].join(' · ');
  }
</script>

<div class="list-body">
  <form class="search" role="search" onsubmit={search}>
    <Input
      type="search"
      bind:value={narrowing.typed}
      oninput={onSearchInput}
      aria-label={m.reader_search_label()}
      placeholder={m.reader_search_label()}
      maxlength={SEARCH.readerQueryMaxChars}
      data-testid="reader-search"
    />
    <div class="narrow">
      <Button
        size="sm"
        variant={narrowing.highlighted ? 'secondary' : 'ghost'}
        class="roomy:min-h-touch"
        aria-pressed={narrowing.highlighted}
        data-testid="reader-with-highlights"
        onclick={() => (narrowing.highlighted = !narrowing.highlighted)}
      >
        <HighlighterIcon aria-hidden="true" />
        {m.reader_narrow_highlighted()}
      </Button>
      {#if narrowing.unasked}
        <Button
          type="submit"
          size="sm"
          variant="ghost"
          class="roomy:min-h-touch"
          data-testid="reader-search-all"
        >
          {m.reader_narrow_search_all()}
        </Button>
      {/if}
    </div>
  </form>

  {#if store.items.length === 0 && !store.listing}
    <p class="empty" data-testid="reader-list-empty">
      {store.filter.view === 'inbox' && !store.filter.feedId && !store.filter.q
        ? m.reader_list_empty_inbox()
        : m.reader_list_empty()}
    </p>
  {:else}
    {#if narrowing.items.length === 0 && !store.listing}
      <p class="empty" role="status" data-testid="reader-narrow-none">{m.reader_narrow_none()}</p>
    {/if}
    <ul class="cards" aria-busy={store.listing}>
      {#each narrowing.items as item (item.id)}
        <li>
          <a
            class="card"
            href={hrefOf(item.id)}
            aria-current={openId === item.id ? 'page' : undefined}
            data-testid="reader-card"
            data-unread={item.isRead ? undefined : 'true'}
            onclick={(event) => {
              open(event, item);
            }}
          >
            <span class="card-head">
              {#if !item.isRead}
                <span class="unread-dot" role="img" aria-label={m.reader_unread()}></span>
              {/if}
              <span class="card-title">{item.title}</span>
              {#if item.isStarred}
                <span class="star" role="img" aria-label={m.reader_star()}><StarIcon /></span>
              {/if}
            </span>
            <span class="card-meta">{from(item)}</span>
            {#if item.excerpt}
              <span class="card-excerpt">{item.excerpt}</span>
            {/if}
          </a>
        </li>
      {/each}
    </ul>
    {#if store.nextCursor}
      <div class="more">
        <Button
          variant="ghost"
          class="roomy:min-h-touch"
          disabled={store.listing}
          data-testid="reader-list-more"
          onclick={() => void store.list(store.filter, true)}
        >
          {m.reader_list_more()}
        </Button>
      </div>
    {/if}
  {/if}
</div>

<style>
  .list-body {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
    padding: 0.5rem;
  }

  .search {
    display: grid;
    gap: 0.25rem;
    padding: 0.25rem;
  }

  .narrow {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 0.25rem;
  }

  .empty {
    padding: 1.5rem 0.75rem;
    color: var(--muted-foreground);
    font-size: 0.875rem;
    text-align: center;
  }

  .cards {
    display: flex;
    flex-direction: column;
    gap: 0.125rem;
  }

  .card {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
    min-height: var(--spacing-touch, 2.75rem);
    padding: 0.625rem 0.75rem;
    border-radius: var(--radius);
    color: inherit;
    text-decoration: none;
  }

  .card:hover {
    background: var(--muted);
  }

  .card[aria-current='page'] {
    background: var(--secondary);
  }

  .card:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }

  .card-head {
    display: flex;
    align-items: baseline;
    gap: 0.5rem;
  }

  .unread-dot {
    flex: none;
    width: 0.5rem;
    height: 0.5rem;
    border-radius: 9999px;
    background: var(--primary);
    transform: translateY(-0.0625rem);
  }

  .card-title {
    display: -webkit-box;
    flex: 1;
    overflow: hidden;
    font-size: 0.9375rem;
    font-weight: 500;
    line-height: 1.35;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }

  .card[data-unread='true'] .card-title {
    font-weight: 650;
  }

  .star {
    flex: none;
    width: 0.875rem;
    color: var(--muted-foreground);
  }

  .star :global(svg) {
    width: 0.875rem;
    height: 0.875rem;
  }

  .card-meta {
    color: var(--muted-foreground);
    font-size: 0.75rem;
  }

  .card-excerpt {
    display: -webkit-box;
    overflow: hidden;
    color: var(--muted-foreground);
    font-size: 0.8125rem;
    line-height: 1.45;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }

  .more {
    display: flex;
    justify-content: center;
    padding: 0.5rem;
  }
</style>
