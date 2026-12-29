<!--
  Reverse-chronological journal timeline rail: date-grouped multi-entry list,
  new-entry quick action, month jump input, tag filter chips, and keyset load-more. A journal's
  own screen gives `filters` in place of the tag chips, and a `footer` below the entries.
-->
<script lang="ts">
  import CheckSquareIcon from '@lucide/svelte/icons/check-square';
  import PlusIcon from '@lucide/svelte/icons/plus';
  import ShieldCheckIcon from '@lucide/svelte/icons/shield-check';
  import XIcon from '@lucide/svelte/icons/x';
  import type { Snippet } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { displayDayWithYear } from '$lib/logic/format.ts';
  import type { JournalEntrySummary, JournalTagCount } from '$lib/state/journal-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { formatEntryTime, groupEntriesByDay } from './journal-helpers.ts';
  import './journal-wide.css';

  interface Props {
    entries: readonly JournalEntrySummary[];
    tags: readonly JournalTagCount[];
    activeEntryId: string | undefined;
    status: 'idle' | 'loading' | 'ready' | 'failed' | 'signedOut' | 'leaving';
    hasMore: boolean;
    loadingMore: boolean;
    canEdit: boolean;
    creating?: boolean;
    tagFilter: string | undefined;
    monthFilter: string;
    locale: string;
    timeZone: string | undefined;
    hourCycle: 'h12' | 'h23' | undefined;
    entryHref: (entryId: string) => string;
    onSelect: (entryId: string) => void;
    onCreate?: (() => void) | undefined;
    onTagFilter: (tag: string | undefined) => void;
    onMonthFilter: (month: string) => void;
    onClearFilters: () => void;
    onLoadMore: () => void;
    /** Another way to make an entry, beside the button that makes one. */
    beside?: Snippet | undefined;
    /** The page's own filters, in place of the chips of tags and the button that clears. */
    filters?: Snippet | undefined;
    /** Those filters are on: no entry shown says that none matches, not that there is none. */
    narrowed?: boolean;
    footer?: Snippet | undefined;
  }

  let {
    entries,
    tags,
    activeEntryId,
    status,
    hasMore,
    loadingMore,
    canEdit,
    creating = false,
    tagFilter,
    monthFilter,
    locale,
    timeZone,
    hourCycle,
    entryHref,
    onSelect,
    onCreate,
    onTagFilter,
    onMonthFilter,
    onClearFilters,
    onLoadMore,
    beside,
    filters,
    narrowed = false,
    footer,
  }: Props = $props();

  const uid = $props.id();
  const groups = $derived(groupEntriesByDay(entries, timeZone));
  const filtered = $derived(Boolean(tagFilter || monthFilter));
  /** Rows are on their way: more of them, or all of them anew, which brings a cursor of its own. */
  const reading = $derived(loadingMore || status === 'loading');

  function handleEntryClick(event: MouseEvent, entryId: string): void {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    onSelect(entryId);
  }
</script>

<div
  class="flex h-full min-h-0 flex-col overflow-y-auto overscroll-contain"
  data-testid="journal-timeline"
