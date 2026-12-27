<!--
  PDF annotations for the open library item (`listWorkspaceLibraryAnnotations`),
  ordered by page/sort index with cursor pagination. Hidden for workspace guests
  (whom the server refuses). Each can be copied as a cited quote, or put into a page or a
  response, by what is fetched once there is one.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const actionsChunk = new LazyChunk(() => import('./HighlightActions.svelte'));
  const insertChunk = new LazyChunk(() => import('./InsertHighlightDialog.svelte'));
</script>

<script lang="ts">
  import HighlighterIcon from '@lucide/svelte/icons/highlighter';
  import { untrack } from 'svelte';

  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type {
    AnnotationType,
    LibraryAnnotation,
    LibraryItemView,
  } from '$lib/state/library-types.ts';
  import type { LibraryStore } from '$lib/state/library.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Badge } from '$lib/ui/badge/index.js';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    workspace: Workspace;
    store: LibraryStore;
    item: LibraryItemView;
  }

  const PAGE_LIMIT = 200;

  let { workspace, store, item }: Props = $props();

  const itemIdentity = $derived(`${item.ownerId}\0${item.libraryId}\0${item.itemKey}`);

  let annotations = $state.raw<LibraryAnnotation[]>([]);
  let nextCursor = $state<string | null>(null);
  let status = $state<'loading' | 'ready' | 'failed'>('loading');
  let loadingMore = $state(false);
  let loadMoreFailed = $state(false);
  let asking: AbortController | undefined;
  let seq = 0;
  let inserted = $state.raw<LibraryAnnotation | undefined>(undefined);
  let insertOpen = $state(false);
  /** What became of the last quote put somewhere. */
  let said = $state('');

  const TYPE_LABELS: Record<AnnotationType, () => string> = {
    highlight: m.library_annotation_type_highlight,
    note: m.library_annotation_type_note,
    underline: m.library_annotation_type_underline,
    image: m.library_annotation_type_image,
    ink: m.library_annotation_type_ink,
  };

  function loadPage(
    targetStore: LibraryStore,
    target: Pick<LibraryItemView, 'ownerId' | 'libraryId' | 'itemKey'>,
    after?: string,
  ): void {
    asking?.abort();
    const stop = (asking = new AbortController());
    const turn = ++seq;
    if (after) {
      loadingMore = true;
      loadMoreFailed = false;
    } else {
      status = 'loading';
      annotations = [];
      nextCursor = null;
      loadMoreFailed = false;
    }
    targetStore
      .listAnnotations(
        {
          libraryId: target.libraryId,
          itemKey: target.itemKey,
          limit: PAGE_LIMIT,
          ...(after ? { after } : {}),
        },
        stop.signal,
      )
      .then(
        (page) => {
          if (turn !== seq || stop.signal.aborted) return;
          const matching = page.annotations.filter((one) => one.ownerId === target.ownerId);
          annotations = after ? [...annotations, ...matching] : matching;
          nextCursor = page.nextCursor;
          status = 'ready';
          loadingMore = false;
        },
        () => {
          if (turn !== seq || stop.signal.aborted) return;
          if (after) {
            loadingMore = false;
            loadMoreFailed = true;
          } else {
            status = 'failed';
          }
        },
      );
  }

  $effect(() => {
    const [ownerId = '', libraryId = '', itemKey = ''] = itemIdentity.split('\0');
    const currentStore = store;
    untrack(() => {
      said = '';
      loadPage(currentStore, { ownerId, libraryId, itemKey });
    });
    return () => {
      ++seq;
      asking?.abort();
    };
  });

  $effect(() => {
    if (annotations.length > 0) actionsChunk.ensure();
  });

  const heading = $derived(
    status !== 'ready' || (annotations.length === 0 && nextCursor !== null)
      ? m.library_annotations_heading()
      : m.library_annotations_title({
          count: nextCursor !== null ? `${annotations.length}+` : String(annotations.length),
        }),
  );

  function pageText(annotation: LibraryAnnotation): string {
    const label = annotation.pageLabel?.trim();
    if (label) return m.library_annotation_page({ page: label });
    return m.library_annotation_page({ page: String(annotation.position.pageIndex + 1) });
  }
