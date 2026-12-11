<!--
  "Similar papers in library": up to five papers the reader reads that are likest the one
  open, by the vectors already made of their pages. Shown only where the organization's
  vectors are on or being made, nothing where it makes none; an asking that failed is
  said, with a way to ask again.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { SimilarPapers } from '$lib/state/library-types.ts';
  import type { LibraryStore, SelectedPaperRef } from '$lib/state/library.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { formatAuthors, pieceLabel } from './snippet.ts';

  interface Props {
    store: LibraryStore;
    paper: SelectedPaperRef;
  }

  let { store, paper }: Props = $props();

  /** The answer for `paper`, or `failed`; none while it is asked. */
  let answer = $state.raw<SimilarPapers | 'failed' | undefined>(undefined);
  /** The asking of the paper open; stopped once another is asked, or the paper closes. */
  let asking: AbortController | undefined;

  function ask(asked: SelectedPaperRef): void {
    asking?.abort();
    const stop = (asking = new AbortController());
    answer = undefined;
    store.similarTo(asked, stop.signal).then(
      (found) => {
        if (!stop.signal.aborted) answer = found;
      },
      () => {
        if (!stop.signal.aborted) answer = 'failed';
      },
    );
  }

  $effect(() => {
    ask(paper);
    return () => {
      asking?.abort();
    };
  });

  const shown = $derived(
    answer === 'failed' || answer?.vectors === 'on' || answer?.vectors === 'indexing',
  );
</script>

{#if answer && shown}
  <div class="flex flex-col gap-2" data-testid="library-similar-section">
    <h3 class="flex items-center gap-1.5 text-sm font-semibold text-foreground">
      {m.library_similar_title()}
    </h3>
    {#if answer === 'failed'}
      <div class="flex items-center gap-3">
        <p class="min-w-0 flex-1 text-sm" role="alert">{m.app_problem_load()}</p>
        <Button
          variant="outline"
          class="roomy:min-h-touch"
          onclick={() => {
            ask(paper);
          }}
        >
          {m.app_retry()}
        </Button>
      </div>
    {:else if answer.vectors === 'indexing'}
      <p class="text-xs text-muted-foreground">{m.library_similar_indexing()}</p>
    {:else if answer.hits.length === 0}
      <p class="text-xs text-muted-foreground">{m.library_similar_empty()}</p>
    {:else}
      <ul class="flex flex-col gap-1.5">
        {#each answer.hits as hit (`${hit.ownerId}:${hit.libraryId}:${hit.itemKey}:${hit.davNodeId}`)}
          {@const meta = [
            formatAuthors(hit.authors),
            hit.year ? String(hit.year) : '',
            hit.pageNumber ? pieceLabel(hit.pieceKind, hit.pageNumber) : '',
          ]
            .filter((part) => part !== '')
            .join(' · ')}
          <li>
            <button
              type="button"
              data-testid="library-similar-item"
              class="flex w-full flex-col gap-0.5 rounded-md border bg-card px-3 py-2 text-left hover:bg-muted roomy:min-h-touch"
              onclick={() => {
                void store.selectHit(hit);
              }}
            >
              <span class="text-sm font-medium text-foreground">
                {hit.title || hit.citekey || m.library_untitled()}
              </span>
              {#if meta}
                <span class="text-xs text-muted-foreground">{meta}</span>
              {/if}
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  </div>
{/if}