>
  <div class="grid shrink-0 grid-cols-1 gap-2 border-b p-3">
    {#if canEdit && onCreate}
      <div class="flex items-center gap-1.5">
        <Button
          size="sm"
          class="min-w-0 flex-1 justify-center roomy:min-h-touch"
          disabled={creating}
          data-testid="journal-new-entry"
          onclick={onCreate}
        >
          <PlusIcon class="size-4" aria-hidden="true" />
          {m.journal_new_entry()}
        </Button>
        {@render beside?.()}
      </div>
    {/if}
    <div class="flex items-center gap-1.5">
      <label for="{uid}-month" class="sr-only">{m.journal_filter_month()}</label>
      <input
        id="{uid}-month"
        type="month"
        value={monthFilter}
        aria-label={m.journal_filter_month()}
        data-testid="journal-month-filter"
        class="min-h-8 min-w-0 flex-1 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-xs roomy:min-h-touch"
        onchange={(event) => {
          onMonthFilter(event.currentTarget.value);
        }}
      />
      {#if filtered && !filters}
        <Button
          variant="ghost"
          size="sm"
          class="h-8 shrink-0 px-2 text-xs roomy:min-h-touch"
          data-testid="journal-clear-filters"
          onclick={onClearFilters}
        >
          <XIcon class="size-3.5" aria-hidden="true" />
          {m.journal_filter_clear()}
        </Button>
      {/if}
    </div>
    {#if filters}
      {@render filters()}
    {:else if tags.length > 0}
      <div class="flex flex-wrap gap-1" data-testid="journal-tag-filters">
        <button
          type="button"
          class={[
            'inline-flex min-h-7 items-center rounded-full border px-2.5 py-0.5 text-xs transition-colors roomy:min-h-touch',
            !tagFilter
              ? 'border-primary bg-primary/10 font-medium text-primary'
              : 'text-muted-foreground hover:bg-muted',
          ]}
          onclick={() => {
            onTagFilter(undefined);
          }}
        >
          {m.journal_filter_all_tags()}
        </button>
        {#each tags.slice(0, 12) as item (item.tag)}
          <button
            type="button"
            data-testid="journal-tag-filter"
            data-tag={item.tag}
            aria-pressed={tagFilter === item.tag}
            class={[
              'inline-flex min-h-7 items-center gap-1 rounded-full border px-2.5 py-0.5 text-xs transition-colors roomy:min-h-touch',
              tagFilter === item.tag
                ? 'border-primary bg-primary/10 font-medium text-primary'
                : 'text-muted-foreground hover:bg-muted',
            ]}
            onclick={() => {
              onTagFilter(tagFilter === item.tag ? undefined : item.tag);
            }}
          >
            #{item.tag} <span class="opacity-70">{item.count}</span>
          </button>
        {/each}
      </div>
    {/if}
  </div>

  <div class="journal-entries flex-1 overflow-y-auto p-2">
    {#if status === 'loading' && entries.length === 0}
      <div class="grid gap-2 p-2" role="status" data-testid="journal-timeline-loading">
        <span class="sr-only">{m.app_loading()}</span>
        {#each [1, 2, 3, 4] as item (item)}
          <div class="journal-skeleton-entry" aria-hidden="true">
            <div class="journal-skeleton-bar journal-skeleton-w90 animate-pulse"></div>
            <div class="journal-skeleton-bar journal-skeleton-w65 animate-pulse"></div>
          </div>
        {/each}
      </div>
    {:else if status === 'failed' && entries.length === 0}
      <p class="p-3 text-sm text-destructive" role="alert">{m.app_problem_load()}</p>
    {:else if groups.length === 0}
      <div
        class="grid gap-1 p-3 text-sm text-muted-foreground"
        data-testid="journal-timeline-empty"
      >
        <p class="font-medium text-foreground">
          {narrowed ? m.journal_filter_none() : m.journal_empty_title()}
        </p>
        <p class="text-xs">{narrowed ? m.journal_filter_none_hint() : m.journal_empty_hint()}</p>
      </div>
    {:else}
      <div class="grid grid-cols-1 gap-3">
        {#each groups as group (group.date)}
          <section
            aria-label={displayDayWithYear(group.date, locale)}
            data-journal-day={group.date}
          >
            <h2 class="px-2 py-1 text-xs font-medium text-muted-foreground">
              {displayDayWithYear(group.date, locale)}
            </h2>
            <ol class="grid grid-cols-1 gap-1">
              {#each group.entries as entry (entry.id)}
                {@const active = entry.id === activeEntryId}
                <li>
                  <a
                    href={entryHref(entry.id)}
                    aria-current={active ? 'page' : undefined}
                    data-testid="journal-timeline-item"
                    data-entry-id={entry.id}
                    class={[
                      'grid grid-cols-1 gap-1 rounded-md px-2.5 py-2 text-sm outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring roomy:min-h-touch',
                      active && 'bg-muted',
                    ]}
                    onclick={(event) => {
                      handleEntryClick(event, entry.id);
                    }}
                  >
                    <span class="flex items-baseline justify-between gap-2">
                      <span class="min-w-0 truncate font-medium">
                        {entry.title || m.journal_entry_untitled()}
                      </span>
                      <time
                        class="shrink-0 text-xs text-muted-foreground"
                        datetime={new Date(entry.recordedAt).toISOString()}
                      >
                        {formatEntryTime(entry.recordedAt, locale, timeZone, hourCycle)}
                      </time>
                    </span>
                    {#if entry.previewText}
                      <span class="line-clamp-2 text-xs text-muted-foreground">
                        {entry.previewText}
                      </span>
                    {/if}
                    {#if entry.tags.length > 0 || entry.tasksTotal > 0 || entry.sealCount > 0}
                      <span class="flex flex-wrap items-center gap-1 text-xs text-muted-foreground">
                        {#each entry.tags.slice(0, 4) as tag (tag)}
                          <span class="rounded-sm bg-accent px-1.5 py-0.5 text-accent-foreground">
                            #{tag}
                          </span>
                        {/each}
                        {#if entry.tasksTotal > 0}
                          <span class="inline-flex items-center gap-0.5">
                            <CheckSquareIcon class="size-3" aria-hidden="true" />
                            {entry.tasksDone}/{entry.tasksTotal}
                          </span>
                        {/if}
                        {#if entry.sealCount > 0}
                          <span
                            class="inline-flex items-center gap-0.5"
                            data-testid="journal-timeline-seal-count"
                            title={m.journal_entry_sealed_count({ count: entry.sealCount })}
                            aria-label={m.journal_entry_sealed_count({ count: entry.sealCount })}
                          >
                            <ShieldCheckIcon class="size-3" aria-hidden="true" />
                            {entry.sealCount}
                          </span>
                        {/if}
                      </span>
                    {/if}
                  </a>
                </li>
              {/each}
            </ol>
          </section>
        {/each}
      </div>
    {/if}
    {#if hasMore && (groups.length > 0 || narrowed)}
      <div class="p-2 pt-3">
        <Button
          variant="outline"
          size="sm"
          class="w-full roomy:min-h-touch"
          disabled={reading}
          data-testid="journal-load-more"
          onclick={onLoadMore}
        >
          {reading ? m.app_loading() : m.journal_load_more()}
        </Button>
      </div>
    {/if}
  </div>
  {@render footer?.()}
</div>
