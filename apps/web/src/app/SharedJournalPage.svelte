<!--
  Read-only public-link reader for a shared journal (`/shared/{containerId}?r={token}`),
  loaded lazily by `SharedApp.svelte`. Author identities are redacted by the server.
-->
<script lang="ts">
  import { tick, untrack } from 'svelte';

  import BodyView from '$lib/editor/BodyView.svelte';
  import type { ReferenceDrawing } from '$lib/editor/reference-chip.ts';
  import { isBlockId } from '$lib/editor/schema.ts';
  import JournalTimeline from '$lib/features/journal/JournalTimeline.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { browserTimeZone } from '$lib/regional.ts';
  import { pane } from '$lib/layout/room.svelte.ts';
  import { displayDateTime } from '$lib/logic/format.ts';
  import { isBackendError, type Backend } from '$lib/state/backend.ts';
  import {
    JOURNAL_PAGE_LIMIT,
    monthBounds,
    type JournalEntryDetail,
    type JournalEntrySummary,
    type JournalTagCount,
  } from '$lib/state/journal-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { Router } from './router.svelte.ts';

  interface Props {
    backend: Backend;
    containerId: string;
    locale: string;
    router: Router;
  }

  let { backend, containerId, locale, router }: Props = $props();

  const readToken = $derived(router.route.kind === 'shared' ? router.route.readToken : '');
  const selectedId = $derived(router.route.kind === 'shared' ? router.route.viewId : undefined);

  let status = $state<'loading' | 'ready' | 'failed'>('loading');
  let entries = $state.raw<JournalEntrySummary[]>([]);
  let tags = $state.raw<JournalTagCount[]>([]);
  let hasMore = $state(false);
  let loadingMore = $state(false);
  /**
   * The last "Load more" failed: the rows loaded stay, and the same ones can be asked for again.
   * It is so until they come or the list is read anew, so that "Try again" keeps the focus.
   */
  let moreFailed = $state(false);
  let nextBeforeRecordedAt: number | undefined;
  let nextBeforeId: string | undefined;
  let tagFilter = $state<string | undefined>(undefined);
  let monthFilter = $state('');

  let detail = $state.raw<JournalEntryDetail | undefined>(undefined);
  let detailStatus = $state<'idle' | 'loading' | 'ready' | 'failed'>('idle');
  let knownTitles = $state.raw<Record<string, string | null>>({});
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- deduplication guard, not rendered
  const resolvingTitles = new Set<string>();
  let timeline = $state<HTMLElement | null>(null);
  let listSeq = 0;
  let detailSeq = 0;
  let knownSeq = 0;

  function rememberTitles(items: readonly { id: string; title: string }[]): void {
    let changed = false;
    const next = { ...knownTitles };
    for (const item of items) {
      if (next[item.id] !== item.title) {
        next[item.id] = item.title;
        changed = true;
      }
    }
    if (changed) knownTitles = next;
  }

  function resolveOffPageTitle(id: string): void {
    const loader = backend.sharedJournal;
    if (!loader || !readToken || resolvingTitles.has(id)) return;
    resolvingTitles.add(id);
    const seq = knownSeq;
    void loader()
      .then((api) => api.getEntry(id))
      .then(
        (read) => {
          if (seq !== knownSeq) return;
          resolvingTitles.delete(id);
          knownTitles = { ...knownTitles, [id]: read.title };
        },
        (error: unknown) => {
          if (seq !== knownSeq) return;
          resolvingTitles.delete(id);
          const gone = isBackendError(error) && (error.status === 404 || error.status === 403);
          knownTitles = { ...knownTitles, [id]: gone ? null : '' };
        },
      );
  }

  const references: ReferenceDrawing = {
    shown: (id) => {
      const target =
        entries.find((one) => one.id === id) ?? (detail?.id === id ? detail : undefined);
      const href = router.href({ boardId: containerId, viewId: id, readToken });
      if (target) {
        return { title: target.title, icon: '', kind: 'journal_entry', href };
      }
      const cached = knownTitles[id];
      if (cached === null) return null;
      if (cached !== undefined) {
        return { title: cached, icon: '', kind: 'journal_entry', href };
      }
      if (!isBlockId(id)) return null;
      untrack(() => {
        resolveOffPageTitle(id);
      });
      return undefined;
    },
    open: (id) => {
      if (isBlockId(id) && knownTitles[id] !== null) {
        router.go({ boardId: containerId, viewId: id, readToken });
      }
    },
  };

  async function loadList(
    activeContainerId: string,
    activeToken: string | undefined,
    activeTag: string | undefined,
    activeMonth: string,
  ): Promise<void> {
    if (!backend.sharedJournal || !activeToken) {
      status = 'failed';
      return;
    }
    const seq = ++listSeq;
    loadingMore = false;
    moreFailed = false;
    status = 'loading';
    const bounds = monthBounds(activeMonth);
    try {
      const api = await backend.sharedJournal();
      const [page, tagList] = await Promise.all([
        api.listEntries({
          limit: JOURNAL_PAGE_LIMIT,
          ...(activeTag ? { tag: activeTag } : {}),
          ...(bounds ?? {}),
        }),
        api.listTags(),
      ]);
      if (seq !== listSeq) return;
      entries = [...page.entries];
      rememberTitles(page.entries);
      tags = tagList;
      hasMore = page.hasMore;
      nextBeforeRecordedAt = page.nextBeforeRecordedAt;
      nextBeforeId = page.nextBeforeId;
      status = 'ready';
      if (!selectedId && page.entries[0]) {
        router.go(
          { boardId: activeContainerId, viewId: page.entries[0].id, readToken: activeToken },
          { replace: true },
        );
      }
    } catch {
      if (seq === listSeq) status = 'failed';
    }
  }

  async function loadMore(): Promise<void> {
    if (!backend.sharedJournal || !readToken || !hasMore || loadingMore) return;
    // The cursor is of the rows before a reading of the list, which brings its own; one that
    // failed goes first.
    if (status === 'loading') return;
    if (status === 'failed') return loadList(containerId, readToken, tagFilter, monthFilter);
    if (nextBeforeRecordedAt === undefined || !nextBeforeId) return;
    const seq = listSeq;
    loadingMore = true;
    const bounds = monthBounds(monthFilter);
    try {
      const api = await backend.sharedJournal();
      const page = await api.listEntries({
        limit: JOURNAL_PAGE_LIMIT,
        beforeRecordedAt: nextBeforeRecordedAt,
        beforeId: nextBeforeId,
        ...(tagFilter ? { tag: tagFilter } : {}),
        ...(bounds ?? {}),
      });
      if (seq !== listSeq) return;
      const seen = new Set(entries.map((e) => e.id));
      entries = [...entries, ...page.entries.filter((e) => !seen.has(e.id))];
      rememberTitles(page.entries);
      hasMore = page.hasMore;
      nextBeforeRecordedAt = page.nextBeforeRecordedAt;
      nextBeforeId = page.nextBeforeId;
      moreFailed = false;
    } catch {
      if (seq === listSeq) moreFailed = true;
    } finally {
      if (seq === listSeq) loadingMore = false;
    }
  }

  /**
   * "Try again": once the rows are there it goes, and the focus it had is on the first of them;
   * where none came, or the list was read anew meanwhile, on "Load more", or else on the timeline.
   */
  async function retryMore(button: HTMLElement): Promise<void> {
    const focused = document.activeElement === button;
    const [seq, loaded] = [listSeq, entries.length];
    await loadMore();
    await tick();
    if (!focused) return;
    const row = seq === listSeq && entries[loaded]?.id;
    const find = (selector: string) => timeline?.querySelector<HTMLElement>(selector);
    for (const place of [
      row && find(`[data-entry-id="${CSS.escape(row)}"]`),
      find('[data-testid="journal-load-more"]:enabled'),
      timeline,
    ]) {
      // On the page itself only where it went with the button: not where the reader took it since.
      if (document.activeElement !== document.body) return;
      if (place) place.focus();
    }
  }

  $effect(() => {
    const [cid, tok] = [containerId, readToken];
    if (cid || tok) {
      untrack(() => {
        knownSeq += 1;
        resolvingTitles.clear();
        knownTitles = {};
      });
    }
    return () => {
      knownSeq += 1;
      resolvingTitles.clear();
    };
  });

  $effect(() => {
    const [cid, tok, tag, month] = [containerId, readToken, tagFilter, monthFilter];
    untrack(() => void loadList(cid, tok, tag, month));
    return () => {
      listSeq += 1;
    };
  });

  $effect(() => {
    const entryId = selectedId;
    const loader = backend.sharedJournal;
    if (!entryId || !loader || !readToken) {
      detail = undefined;
      detailStatus = 'idle';
      return;
    }
    const seq = ++detailSeq;
    detailStatus = 'loading';
    void loader()
      .then((api) => api.getEntry(entryId))
      .then(
        (read) => {
          if (seq !== detailSeq) return;
          detail = read;
          rememberTitles([read]);
          detailStatus = 'ready';
        },
        () => {
          if (seq === detailSeq) detailStatus = 'failed';
        },
      );
    return () => {
      detailSeq += 1;
    };
  });
  const narrow = $derived(!pane.columns);
