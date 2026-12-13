<!--
  The feeds of the workspace: each with what is unread in it and how its last
  refresh went, a refresh of its own and a way to leave it (for whoever added
  it, or an admin: the server says no to anyone else), and a way to rename it or
  file it under a folder (for anyone who reads); "+ 피드 구독" opens the
  field for the address of another, and one button refreshes them all. Choosing
  a feed lists its articles (`onChose`, for the sheet it may be in).
-->
<script lang="ts">
  import PencilIcon from '@lucide/svelte/icons/pencil';
  import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';
  import XIcon from '@lucide/svelte/icons/x';
  import { tick } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { focusRevealed } from '$lib/focus.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { relativeTime } from '$lib/logic/format.ts';
  import type { ReaderFeed } from '$lib/state/reader-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import ReaderFeedEdit from './ReaderFeedEdit.svelte';
  import type { ReaderStore } from './reader-store.svelte.ts';

  let { store, onChose }: { store: ReaderStore; onChose?: () => void } = $props();

  let adding = $state(false);
  let address = $state('');
  let problem = $state('');
  /** The feed whose name and folder are being changed. */
  let editing = $state<string | undefined>(undefined);
  let list = $state<HTMLUListElement | null>(null);
  let editTurn = 0;

  async function finishEdit(feedId: string): Promise<void> {
    const turn = ++editTurn;
    editing = undefined;
    await tick();
    if (turn !== editTurn) return;
    const trigger = Array.from(list?.querySelectorAll<HTMLElement>('[data-feed-edit]') ?? []).find(
      (button) => button.dataset.feedEdit === feedId,
    );
    focusRevealed(trigger);
  }

  function statusOf(feed: ReaderFeed): string {
    const status = feed.lastError
      ? m.reader_feed_failed()
      : feed.lastFetchedAt === null
        ? m.reader_feed_never()
        : m.reader_feed_fetched({ time: relativeTime(feed.lastFetchedAt, getLocale()) });
    return feed.folder ? m.reader_feed_in_folder({ folder: feed.folder, status }) : status;
  }

  async function subscribe(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!address.trim() || store.busy) return;
    problem = '';
    if (await store.subscribe(address)) {
      address = '';
      adding = false;
      onChose?.();
    } else {
      problem = store.notice;
    }
  }

  async function refreshOne(feed: ReaderFeed): Promise<void> {
    problem = '';
    if (!(await store.refreshFeed(feed))) problem = store.notice;
  }

  async function unsubscribeOne(feed: ReaderFeed): Promise<void> {
    problem = '';
    if (!(await store.unsubscribe(feed))) problem = store.notice;
  }

  async function refreshAllFeeds(): Promise<void> {
    problem = '';
    if (!(await store.refreshAll())) problem = store.notice;
  }
</script>

<div class="feeds" data-testid="reader-feeds">
  {#if store.feeds.length === 0}
    <p class="empty">{m.reader_feeds_empty()}</p>
  {:else}
    <ul class="feed-list" bind:this={list}>
      {#each store.feeds as feed (feed.id)}
        <li class="feed" data-testid="reader-feed">
          {#if editing === feed.id}
            <ReaderFeedEdit {store} {feed} onDone={() => void finishEdit(feed.id)} />
          {:else}
            <button
              type="button"
              class="feed-choose"
              aria-current={store.filter.feedId === feed.id ? 'page' : undefined}
              onclick={() => {
                void store.list({ view: 'inbox', feedId: feed.id });
                onChose?.();
              }}
            >
              <span class="feed-title">{feed.title}</span>
              <span class={['feed-status', { failed: Boolean(feed.lastError) }]}>
                {statusOf(feed)}
              </span>
            </button>
            {#if feed.unreadCount > 0}
              <span
                class="feed-unread"
                aria-label={m.reader_unread_count({ count: feed.unreadCount })}
              >
                {feed.unreadCount}
              </span>
            {/if}
            <IconButton
              label={m.reader_feed_refresh({ title: feed.title })}
              disabled={store.busy}
              onclick={() => void refreshOne(feed)}
            >
              <RefreshCwIcon />
            </IconButton>
            <IconButton
              label={m.reader_feed_edit({ title: feed.title })}
              disabled={store.busy}
              data-feed-edit={feed.id}
              data-testid="reader-feed-edit-open"
              onclick={() => {
                problem = '';
                editTurn += 1;
                editing = feed.id;
              }}
            >
              <PencilIcon />
            </IconButton>
            <IconButton
              label={m.reader_feed_unsubscribe({ title: feed.title })}
              disabled={store.busy}
              onclick={() => void unsubscribeOne(feed)}
            >
              <XIcon />
            </IconButton>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}

  {#if adding}
    <form class="subscribe" onsubmit={subscribe} data-testid="reader-subscribe-form">
      <Input
        type="url"
        bind:value={address}
        aria-label={m.reader_feed_url_label()}
        placeholder="https://"
        inputmode="url"
        autocomplete="off"
        required
        data-testid="reader-subscribe-url"
      />
      <Button
        type="submit"
        disabled={store.busy}
        class="roomy:min-h-touch"
        data-testid="reader-subscribe-submit"
      >
        {m.reader_feed_subscribe_submit()}
      </Button>
    </form>
  {/if}
  <div class="actions">
    {#if !adding}
      <Button
        variant="ghost"
        class="roomy:min-h-touch"
        data-testid="reader-subscribe"
        onclick={() => (adding = true)}
      >
        {m.reader_feed_subscribe()}
      </Button>
    {/if}
    {#if store.feeds.length > 0}
      <Button
        variant="ghost"
        class="roomy:min-h-touch"
        disabled={store.busy}
        data-testid="reader-refresh-all"
        onclick={() => void refreshAllFeeds()}
      >
        {m.reader_feed_refresh_all()}
      </Button>
    {/if}
  </div>
  {#if problem}
    <p class="problem" role="alert" data-testid="reader-feeds-problem">{problem}</p>
  {/if}
</div>

<style>
  .feeds {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
  }

  .empty {
    padding: 0.25rem 0.625rem;
    color: var(--muted-foreground);
    font-size: 0.875rem;
  }

  .feed-list {
    display: flex;
    flex-direction: column;
  }

  .feed {
    display: flex;
    align-items: center;
    gap: 0.125rem;
  }

  .feed-choose {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
    min-height: 2.5rem;
    padding: 0.25rem 0.625rem;
    border-radius: var(--radius);
    text-align: start;
  }

  .feed-choose:hover {
    background: var(--muted);
  }

  .feed-choose[aria-current='page'] {
    background: var(--secondary);
  }

  .feed-choose:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }

  .feed-title {
    overflow: hidden;
    font-size: 0.875rem;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .feed-status {
    color: var(--muted-foreground);
    font-size: 0.75rem;
  }

  .feed-status.failed {
    color: var(--destructive);
  }

  .feed-unread {
    color: var(--muted-foreground);
    font-size: 0.75rem;
    font-variant-numeric: tabular-nums;
  }

  .subscribe {
    display: flex;
    gap: 0.5rem;
    padding: 0.25rem;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem;
  }

  .problem {
    padding: 0.25rem 0.625rem;
    color: var(--destructive);
    font-size: 0.8125rem;
  }

  @media (pointer: coarse) {
    .feed-choose {
      min-height: var(--spacing-touch, 2.75rem);
    }
  }
</style>