</script>

<div class="flex flex-col gap-2" data-testid="library-annotations-section">
  <h3 class="flex items-center gap-1.5 text-sm font-semibold text-foreground">
    <HighlighterIcon class="size-4" aria-hidden="true" />
    <span>{heading}</span>
  </h3>
  <p
    class="text-xs text-muted-foreground empty:hidden"
    role="status"
    data-testid="library-highlight-said"
  >
    {said}
  </p>

  {#if status === 'loading'}
    <p class="text-xs text-muted-foreground" role="status">{m.app_loading()}</p>
  {:else if status === 'failed'}
    <div class="flex items-center gap-3" data-testid="library-annotations-error">
      <p class="min-w-0 flex-1 text-xs text-destructive" role="alert">
        {m.library_annotations_failed()}
      </p>
      <Button
        type="button"
        variant="outline"
        size="sm"
        class="roomy:min-h-touch"
        data-testid="library-annotations-retry"
        onclick={() => {
          loadPage(store, item);
        }}
      >
        {m.app_retry()}
      </Button>
    </div>
  {:else if annotations.length === 0 && !nextCursor}
    <p class="text-xs text-muted-foreground" data-testid="library-annotations-empty">
      {m.library_annotations_empty()}
    </p>
  {:else}
    {#if annotations.length > 0}
      <ul class="flex flex-col gap-2" data-testid="library-annotations-list">
        {#each annotations as annotation (`${annotation.ownerId}:${annotation.libraryId}:${annotation.annotationKey}`)}
          <li
            class="flex flex-col gap-1 rounded-md border bg-card p-3"
            data-testid="library-annotation-item"
          >
            <div class="flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
              <Badge variant="outline">{TYPE_LABELS[annotation.annotationType]()}</Badge>
              <span>{pageText(annotation)}</span>
            </div>
            {#if annotation.text}
              <blockquote class="border-l-2 border-border pl-2.5 text-xs text-foreground">
                {annotation.text}
              </blockquote>
            {/if}
            {#if annotation.comment}
              <p class="text-xs text-muted-foreground">{annotation.comment}</p>
            {/if}
            {#if actionsChunk.value}
              {@const Actions = actionsChunk.value}
              <Actions
                {annotation}
                paper={item}
                onInsert={() => {
                  said = '';
                  inserted = annotation;
                  insertOpen = true;
                }}
              />
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
    {#if actionsChunk.failed}
      <Button
        type="button"
        variant="outline"
        size="sm"
        class="self-start roomy:min-h-touch"
        data-testid="library-highlight-retry"
        onclick={() => {
          actionsChunk.retry();
        }}
      >
        {m.library_highlight_retry()}
      </Button>
    {/if}
    {#if loadMoreFailed}
      <p class="text-xs text-destructive" role="alert">{m.library_annotations_failed()}</p>
    {/if}
    {#if nextCursor}
      {@const cursor = nextCursor}
      <div>
        <Button
          type="button"
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          disabled={loadingMore}
          data-testid="library-annotations-more"
          onclick={() => {
            loadPage(store, item, cursor);
          }}
        >
          {loadingMore ? m.app_loading() : m.library_annotations_more()}
        </Button>
      </div>
    {/if}
  {/if}
</div>

{#if inserted}
  {@const annotation = inserted}
  <LazyDialog chunk={insertChunk} bind:open={insertOpen}>
    {#snippet children(InsertDialog)}
      <InsertDialog
        bind:open={insertOpen}
        {workspace}
        {annotation}
        paper={item}
        onSaid={(text: string) => {
          said = text;
        }}
      />
    {/snippet}
  </LazyDialog>
{/if}