</script>

{#snippet moreFailedNotice()}
  <div
    class="flex shrink-0 flex-wrap items-center justify-between gap-2 border-t p-3"
    data-testid="shared-journal-more-failed"
  >
    <!-- Said again where it fails again: the words change while the rows are asked for. -->
    <p class={['text-sm', !loadingMore && 'text-destructive']} role="alert">
      {loadingMore ? m.app_loading() : m.app_problem_load()}
    </p>
    <!-- Not `disabled` meanwhile: a browser takes the focus from a button that is. -->
    <Button
      variant="outline"
      size="sm"
      class="aria-disabled:opacity-50 roomy:min-h-touch"
      aria-disabled={loadingMore ? 'true' : undefined}
      onclick={(event: MouseEvent & { currentTarget: HTMLElement }) => {
        void retryMore(event.currentTarget);
      }}
    >
      {m.app_retry()}
    </Button>
  </div>
{/snippet}

<div
  class={narrow ? 'flex h-full min-h-0 flex-col' : 'flex h-full min-h-0 flex-row'}
  data-testid="shared-journal-page"
>
  <aside
    bind:this={timeline}
    tabindex="-1"
    aria-label={m.journal_timeline_label()}
    class={narrow
      ? 'max-h-64 shrink-0 border-b bg-sidebar'
      : 'h-full w-72 shrink-0 border-r bg-sidebar'}
  >
    <JournalTimeline
      {entries}
      {tags}
      activeEntryId={selectedId}
      {status}
      {hasMore}
      {loadingMore}
      canEdit={false}
      {tagFilter}
      {monthFilter}
      {locale}
      timeZone={undefined}
      hourCycle={undefined}
      entryHref={(id: string) => router.href({ boardId: containerId, viewId: id, readToken })}
      onSelect={(id: string) => {
        router.go({ boardId: containerId, viewId: id, readToken });
      }}
      onTagFilter={(tag: string | undefined) => {
        tagFilter = tag;
      }}
      onMonthFilter={(month: string) => {
        monthFilter = month;
      }}
      onClearFilters={() => {
        tagFilter = undefined;
        monthFilter = '';
      }}
      onLoadMore={() => void loadMore()}
      footer={moreFailed ? moreFailedNotice : undefined}
    />
  </aside>

  <section class="min-h-0 min-w-0 flex-1 overflow-y-auto overscroll-contain p-6">
    {#if detailStatus === 'loading'}
      <p class="text-muted-foreground" role="status">{m.app_loading()}</p>
    {:else if detailStatus === 'failed'}
      <p class="text-destructive" role="alert">{m.app_problem_load()}</p>
    {:else if detail}
      <article class="mx-auto flex max-w-3xl flex-col gap-4" data-testid="shared-journal-entry">
        <header class="grid gap-2 border-b pb-4">
          <time
            class="text-xs text-muted-foreground"
            datetime={new Date(detail.recordedAt).toISOString()}
          >
            {displayDateTime(detail.recordedAt, {
              locale,
              timeZone: browserTimeZone(),
              hourCycle: 'h23',
            })}
          </time>
          <h2 class="text-2xl font-semibold tracking-tight">
            {detail.title || m.journal_entry_untitled()}
          </h2>
          {#if detail.tags.length > 0}
            <div class="flex flex-wrap gap-1.5">
              {#each detail.tags as tag (tag)}
                <span
                  class="rounded-full bg-accent px-2 py-0.5 text-xs font-medium text-accent-foreground"
                >
                  #{tag}
                </span>
              {/each}
            </div>
          {/if}
        </header>
        <BodyView doc={detail.body} {references} />
      </article>
    {:else}
      <p class="text-muted-foreground">{m.journal_pick_entry()}</p>
    {/if}
  </section>
</div>
