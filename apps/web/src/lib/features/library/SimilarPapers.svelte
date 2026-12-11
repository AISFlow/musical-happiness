<!--
  "Similar papers in library": up to five papers the reader reads that are likest the one
  open, by the vectors already made of their pages. Shown only where the organization's
  vectors are on or being made; nothing where it makes none, or the asking failed.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { SimilarPapers } from '$lib/state/library-types.ts';
  import type { LibraryStore, SelectedPaperRef } from '$lib/state/library.svelte.ts';

  import { formatAuthors, pieceLabel } from './snippet.ts';

  interface Props {
    store: LibraryStore;
    paper: SelectedPaperRef;
  }

  let { store, paper }: Props = $props();

  /** The answer for `paper`; none while it is asked, or where the asking failed. */
  let answer = $state.raw<SimilarPapers | undefined>(undefined);

  $effect(() => {
    const asked = paper;
    const stop = new AbortController();
    answer = undefined;
    store.similarTo(asked, stop.signal).then(
      (found) => {
        if (!stop.signal.aborted) answer = found;
      },
      () => {
        // A failed asking shows nothing: the section is extra to the paper.
      },
    );
    return () => {
      stop.abort();
    };
  });

  const shown = $derived(answer?.vectors === 'on' || answer?.vectors === 'indexing');
</script>

{#if answer && shown}
  <div class="flex flex-col gap-2" data-testid="library-similar-section">
    <h3 class="flex items-center gap-1.5 text-sm font-semibold text-foreground">
      {m.library_similar_title()}
    </h3>
    {#if answer.vectors === 'indexing'}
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
